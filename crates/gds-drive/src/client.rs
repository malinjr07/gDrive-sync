//! A small Google Drive v3 REST client with retries, used by the sync engine.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt;
use gds_core::ownership::SHARING_LIMIT;
use gds_core::remote::{Change, Meter, Props, Remote, RemoteError, RemoteFile, FOLDER_MIME};

use crate::quota::{units_for, QuotaGate};
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, LOCATION, RANGE};
use reqwest::{Method, RequestBuilder, Response, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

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
    /// Bytes sent per upload request (a multiple of 256 KiB). A dropped connection
    /// costs at most one chunk: the upload resumes where Drive says it stopped.
    pub upload_chunk: u64,
    /// Drive quota units this client may use per rolling minute (NET-022).
    pub quota_units_per_min: u64,
}

/// Drive requires upload chunks to be multiples of this.
const CHUNK_UNIT: u64 = 256 * 1024;

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            max_attempts: 6,
            base_delay: Duration::from_secs(1),
            request_timeout: Duration::from_secs(60),
            upload_chunk: 16 * 1024 * 1024,
            quota_units_per_min: crate::quota::DEFAULT_UNITS_PER_MIN,
        }
    }
}

/// One step of a folder's path.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PathNode {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    parents: Vec<String>,
    #[serde(default)]
    owned_by_me: bool,
    #[serde(default)]
    drive_id: Option<String>,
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
    /// Google's stable ID for the account (Drive's permission ID).
    #[serde(default)]
    pub permission_id: Option<String>,
    /// Address of the profile picture, on Google's picture host.
    #[serde(default)]
    pub photo_link: Option<String>,
}

/// Google storage use of the signed-in account (UI-020).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct StorageQuota {
    /// Bytes in use across Drive, Gmail and Photos.
    pub usage: u64,
    /// Total bytes available (None for unlimited plans).
    pub limit: Option<u64>,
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

/// A network error with its whole cause chain ("error sending request: connection
/// reset by peer"), never the URL. reqwest's own text stops at the first line,
/// which hides why a transfer failed (NET-019).
fn net_err(e: reqwest::Error) -> RemoteError {
    let e = e.without_url();
    let mut msg = e.to_string();
    if e.is_timeout() && !msg.contains("timed out") {
        msg.push_str(": timed out");
    }
    let mut src = std::error::Error::source(&e);
    while let Some(s) = src {
        let part = s.to_string();
        if !part.is_empty() && !msg.contains(&part) {
            msg.push_str(": ");
            msg.push_str(&part);
        }
        src = std::error::Error::source(s);
    }
    RemoteError::Network(msg)
}

/// Streams `len` bytes of `f` from its current position without loading them into
/// memory (30 parallel 16 MiB chunks would otherwise hold ~0.5 GB).
/// Each block read is counted on `meter` (UI-018).
fn file_body(f: tokio::fs::File, len: u64, meter: Meter) -> reqwest::Body {
    let stream = futures_util::stream::try_unfold((f, len, meter), |(mut f, left, meter)| async move {
        if left == 0 {
            return Ok::<_, std::io::Error>(None);
        }
        let mut buf = vec![0u8; usize::try_from(left.min(256 * 1024)).unwrap_or(256 * 1024)];
        let n = f.read(&mut buf).await?;
        if n == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "file got shorter while uploading",
            ));
        }
        buf.truncate(n);
        meter.add(n as u64);
        Ok(Some((buf, (f, left - n as u64, meter))))
    });
    reqwest::Body::wrap_stream(stream)
}

/// What Drive said about an upload session.
enum UploadState {
    /// Bytes `0..n` are stored; send the rest.
    Partial(u64),
    /// The upload is complete.
    Done(Box<FileJson>),
}

/// The next byte Drive wants, from a 308 reply's `Range: bytes=0-N` header.
fn next_offset(resp: &Response) -> u64 {
    resp.headers()
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('-').next())
        .and_then(|n| n.trim().parse::<u64>().ok())
        .map_or(0, |last| last + 1)
}

/// Drive client. Cheap to clone.
pub struct DriveClient<T> {
    http: reqwest::Client,
    /// Uploads and downloads: HTTP/1.1, one connection per transfer, so one dropped
    /// connection cannot fail every parallel transfer at once (HTTP/2 would carry
    /// them all on a single connection).
    xfer: reqwest::Client,
    tokens: Arc<T>,
    api: String,
    upload: String,
    upload_origin: Option<url::Origin>,
    opts: ClientOptions,
    /// Shared by all clones, so sync and ownership jobs share one budget.
    quota: Arc<QuotaGate>,
    /// A second budget shared with the other accounts on this computer (ACCT-020).
    shared_quota: Option<Arc<QuotaGate>>,
}

