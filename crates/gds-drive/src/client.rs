//! A small Google Drive v3 REST client with retries, used by the sync engine.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use gds_core::remote::{Props, Remote, RemoteError, RemoteFile, FOLDER_MIME};
use reqwest::header::{CONTENT_LENGTH, CONTENT_TYPE, LOCATION};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;

use crate::AuthError;

/// Metadata fields requested for every file.
pub const FILE_FIELDS: &str = "id,name,mimeType,md5Checksum,size,modifiedTime,parents,trashed,properties,\
ownedByMe,owners(displayName,emailAddress),lastModifyingUser(displayName,emailAddress),\
capabilities(canAddChildren),webViewLink";

/// Supplies access tokens to the client.
pub trait TokenProvider: Send + Sync {
    /// A valid access token.
    fn token(&self) -> impl Future<Output = Result<String, AuthError>> + Send;
    /// The last token was rejected; refresh before the next call.
    fn invalidate(&self);
}

/// Retry and timeout settings.
#[derive(Debug, Clone, Copy)]
pub struct ClientOptions {
    /// Attempts per request, including the first.
    pub max_attempts: u32,
    /// First backoff delay; doubles each retry (with jitter), capped at 64 s.
    pub base_delay: Duration,
    /// Timeout for metadata requests; also the idle-read timeout for transfers.
    pub request_timeout: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            max_attempts: 6,
            base_delay: Duration::from_secs(1),
            request_timeout: Duration::from_secs(60),
        }
    }
}

