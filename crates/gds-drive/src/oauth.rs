//! OAuth 2.0 for native apps (RFC 8252) with PKCE (RFC 7636), following the
//! OAuth Security BCP (RFC 9700): the system browser does the sign-in, Google
//! redirects to a one-shot listener on 127.0.0.1, and `state` plus PKCE S256
//! protect the code.

use std::fmt;
use std::net::SocketAddr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::AuthError;

/// Full Drive access: needed to mirror existing folders, including ones shared with edit access.
pub const DRIVE_SCOPE: &str = "https://www.googleapis.com/auth/drive";

/// OAuth endpoints (Google's by default; tests point them at a mock server).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    /// Authorization endpoint (opened in the browser).
    pub auth_url: String,
    /// Token endpoint.
    pub token_url: String,
    /// Revocation endpoint.
    pub revoke_url: String,
}

impl Endpoints {
    /// Google's endpoints.
    #[must_use]
    pub fn google() -> Self {
        Self {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            revoke_url: "https://oauth2.googleapis.com/revoke".into(),
        }
    }
}

/// The user's own Google Cloud "Desktop app" OAuth client.
#[derive(Clone, PartialEq, Eq)]
pub struct ClientCreds {
    /// Client ID.
    pub client_id: String,
    /// Client secret (not confidential for desktop apps, but never logged).
    pub client_secret: String,
}

impl fmt::Debug for ClientCreds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientCreds")
            .field("client_id", &self.client_id)
            .field("client_secret", &"<redacted>")
            .finish()
    }
}

/// Tokens for one Google account.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    /// Short-lived access token.
    pub access_token: String,
    /// Long-lived refresh token.
    pub refresh_token: String,
    /// When the access token expires (Unix ms).
    pub expires_at_ms: i64,
    /// Account email, once known.
    #[serde(default)]
    pub email: Option<String>,
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Token")
            .field("access_token", &"<redacted>")
            .field("refresh_token", &"<redacted>")
            .field("expires_at_ms", &self.expires_at_ms)
            .field("email", &self.email)
            .finish()
    }
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn random_b64(bytes: usize) -> String {
    let b: Vec<u8> = (0..bytes).map(|_| rand::random::<u8>()).collect();
    URL_SAFE_NO_PAD.encode(b)
}

/// A fresh PKCE code verifier: 43 characters from the unreserved set.
#[must_use]
pub fn pkce_verifier() -> String {
    random_b64(32)
}

/// The S256 code challenge for a verifier.
#[must_use]
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// A fresh `state` value (128 bits).
#[must_use]
pub fn random_state() -> String {
    random_b64(16)
}

/// The URL to open in the system browser.
#[must_use]
pub fn build_auth_url(
    e: &Endpoints,
    client_id: &str,
    redirect: &str,
    challenge: &str,
    state: &str,
) -> String {
    let params = [
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", DRIVE_SCOPE),
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("state", state),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
    ];
    match url::Url::parse_with_params(&e.auth_url, &params) {
        Ok(u) => u.to_string(),
        Err(_) => e.auth_url.clone(),
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    error: Option<String>,
}

async fn post_token(
    http: &reqwest::Client,
    url: &str,
    form: &[(&str, &str)],
) -> Result<TokenResponse, AuthError> {
    let resp = http
        .post(url)
        .form(form)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|e| AuthError::Http(e.without_url().to_string()))?;
    let status = resp.status();
    let body: TokenResponse = resp.json().await.unwrap_or(TokenResponse {
        access_token: None,
        refresh_token: None,
        expires_in: None,
        error: None,
    });
    if !status.is_success() || body.access_token.is_none() {
        let code = body.error.clone().unwrap_or_else(|| "no error code".into());
        if code == "invalid_grant" {
            return Err(AuthError::InvalidGrant);
        }
        return Err(AuthError::Http(format!(
            "token endpoint returned {} ({code})",
            status.as_u16()
        )));
    }
    Ok(body)
}

fn expiry(expires_in: Option<i64>) -> i64 {
    now_ms() + (expires_in.unwrap_or(3600) - 60).max(0) * 1000
}

/// Exchanges an authorization code for tokens.
pub async fn exchange_code(
    http: &reqwest::Client,
    e: &Endpoints,
    c: &ClientCreds,
    code: &str,
    redirect: &str,
    verifier: &str,
) -> Result<Token, AuthError> {
    let r = post_token(
        http,
        &e.token_url,
        &[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &c.client_id),
            ("client_secret", &c.client_secret),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ],
    )
    .await?;
    let refresh_token = r
        .refresh_token
        .filter(|t| !t.is_empty())
        .ok_or(AuthError::NoRefreshToken)?;
    Ok(Token {
        access_token: r.access_token.unwrap_or_default(),
        refresh_token,
        expires_at_ms: expiry(r.expires_in),
        email: None,
    })
}

/// Gets a new access token. The returned token keeps `refresh_token` unless Google sent a new one.
pub async fn refresh(
    http: &reqwest::Client,
    e: &Endpoints,
    c: &ClientCreds,
    refresh_token: &str,
) -> Result<Token, AuthError> {
    let r = post_token(
        http,
        &e.token_url,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token),
            ("client_id", &c.client_id),
            ("client_secret", &c.client_secret),
        ],
    )
    .await?;
    Ok(Token {
        access_token: r.access_token.unwrap_or_default(),
        refresh_token: r
            .refresh_token
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| refresh_token.to_string()),
        expires_at_ms: expiry(r.expires_in),
        email: None,
    })
}