impl<T> Clone for DriveClient<T> {
    fn clone(&self) -> Self {
        Self {
            http: self.http.clone(),
            xfer: self.xfer.clone(),
            tokens: Arc::clone(&self.tokens),
            api: self.api.clone(),
            upload: self.upload.clone(),
            upload_origin: self.upload_origin.clone(),
            opts: self.opts,
            quota: Arc::clone(&self.quota),
            shared_quota: self.shared_quota.clone(),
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
        let xfer = reqwest::Client::builder()
            .https_only(https_only)
            .user_agent(concat!("gd-sync/", env!("CARGO_PKG_VERSION")))
            .http1_only()
            // (Drive answers an unfinished chunk with 308 and no Location; reqwest only
            // follows redirects that have one, and drops the token across hosts.)
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(opts.request_timeout.saturating_mul(2))
            .tcp_keepalive(Duration::from_secs(30))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| RemoteError::Other(e.to_string()))?;
        let upload = format!("{base}/upload/drive/v3");
        let upload_origin = url::Url::parse(&upload).ok().map(|u| u.origin());
        Ok(Self {
            http,
            xfer,
            tokens,
            api: format!("{base}/drive/v3"),
            upload,
            upload_origin,
            quota: Arc::new(QuotaGate::per_minute(opts.quota_units_per_min)),
            shared_quota: None,
            opts,
        })
    }

