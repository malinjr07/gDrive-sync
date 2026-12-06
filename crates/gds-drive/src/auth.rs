//! Keeps the access token fresh and the refresh token stored.

use std::sync::{Arc, Mutex, RwLock};

use crate::client::TokenProvider;
use crate::oauth::{self, now_ms, ClientCreds, Endpoints, PendingLogin, Token};
use crate::token_store::TokenStore;
use crate::AuthError;

/// One signed-in Google account.
pub struct Auth {
    http: reqwest::Client,
    endpoints: Endpoints,
    creds: RwLock<ClientCreds>,
    store: Arc<dyn TokenStore>,
    cache: Mutex<Option<Token>>,
    refresh_lock: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for Auth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Auth")
            .field("signed_in", &self.signed_in())
            .finish_non_exhaustive()
    }
}

impl Auth {
    /// Uses Google's endpoints.
    #[must_use]
    pub fn new(creds: ClientCreds, store: Arc<dyn TokenStore>) -> Self {
        Self::with_endpoints(creds, store, Endpoints::google())
    }

    /// Uses custom endpoints (tests).
    #[must_use]
    pub fn with_endpoints(creds: ClientCreds, store: Arc<dyn TokenStore>, endpoints: Endpoints) -> Self {
        let cached = store.load().ok().flatten();
        let http = reqwest::Client::builder()
            .user_agent(concat!("gd-sync/", env!("CARGO_PKG_VERSION")))
            .build()
            .unwrap_or_default();
        Self {
            http,
            endpoints,
            creds: RwLock::new(creds),
            store,
            cache: Mutex::new(cached),
            refresh_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// Replaces the OAuth client credentials.
    pub fn set_creds(&self, c: ClientCreds) {
        if let Ok(mut g) = self.creds.write() {
            *g = c;
        }
    }

    fn creds(&self) -> ClientCreds {
        self.creds.read().map(|g| g.clone()).unwrap_or(ClientCreds {
            client_id: String::new(),
            client_secret: String::new(),
        })
    }

    fn cached(&self) -> Option<Token> {
        self.cache.lock().ok().and_then(|g| g.clone())
    }

    fn set_cache(&self, t: Option<Token>) {
        if let Ok(mut g) = self.cache.lock() {
            *g = t;
        }
    }

    /// Whether a refresh token is stored.
    #[must_use]
    pub fn signed_in(&self) -> bool {
        self.cached().is_some()
    }

    /// The account email, once known.
    #[must_use]
    pub fn email(&self) -> Option<String> {
        self.cached().and_then(|t| t.email)
    }

    /// Records the account email.
    pub fn set_email(&self, email: String) -> Result<(), AuthError> {
        let Some(mut t) = self.cached() else { return Ok(()) };
        t.email = Some(email);
        self.store.save(&t)?;
        self.set_cache(Some(t));
        Ok(())
    }

    /// Starts a browser sign-in.
    pub async fn begin_login(&self) -> Result<PendingLogin, AuthError> {
        let c = self.creds();
        if c.client_id.is_empty() {
            return Err(AuthError::Io("set the Google OAuth client ID first".into()));
        }
        oauth::start_login(self.http.clone(), self.endpoints.clone(), c).await
    }

    /// Stores a token from a finished sign-in.
    pub fn store_new_token(&self, t: Token) -> Result<(), AuthError> {
        self.store.save(&t)?;
        self.set_cache(Some(t));
        Ok(())
    }

    /// A valid access token, refreshing it when needed (AUTH-012).
    pub async fn access_token(&self) -> Result<String, AuthError> {
        if let Some(t) = self
            .cached()
            .filter(|t| t.expires_at_ms > now_ms() && !t.access_token.is_empty())
        {
            return Ok(t.access_token);
        }
        let _guard = self.refresh_lock.lock().await;
        let current = self.cached().ok_or(AuthError::NotSignedIn)?;
        if current.expires_at_ms > now_ms() && !current.access_token.is_empty() {
            return Ok(current.access_token); // refreshed while we waited
        }
        let mut fresh =
            oauth::refresh(&self.http, &self.endpoints, &self.creds(), &current.refresh_token).await?;
        fresh.email.clone_from(&current.email);
        self.store.save(&fresh)?;
        let at = fresh.access_token.clone();
        self.set_cache(Some(fresh));
        Ok(at)
    }

    /// Forces the next call to refresh.
    pub fn invalidate(&self) {
        if let Ok(mut g) = self.cache.lock() {
            if let Some(t) = g.as_mut() {
                t.expires_at_ms = 0;
            }
        }
    }

    /// Revokes the token at Google (best effort) and deletes it locally (AUTH-011).
    pub async fn logout(&self) -> Result<(), AuthError> {
        let t = self.cache.lock().ok().and_then(|mut g| g.take());
        if let Some(t) = t {
            let _ = oauth::revoke(&self.http, &self.endpoints, &t.refresh_token).await;
        }
        self.store.delete()
    }
}

impl TokenProvider for Auth {
    async fn token(&self) -> Result<String, AuthError> {
        self.access_token().await
    }
    fn invalidate(&self) {
        Auth::invalidate(self);
    }
}