/// Revokes a token at Google (best effort).
pub async fn revoke(http: &reqwest::Client, e: &Endpoints, token: &str) -> Result<(), AuthError> {
    http.post(&e.revoke_url)
        .form(&[("token", token)])
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|e| AuthError::Http(e.without_url().to_string()))?;
    Ok(())
}

/// A sign-in in progress: open [`PendingLogin::auth_url`] in the system browser,
/// then await [`PendingLogin::wait`].
pub struct PendingLogin {
    /// URL to open in the browser.
    pub auth_url: String,
    listener: TcpListener,
    addr: SocketAddr,
    http: reqwest::Client,
    endpoints: Endpoints,
    creds: ClientCreds,
    verifier: String,
    state: String,
    redirect: String,
}

impl fmt::Debug for PendingLogin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingLogin")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

/// Starts a sign-in: binds a listener on 127.0.0.1 with a random port (RFC 8252 §7.3, §8.3).
pub async fn start_login(
    http: reqwest::Client,
    endpoints: Endpoints,
    creds: ClientCreds,
) -> Result<PendingLogin, AuthError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| AuthError::Io(e.to_string()))?;
    let addr = listener.local_addr().map_err(|e| AuthError::Io(e.to_string()))?;
    let redirect = format!("http://127.0.0.1:{}/", addr.port());
    let verifier = pkce_verifier();
    let state = random_state();
    let auth_url = build_auth_url(
        &endpoints,
        &creds.client_id,
        &redirect,
        &pkce_challenge(&verifier),
        &state,
    );
    Ok(PendingLogin {
        auth_url,
        listener,
        addr,
        http,
        endpoints,
        creds,
        verifier,
        state,
        redirect,
    })
}

struct Callback {
    path: String,
    params: Vec<(String, String)>,
}

async fn read_request(sock: &mut TcpStream) -> Option<Callback> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    let read = async {
        while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 16 * 1024 {
            match sock.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(5), read).await.ok()?;
    let head = String::from_utf8_lossy(&buf);
    let line = head.lines().next()?;
    let mut parts = line.split(' ');
    if parts.next()? != "GET" {
        return None;
    }
    let target = parts.next()?;
    let u = url::Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    Some(Callback {
        path: u.path().to_string(),
        params: u.query_pairs().into_owned().collect(),
    })
}

async fn respond(sock: &mut TcpStream, status: &str, title: &str, text: &str) {
    let body = format!(
        "<!doctype html><meta charset=\"utf-8\"><title>GD Sync</title>\
         <body style=\"font-family:system-ui;margin:3em\"><h2>{title}</h2><p>{text}</p></body>"
    );
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(resp.as_bytes()).await;
    let _ = sock.shutdown().await;
}

impl PendingLogin {
    /// The listener's address (always loopback).
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Waits for Google's redirect and exchanges the code. Wrong `state`,
    /// wrong paths and other requests are answered and ignored.
    pub async fn wait(self, timeout: Duration) -> Result<Token, AuthError> {
        tokio::time::timeout(timeout, self.run())
            .await
            .map_err(|_| AuthError::Timeout)?
    }

    async fn run(self) -> Result<Token, AuthError> {
        loop {
            let (mut sock, peer) = self
                .listener
                .accept()
                .await
                .map_err(|e| AuthError::Io(e.to_string()))?;
            if !peer.ip().is_loopback() {
                continue;
            }
            let Some(cb) = read_request(&mut sock).await else {
                respond(&mut sock, "400 Bad Request", "Bad request", "").await;
                continue;
            };
            if cb.path != "/" {
                respond(&mut sock, "404 Not Found", "Not found", "").await;
                continue;
            }
            let get = |k: &str| cb.params.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
            if get("state").as_deref() != Some(self.state.as_str()) {
                respond(
                    &mut sock,
                    "400 Bad Request",
                    "Sign-in check failed",
                    "Please start sign-in again from GD Sync.",
                )
                .await;
                continue;
            }
            if let Some(err) = get("error") {
                respond(
                    &mut sock,
                    "200 OK",
                    "Sign-in cancelled",
                    "You can close this tab.",
                )
                .await;
                let code: String = err
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .take(64)
                    .collect();
                return Err(AuthError::Denied(code));
            }
            let Some(code) = get("code") else {
                respond(&mut sock, "400 Bad Request", "Missing code", "").await;
                continue;
            };
            return match exchange_code(
                &self.http,
                &self.endpoints,
                &self.creds,
                &code,
                &self.redirect,
                &self.verifier,
            )
            .await
            {
                Ok(t) => {
                    respond(
                        &mut sock,
                        "200 OK",
                        "Signed in",
                        "You can close this tab and go back to GD Sync.",
                    )
                    .await;
                    Ok(t)
                }
                Err(e) => {
                    respond(
                        &mut sock,
                        "500 Internal Server Error",
                        "Sign-in failed",
                        "Please go back to GD Sync and try again.",
                    )
                    .await;
                    Err(e)
                }
            };
        }
    }
}