    /// Also counts every request against `gate`, a budget shared by all accounts.
    #[must_use]
    pub fn with_shared_quota(mut self, gate: Arc<QuotaGate>) -> Self {
        self.shared_quota = Some(gate);
        self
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

    pub(crate) fn url(&self, base: &str, segments: &[&str]) -> Result<url::Url, RemoteError> {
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
            let units = rb
                .try_clone()
                .and_then(|b| b.build().ok())
                .map_or(50, |r| units_for(r.method(), r.url()));
            self.quota.take(units).await;
            if let Some(shared) = &self.shared_quota {
                shared.take(units).await;
            }
            if !transfer {
                rb = rb.timeout(self.opts.request_timeout);
            }
            let resp = match rb.send().await {
                Ok(r) => r,
                Err(e) => {
                    last = net_err(e);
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
                // The account's sharing limit (often its email limit) is not lifted
                // by retrying for a minute: hand it to the caller at once (OWN-004).
                StatusCode::FORBIDDEN if reason == "sharingRateLimitExceeded" => {
                    return Err(RemoteError::RateLimited(format!("{SHARING_LIMIT}: {message}")));
                }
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

    pub(crate) async fn get_json<D: serde::de::DeserializeOwned>(
        &self,
        u: url::Url,
    ) -> Result<D, RemoteError> {
        let u = &u;
        let resp = self
            .execute(false, |tok| async move {
                Ok(self.http.get(u.clone()).bearer_auth(tok))
            })
            .await?;
        resp.json::<D>().await.map_err(net_err)
    }

    pub(crate) async fn send_json(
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
            .append_pair("fields", "user(displayName,emailAddress,permissionId,photoLink)");
        Ok(self.get_json::<About>(u).await?.user)
    }

    /// The account's storage use.
    pub async fn storage_quota(&self) -> Result<StorageQuota, RemoteError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            #[serde(default)]
            usage: Option<String>,
            #[serde(default)]
            limit: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct About {
            storage_quota: Raw,
        }
        let mut u = self.url(&self.api, &["about"])?;
        u.query_pairs_mut()
            .append_pair("fields", "storageQuota(usage,limit)");
        let q = self.get_json::<About>(u).await?.storage_quota;
        Ok(StorageQuota {
            usage: q.usage.and_then(|v| v.parse().ok()).unwrap_or(0),
            limit: q.limit.and_then(|v| v.parse().ok()),
        })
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

    /// Where a Drive folder sits, top first, for display (NET-021):
    /// `["My Drive", "Work", "Reels"]`, `["Shared drives", "Team", "Assets"]`,
    /// `["Shared with me", "From Ana"]` or `["Computers", "Laptop", "Docs"]`.
    pub async fn folder_path(&self, id: &str) -> Result<Vec<String>, RemoteError> {
        let my_root = self.path_node("root").await.map(|n| n.id).unwrap_or_default();
        let mut names = Vec::new();
        let mut cur = self.path_node(id).await?;
        for _ in 0..64 {
            if !my_root.is_empty() && cur.id == my_root {
                names.push("My Drive".to_string());
                break;
            }
            if cur.drive_id.as_deref() == Some(cur.id.as_str()) {
                let name = self
                    .drive_name(&cur.id)
                    .await
                    .unwrap_or_else(|_| cur.name.clone());
                names.push(name);
                names.push("Shared drives".to_string());
                break;
            }
            names.push(cur.name.clone());
            let Some(parent) = cur.parents.first().cloned() else {
                // A top-level folder outside My Drive: a backed-up computer if it is
                // ours, otherwise something shared with us.
                names.push(
                    if cur.owned_by_me {
                        "Computers"
                    } else {
                        "Shared with me"
                    }
                    .to_string(),
                );
                break;
            };
            match self.path_node(&parent).await {
                Ok(n) => cur = n,
                // We cannot see above this folder: it was shared with us.
                Err(RemoteError::NotFound(_) | RemoteError::Forbidden(_)) => {
                    names.push("Shared with me".to_string());
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        names.reverse();
        Ok(names)
    }

    async fn path_node(&self, id: &str) -> Result<PathNode, RemoteError> {
        let mut u = self.url(&self.api, &["files", id])?;
        u.query_pairs_mut()
            .append_pair("supportsAllDrives", "true")
            .append_pair("fields", "id,name,parents,ownedByMe,driveId");
        self.get_json::<PathNode>(u).await
    }

    async fn drive_name(&self, id: &str) -> Result<String, RemoteError> {
        #[derive(Deserialize)]
        struct DriveName {
            #[serde(default)]
            name: String,
        }
        let mut u = self.url(&self.api, &["drives", id])?;
        u.query_pairs_mut().append_pair("fields", "name");
        Ok(self.get_json::<DriveName>(u).await?.name)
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

    /// Drive's change log since `token`, with every changed item's full details,
    /// oldest first, and the new position (SCALE-001). Pages are followed to the
    /// end. Changes to a shared drive itself (not to an item in it) are skipped.
    pub async fn changes_list(&self, token: &str) -> Result<(Vec<Change>, String), RemoteError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct ChangeJson {
            file_id: Option<String>,
            #[serde(default)]
            removed: bool,
            file: Option<FileJson>,
            change_type: Option<String>,
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Changes {
            next_page_token: Option<String>,
            new_start_page_token: Option<String>,
            #[serde(default)]
            changes: Vec<ChangeJson>,
        }
        let fields =
            format!("nextPageToken,newStartPageToken,changes(fileId,removed,changeType,file({FILE_FIELDS}))");
        let mut out = Vec::new();
        let mut tok = token.to_string();
        loop {
            let mut u = self.url(&self.api, &["changes"])?;
            u.query_pairs_mut()
                .append_pair("pageToken", &tok)
                .append_pair("pageSize", "1000")
                .append_pair("fields", &fields)
                .append_pair("includeRemoved", "true")
                .append_pair("supportsAllDrives", "true")
                .append_pair("includeItemsFromAllDrives", "true");
            let c: Changes = self.get_json(u).await?;
            for ch in c.changes {
                if ch.change_type.as_deref() == Some("drive") {
                    continue;
                }
                let file = ch.file.map(RemoteFile::from);
                let Some(file_id) = ch.file_id.or_else(|| file.as_ref().map(|f| f.id.clone())) else {
                    continue;
                };
                out.push(Change {
                    file_id,
                    removed: ch.removed,
                    file,
                });
            }
            if let Some(n) = c.new_start_page_token {
                return Ok((out, n));
            }
            match c.next_page_token {
                Some(n) if !n.is_empty() => tok = n,
                _ => return Ok((out, tok)),
            }
        }
    }

    async fn resumable(
        &self,
        method: Method,
        u: url::Url,
        meta: serde_json::Value,
        local: &Path,
        meter: &Meter,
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
        self.send_upload(&session, local, size, meter).await
    }

    /// Sends the file to an upload session in chunks. After a dropped connection or a
    /// server error it asks Drive how much arrived and continues from there, instead
    /// of starting the whole file again (NET-019).
    async fn send_upload(
        &self,
        session: &url::Url,
        local: &Path,
        size: u64,
        meter: &Meter,
    ) -> Result<RemoteFile, RemoteError> {
        let chunk = (self.opts.upload_chunk / CHUNK_UNIT).max(1) * CHUNK_UNIT;
        let max = self.opts.max_attempts.max(1);
        let mut offset: u64 = 0;
        let mut failures: u32 = 0;
        let mut auth_retried = false;
        loop {
            // Everything is sent but Drive has not confirmed the file yet: ask.
            let ask = size > 0 && offset >= size;
            let sent = if ask {
                self.query_upload(session, size).await
            } else {
                let end = (offset + chunk).min(size);
                self.put_chunk(session, local, offset, end, size, meter).await
            };
            let result = match sent {
                // A dropped connection or server error: ask Drive what it stored.
                Err(e) if is_retryable(&e) => {
                    failures += 1;
                    if failures >= max {
                        return Err(e);
                    }
                    self.backoff(failures).await;
                    match self.query_upload(session, size).await {
                        Err(q) if is_retryable(&q) => continue,
                        other => other,
                    }
                }
                Ok(UploadState::Partial(n)) if n <= offset => {
                    // Drive took nothing new: count it so this cannot loop forever.
                    failures += 1;
                    if failures >= max {
                        return Err(RemoteError::Network(
                            "Drive did not accept the upload data".into(),
                        ));
                    }
                    self.backoff(failures).await;
                    Ok(UploadState::Partial(n))
                }
                other => other,
            };
            match result {
                Ok(UploadState::Done(f)) => return Ok((*f).into()),
                Ok(UploadState::Partial(n)) => {
                    if n > size {
                        return Err(RemoteError::Other(
                            "Drive reported more bytes than the file has".into(),
                        ));
                    }
                    if n > offset {
                        failures = 0;
                    }
                    offset = n;
                }
                Err(RemoteError::Auth(_)) if !auth_retried => {
                    auth_retried = true;
                    self.tokens.invalidate();
                }
                Err(e) => return Err(e),
            }
        }
    }

    async fn backoff(&self, failures: u32) {
        let exp = self
            .opts
            .base_delay
            .saturating_mul(1u32 << (failures.saturating_sub(1)).min(6));
        let jitter = Duration::from_millis(u64::from(rand::random::<u8>()) % 250);
        tokio::time::sleep(exp.min(Duration::from_secs(64)) + jitter).await;
    }

    /// Sends bytes `offset..end` of `size`.
    async fn put_chunk(
        &self,
        session: &url::Url,
        local: &Path,
        offset: u64,
        end: u64,
        size: u64,
        meter: &Meter,
    ) -> Result<UploadState, RemoteError> {
        // Bytes Drive already holds; a resent chunk counts up from here again.
        meter.set(offset);
        let tok = self
            .tokens
            .token()
            .await
            .map_err(|e| RemoteError::Auth(e.to_string()))?;
        let len = end - offset;
        let mut rb = self
            .xfer
            .put(session.clone())
            .bearer_auth(tok)
            .header(CONTENT_LENGTH, len.to_string());
        if size == 0 {
            rb = rb.body(Vec::new());
        } else {
            let mut f = tokio::fs::File::open(local).await.map_err(io_err)?;
            f.seek(std::io::SeekFrom::Start(offset)).await.map_err(io_err)?;
            rb = rb
                .header(CONTENT_RANGE, format!("bytes {offset}-{}/{size}", end - 1))
                .body(file_body(f, len, meter.clone()));
        }
        let resp = rb.send().await.map_err(net_err)?;
        upload_reply(resp).await
    }

    /// Asks an upload session how many bytes it has.
    async fn query_upload(&self, session: &url::Url, size: u64) -> Result<UploadState, RemoteError> {
        let tok = self
            .tokens
            .token()
            .await
            .map_err(|e| RemoteError::Auth(e.to_string()))?;
        let resp = self
            .xfer
            .put(session.clone())
            .bearer_auth(tok)
            .header(CONTENT_LENGTH, "0")
            .header(CONTENT_RANGE, format!("bytes */{size}"))
            .timeout(self.opts.request_timeout)
            .send()
            .await
            .map_err(net_err)?;
        upload_reply(resp).await
    }
}

fn is_retryable(e: &RemoteError) -> bool {
    matches!(e, RemoteError::Network(_) | RemoteError::RateLimited(_))
}

/// Reads a reply from an upload session.
async fn upload_reply(resp: Response) -> Result<UploadState, RemoteError> {
    let status = resp.status();
    if status.as_u16() == 308 {
        return Ok(UploadState::Partial(next_offset(&resp)));
    }
    if status.is_success() {
        let f: FileJson = resp.json().await.map_err(net_err)?;
        return Ok(UploadState::Done(Box::new(f)));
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
    Err(match status {
        StatusCode::UNAUTHORIZED => RemoteError::Auth(message),
        StatusCode::TOO_MANY_REQUESTS => RemoteError::RateLimited(message),
        StatusCode::FORBIDDEN if is_rate_reason(&reason) => RemoteError::RateLimited(message),
        StatusCode::FORBIDDEN => RemoteError::Forbidden(message),
        // The session expired (about a week) or was lost: the next run starts a new one.
        StatusCode::NOT_FOUND | StatusCode::GONE => {
            RemoteError::Other(format!("upload session expired ({message}); will start again"))
        }
        s if s.is_server_error() => {
            RemoteError::Network(format!("Drive server error {}: {message}", s.as_u16()))
        }
        s => RemoteError::Other(format!("Drive upload {}: {message}", s.as_u16())),
    })
}

impl<T: TokenProvider> DriveClient<T> {
    /// Downloads into `dest`. If the connection drops part-way, continues from the
    /// bytes already written with a `Range` request (NET-020).
    async fn download_resuming(&self, u: &url::Url, dest: &Path, meter: &Meter) -> Result<(), RemoteError> {
        let mut file = tokio::fs::File::create(dest).await.map_err(io_err)?;
        let mut written: u64 = 0;
        let mut failures: u32 = 0;
        loop {
            let from = written;
            let resp = self
                .execute(true, |tok| async move {
                    let mut rb = self.xfer.get(u.clone()).bearer_auth(tok);
                    if from > 0 {
                        rb = rb.header(RANGE, format!("bytes={from}-"));
                    }
                    Ok(rb)
                })
                .await?;
            if written > 0 && resp.status() != StatusCode::PARTIAL_CONTENT {
                // The server sent the whole file again: start over.
                file.set_len(0).await.map_err(io_err)?;
                file.seek(std::io::SeekFrom::Start(0)).await.map_err(io_err)?;
                written = 0;
                meter.set(0);
            }
            let mut stream = resp.bytes_stream();
            let mut broke = None;
            while let Some(chunk) = stream.next().await {
                match chunk {
                    Ok(c) => {
                        file.write_all(&c).await.map_err(io_err)?;
                        written += c.len() as u64;
                        meter.set(written);
                    }
                    Err(e) => {
                        broke = Some(net_err(e));
                        break;
                    }
                }
            }
            match broke {
                None => break,
                Some(e) => {
                    failures += 1;
                    if failures >= self.opts.max_attempts.max(1) {
                        return Err(e);
                    }
                    self.backoff(failures).await;
                }
            }
        }
        file.flush().await.map_err(io_err)?;
        file.sync_all().await.map_err(io_err)?;
        Ok(())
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
        self.download_resuming(&u, dest, &Meter::new()).await
    }

    async fn download_metered(&self, id: &str, dest: &Path, meter: &Meter) -> Result<(), RemoteError> {
        let mut u = self.url(&self.api, &["files", id])?;
        u.query_pairs_mut()
            .append_pair("alt", "media")
            .append_pair("supportsAllDrives", "true");
        self.download_resuming(&u, dest, meter).await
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
        let f: FileJson = resp.json().await.map_err(net_err)?;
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
        self.upload_metered(parent, name, local, modified_ms, props, &Meter::new())
            .await
    }

    async fn upload_metered(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
        meter: &Meter,
    ) -> Result<RemoteFile, RemoteError> {
        let u = self.url(&self.upload, &["files"])?;
        let meta = json!({"name": name, "parents": [parent], "modifiedTime": rfc3339_ms(modified_ms), "properties": props});
        self.resumable(Method::POST, u, meta, local, meter).await
    }

    async fn update(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        self.update_metered(id, local, modified_ms, props, &Meter::new())
            .await
    }

    async fn update_metered(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
        meter: &Meter,
    ) -> Result<RemoteFile, RemoteError> {
        let u = self.url(&self.upload, &["files", id])?;
        let meta = json!({"modifiedTime": rfc3339_ms(modified_ms), "properties": props});
        self.resumable(Method::PATCH, u, meta, local, meter).await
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