/// Signed-in user, from `about`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DriveUser {
    /// Display name.
    #[serde(default)]
    pub display_name: String,
    /// Email address.
    #[serde(default)]
    pub email_address: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct Caps {
    #[serde(default)]
    can_add_children: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileJson {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    mime_type: String,
    md5_checksum: Option<String>,
    size: Option<String>,
    modified_time: Option<String>,
    #[serde(default)]
    parents: Vec<String>,
    #[serde(default)]
    trashed: bool,
    #[serde(default)]
    properties: BTreeMap<String, String>,
    #[serde(default)]
    owned_by_me: bool,
    #[serde(default)]
    owners: Vec<DriveUser>,
    last_modifying_user: Option<DriveUser>,
    #[serde(default)]
    capabilities: Caps,
    web_view_link: Option<String>,
}

impl From<FileJson> for RemoteFile {
    fn from(f: FileJson) -> Self {
        let modified_ms = f
            .modified_time
            .as_deref()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .map_or(0, |t| t.timestamp_millis());
        let owner = f.owners.first().map(|o| {
            if o.email_address.is_empty() {
                o.display_name.clone()
            } else {
                o.email_address.clone()
            }
        });
        Self {
            id: f.id,
            name: f.name,
            mime_type: f.mime_type,
            md5: f.md5_checksum,
            size: f.size.and_then(|s| s.parse().ok()).unwrap_or(0),
            modified_ms,
            parents: f.parents,
            trashed: f.trashed,
            properties: f.properties,
            owned_by_me: f.owned_by_me,
            owner,
            last_modifying_user: f
                .last_modifying_user
                .map(|u| u.display_name)
                .filter(|n| !n.is_empty()),
            can_add_children: f.capabilities.can_add_children,
            web_view_link: f.web_view_link,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    next_page_token: Option<String>,
    #[serde(default)]
    files: Vec<FileJson>,
}

#[derive(Deserialize, Default)]
struct ApiErrorBody {
    #[serde(default)]
    error: ApiError,
}

#[derive(Deserialize, Default)]
struct ApiError {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ApiErrorItem>,
}

#[derive(Deserialize, Default)]
struct ApiErrorItem {
    #[serde(default)]
    reason: String,
}

fn is_rate_reason(r: &str) -> bool {
    matches!(
        r,
        "rateLimitExceeded" | "userRateLimitExceeded" | "sharingRateLimitExceeded" | "backendError"
    )
}

/// Quotes a value for a Drive `q` query, escaping `\` and `'` (SEC-005).
#[must_use]
pub fn escape_query(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn io_err(e: impl std::fmt::Display) -> RemoteError {
    RemoteError::Other(e.to_string())
}

/// Drive client. Cheap to clone.
pub struct DriveClient<T> {
    http: reqwest::Client,
    tokens: Arc<T>,
    api: String,
    upload: String,
    upload_origin: Option<url::Origin>,
    opts: ClientOptions,
}

impl<T> Clone for DriveClient<T> {
    fn clone(&self) -> Self {
        Self {
            http: self.http.clone(),
            tokens: Arc::clone(&self.tokens),
            api: self.api.clone(),
            upload: self.upload.clone(),
            upload_origin: self.upload_origin.clone(),
            opts: self.opts,
        }
    }
}

impl<T> std::fmt::Debug for DriveClient<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DriveClient")
            .field("api", &self.api)
            .finish_non_exhaustive()
    }
}

impl<T: TokenProvider> DriveClient<T> {
    fn build(tokens: Arc<T>, base: &str, https_only: bool, opts: ClientOptions) -> Result<Self, RemoteError> {
        let http = reqwest::Client::builder()
            .https_only(https_only)
            .user_agent(concat!("gd-sync/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(opts.request_timeout)
            .build()
            .map_err(|e| RemoteError::Other(e.to_string()))?;
        let upload = format!("{base}/upload/drive/v3");
        let upload_origin = url::Url::parse(&upload).ok().map(|u| u.origin());
        Ok(Self {
            http,
            tokens,
            api: format!("{base}/drive/v3"),
            upload,
            upload_origin,
            opts,
        })
    }

    /// The production client: HTTPS only, Google's API hosts.
    pub fn new(tokens: Arc<T>) -> Result<Self, RemoteError> {
        Self::build(
            tokens,
            "https://www.googleapis.com",
            true,
            ClientOptions::default(),
        )
    }

    /// A client for tests against a local mock server.
    ///
    /// # Panics
    /// If the HTTP client cannot be built (never with these settings).
    #[must_use]
    #[allow(clippy::expect_used)]
    pub fn for_tests(tokens: Arc<T>, base: &str, opts: ClientOptions) -> Self {
        Self::build(tokens, base.trim_end_matches('/'), false, opts).expect("client builds")
    }

    /// API base URL.
    #[must_use]
    pub fn api_base(&self) -> &str {
        &self.api
    }

    /// Upload base URL.
    #[must_use]
    pub fn upload_base(&self) -> &str {
        &self.upload
    }

    fn url(&self, base: &str, segments: &[&str]) -> Result<url::Url, RemoteError> {
        let mut u = url::Url::parse(base).map_err(io_err)?;
        u.path_segments_mut()
            .map_err(|()| io_err("bad base URL"))?
            .extend(segments);
        Ok(u)
    }

    /// Sends a request built by `make`, retrying 429, 5xx and rate-limit 403s with
    /// backoff, and refreshing the token once after a 401.
    async fn execute<F, Fut>(&self, transfer: bool, make: F) -> Result<Response, RemoteError>
    where
        F: Fn(String) -> Fut + Send + Sync,
        Fut: Future<Output = Result<RequestBuilder, RemoteError>> + Send,
    {
        let mut attempt: u32 = 0;
        let mut auth_retried = false;
        let mut last = RemoteError::Network("request was not sent".into());
        loop {
            if attempt >= self.opts.max_attempts.max(1) {
                return Err(last);
            }
            if attempt > 0 {
                let exp = self.opts.base_delay.saturating_mul(1u32 << (attempt - 1).min(6));
                let jitter = Duration::from_millis(u64::from(rand::random::<u8>()) % 250);
                tokio::time::sleep(exp.min(Duration::from_secs(64)) + jitter).await;
            }
            attempt += 1;
            let token = self
                .tokens
                .token()
                .await
                .map_err(|e| RemoteError::Auth(e.to_string()))?;
            let mut rb = make(token).await?;
            if !transfer {
                rb = rb.timeout(self.opts.request_timeout);
            }
            let resp = match rb.send().await {
                Ok(r) => r,
                Err(e) => {
                    last = RemoteError::Network(e.without_url().to_string());
                    continue;
                }
            };
            let status = resp.status();
            if status.is_success() {
                return Ok(resp);
            }
            let body: ApiErrorBody = resp.json().await.unwrap_or_default();
            let reason = body
                .error
                .errors
                .first()
                .map(|e| e.reason.clone())
                .unwrap_or_default();
            let message = if body.error.message.is_empty() {
                status.canonical_reason().unwrap_or("error").to_string()
            } else {
                body.error.message
            };
            match status {
                StatusCode::UNAUTHORIZED if !auth_retried => {
                    auth_retried = true;
                    self.tokens.invalidate();
                    attempt -= 1; // the refresh retry does not count
                    last = RemoteError::Auth(message);
                }
                StatusCode::UNAUTHORIZED => return Err(RemoteError::Auth(message)),
                StatusCode::TOO_MANY_REQUESTS => last = RemoteError::RateLimited(message),
                StatusCode::FORBIDDEN if is_rate_reason(&reason) => last = RemoteError::RateLimited(message),
                StatusCode::FORBIDDEN => return Err(RemoteError::Forbidden(message)),
                StatusCode::NOT_FOUND => return Err(RemoteError::NotFound(message)),
                s if s.is_server_error() => {
                    last = RemoteError::Network(format!("Drive server error {}: {message}", s.as_u16()))
                }
                s => return Err(RemoteError::Other(format!("Drive API {}: {message}", s.as_u16()))),
            }
        }
    }

    async fn get_json<D: serde::de::DeserializeOwned>(&self, u: url::Url) -> Result<D, RemoteError> {
        let u = &u;
        let resp = self
            .execute(false, |tok| async move {
                Ok(self.http.get(u.clone()).bearer_auth(tok))
            })
            .await?;
        resp.json::<D>()
            .await
            .map_err(|e| RemoteError::Network(e.without_url().to_string()))
    }

    async fn send_json(
        &self,
        method: Method,
        u: url::Url,
        body: serde_json::Value,
    ) -> Result<Response, RemoteError> {
        let (u, body, method) = (&u, &body, &method);
        self.execute(false, |tok| async move {
            Ok(self
                .http
                .request(method.clone(), u.clone())
                .bearer_auth(tok)
                .json(body))
        })
        .await
    }

    /// The signed-in user.
    pub async fn about(&self) -> Result<DriveUser, RemoteError> {
        #[derive(Deserialize)]
        struct About {
            user: DriveUser,
        }
        let mut u = self.url(&self.api, &["about"])?;
        u.query_pairs_mut()
            .append_pair("fields", "user(displayName,emailAddress)");
        Ok(self.get_json::<About>(u).await?.user)
    }

    /// All items matching a Drive query (every page).
    pub async fn query(&self, q: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        self.query_ordered(q, "folder,name", usize::MAX).await
    }

    /// Items matching a query in the given order, stopping after `limit` items.
    pub async fn query_ordered(
        &self,
        q: &str,
        order_by: &str,
        limit: usize,
    ) -> Result<Vec<RemoteFile>, RemoteError> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut u = self.url(&self.api, &["files"])?;
            {
                let mut qp = u.query_pairs_mut();
                qp.append_pair("q", q)
                    .append_pair("fields", &format!("nextPageToken,files({FILE_FIELDS})"))
                    .append_pair("pageSize", "1000")
                    .append_pair("supportsAllDrives", "true")
                    .append_pair("includeItemsFromAllDrives", "true")
                    .append_pair("corpora", "allDrives")
                    .append_pair("orderBy", order_by);
                if let Some(p) = &page {
                    qp.append_pair("pageToken", p);
                }
            }
            let list: FileList = self.get_json(u).await?;
            out.extend(list.files.into_iter().map(RemoteFile::from));
            if out.len() >= limit {
                out.truncate(limit);
                return Ok(out);
            }
            match list.next_page_token {
                Some(t) if !t.is_empty() => page = Some(t),
                _ => return Ok(out),
            }
        }
    }

    /// Folders for the folder picker. `parent` is one of:
    /// `"root"` (My Drive), `"shared"` (Shared with me), `"starred"`, `"recent"` (Suggested),
    /// `"drives"` (Shared drives), `"computers"` (Drive for desktop backups) or a folder ID.
    pub async fn list_folders(&self, parent: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        let base = format!("mimeType = '{FOLDER_MIME}' and trashed = false");
        match parent {
            "shared" => self.query(&format!("{base} and sharedWithMe = true")).await,
            "starred" => self.query(&format!("{base} and starred = true")).await,
            "recent" => self.query_ordered(&base, "viewedByMeTime desc", 25).await,
            "drives" => self.list_shared_drives().await,
            "computers" => self.list_computers().await,
            id => {
                self.query(&format!("{base} and {} in parents", escape_query(id)))
                    .await
            }
        }
    }

    /// Folders whose name contains `text` (the picker's search box).
    pub async fn search_folders(&self, text: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        let q = format!(
            "mimeType = '{FOLDER_MIME}' and trashed = false and name contains {}",
            escape_query(text)
        );
        self.query_ordered(&q, "name", 100).await
    }

    /// Shared drives the user is a member of, shown as folders.
    pub async fn list_shared_drives(&self) -> Result<Vec<RemoteFile>, RemoteError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct DriveCaps {
            #[serde(default)]
            can_add_children: bool,
        }
        #[derive(Deserialize)]
        struct SharedDrive {
            id: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            capabilities: Option<DriveCaps>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct DriveList {
            next_page_token: Option<String>,
            #[serde(default)]
            drives: Vec<SharedDrive>,
        }
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut u = self.url(&self.api, &["drives"])?;
            {
                let mut qp = u.query_pairs_mut();
                qp.append_pair("pageSize", "100").append_pair(
                    "fields",
                    "nextPageToken,drives(id,name,capabilities(canAddChildren))",
                );
                if let Some(p) = &page {
                    qp.append_pair("pageToken", p);
                }
            }
            let list: DriveList = self.get_json(u).await?;
            out.extend(list.drives.into_iter().map(|d| RemoteFile {
                id: d.id,
                name: d.name,
                mime_type: FOLDER_MIME.to_string(),
                owner: Some("Shared drive".into()),
                can_add_children: d.capabilities.is_some_and(|c| c.can_add_children),
                ..RemoteFile::default()
            }));
            match list.next_page_token {
                Some(t) if !t.is_empty() => page = Some(t),
                _ => return Ok(out),
            }
        }
    }

    /// Top-level folders of computers backed up with Google Drive for desktop
    /// (the "Computers" section). Drive's API has no direct listing for it; these
    /// are the user's own folders that sit outside My Drive (they have no parent).
    pub async fn list_computers(&self) -> Result<Vec<RemoteFile>, RemoteError> {
        let q = format!("mimeType = '{FOLDER_MIME}' and trashed = false and 'me' in owners");
        let all = self.query(&q).await?;
        Ok(all.into_iter().filter(|f| f.parents.is_empty()).collect())
    }

    /// Current position of the changes feed.
    pub async fn changes_start_token(&self) -> Result<String, RemoteError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Start {
            start_page_token: String,
        }
        let mut u = self.url(&self.api, &["changes", "startPageToken"])?;
        u.query_pairs_mut().append_pair("supportsAllDrives", "true");
        Ok(self.get_json::<Start>(u).await?.start_page_token)
    }

    /// Number of changes since `token`, and the new token.
    pub async fn changes_since(&self, token: &str) -> Result<(usize, String), RemoteError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Changes {
            next_page_token: Option<String>,
            new_start_page_token: Option<String>,
            #[serde(default)]
            changes: Vec<serde_json::Value>,
        }
        let mut count = 0;
        let mut tok = token.to_string();
        loop {
            let mut u = self.url(&self.api, &["changes"])?;
            u.query_pairs_mut()
                .append_pair("pageToken", &tok)
                .append_pair("pageSize", "1000")
                .append_pair("fields", "nextPageToken,newStartPageToken,changes(fileId)")
                .append_pair("supportsAllDrives", "true")
                .append_pair("includeItemsFromAllDrives", "true");
            let c: Changes = self.get_json(u).await?;
            count += c.changes.len();
            if let Some(n) = c.new_start_page_token {
                return Ok((count, n));
            }
            match c.next_page_token {
                Some(n) if !n.is_empty() => tok = n,
                _ => return Ok((count, tok)),
            }
        }
    }

    async fn resumable(
        &self,
        method: Method,
        u: url::Url,
        meta: serde_json::Value,
        local: &Path,
    ) -> Result<RemoteFile, RemoteError> {
        let size = tokio::fs::metadata(local).await.map_err(io_err)?.len();
        let size_s = size.to_string();
        let mut u = u;
        u.query_pairs_mut()
            .append_pair("uploadType", "resumable")
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", FILE_FIELDS);
        let (uref, meta_ref, method_ref, size_ref) = (&u, &meta, &method, &size_s);
        let init = self
            .execute(false, |tok| async move {
                Ok(self
                    .http
                    .request(method_ref.clone(), uref.clone())
                    .bearer_auth(tok)
                    .header(CONTENT_TYPE, "application/json; charset=UTF-8")
                    .header("X-Upload-Content-Length", size_ref.as_str())
                    .json(meta_ref))
            })
            .await?;
        let session = init
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| url::Url::parse(s).ok())
            .ok_or_else(|| RemoteError::Other("Drive did not return an upload session".into()))?;
        // SEC-004: the bearer token only goes to the upload API's own origin.
        if Some(session.origin()) != self.upload_origin {
            return Err(RemoteError::Other(
                "refusing untrusted upload URL returned by the server".into(),
            ));
        }
        let session_ref = &session;
        let resp = self
            .execute(true, |tok| async move {
                let f = tokio::fs::File::open(local).await.map_err(io_err)?;
                Ok(self
                    .http
                    .put(session_ref.clone())
                    .bearer_auth(tok)
                    .header(CONTENT_LENGTH, size_ref.as_str())
                    .body(f))
            })
            .await?;
        let f: FileJson = resp
            .json()
            .await
            .map_err(|e| RemoteError::Network(e.without_url().to_string()))?;
        Ok(f.into())
    }
}

fn rfc3339_ms(ms: i64) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

impl<T: TokenProvider + 'static> Remote for DriveClient<T> {
    async fn get_file(&self, id: &str) -> Result<RemoteFile, RemoteError> {
        let mut u = self.url(&self.api, &["files", id])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", FILE_FIELDS);
        Ok(self.get_json::<FileJson>(u).await?.into())
    }

    async fn list_children(&self, folder_id: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        self.query(&format!(
            "{} in parents and trashed = false",
            escape_query(folder_id)
        ))
        .await
    }

    async fn download_to(&self, id: &str, dest: &Path) -> Result<(), RemoteError> {
        let mut u = self.url(&self.api, &["files", id])?;
        u.query_pairs_mut()
            .append_pair("alt", "media")
            .append_pair("supportsAllDrives", "true");
        let uref = &u;
        let resp = self
            .execute(true, |tok| async move {
                Ok(self.http.get(uref.clone()).bearer_auth(tok))
            })
            .await?;
        let mut file = tokio::fs::File::create(dest).await.map_err(io_err)?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| RemoteError::Network(e.without_url().to_string()))?;
            file.write_all(&chunk).await.map_err(io_err)?;
        }
        file.flush().await.map_err(io_err)?;
        file.sync_all().await.map_err(io_err)?;
        Ok(())
    }

    async fn create_folder(
        &self,
        parent: &str,
        name: &str,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let mut u = self.url(&self.api, &["files"])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", FILE_FIELDS);
        let body = json!({"name": name, "mimeType": FOLDER_MIME, "parents": [parent], "properties": props});
        let resp = self.send_json(Method::POST, u, body).await?;
        let f: FileJson = resp
            .json()
            .await
            .map_err(|e| RemoteError::Network(e.without_url().to_string()))?;
        Ok(f.into())
    }

    async fn upload(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let u = self.url(&self.upload, &["files"])?;
        let meta = json!({"name": name, "parents": [parent], "modifiedTime": rfc3339_ms(modified_ms), "properties": props});
        self.resumable(Method::POST, u, meta, local).await
    }

    async fn update(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        let u = self.url(&self.upload, &["files", id])?;
        let meta = json!({"modifiedTime": rfc3339_ms(modified_ms), "properties": props});
        self.resumable(Method::PATCH, u, meta, local).await
    }

    async fn trash(&self, id: &str, parent: Option<&str>) -> Result<(), RemoteError> {
        let mut u = self.url(&self.api, &["files", id])?;
        u.query_pairs_mut().append_pair("supportsAllDrives", "true");
        match self
            .send_json(Method::PATCH, u.clone(), json!({"trashed": true}))
            .await
        {
            Ok(_) => Ok(()),
            Err(RemoteError::Forbidden(_)) if parent.is_some() => {
                // Not the owner: remove it from the shared folder instead (NET-009).
                u.query_pairs_mut()
                    .append_pair("removeParents", parent.unwrap_or_default());
                self.send_json(Method::PATCH, u, json!({})).await.map(|_| ())
            }
            Err(e) => Err(e),
        }
    }
}
