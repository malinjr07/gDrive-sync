//! Where the Google refresh token is kept: the OS keychain (Windows Credential
//! Manager, Linux Secret Service, macOS Keychain), with a private file as a
//! fallback when no keychain is available (SEC-001, SEC-020).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use gds_core::fsutil::write_private_atomic;

use crate::oauth::Token;
use crate::AuthError;

/// Stores one token.
pub trait TokenStore: Send + Sync {
    /// The stored token, if any.
    fn load(&self) -> Result<Option<Token>, AuthError>;
    /// Replaces the stored token.
    fn save(&self, t: &Token) -> Result<(), AuthError>;
    /// Removes the stored token (missing is fine).
    fn delete(&self) -> Result<(), AuthError>;
}

fn store_err(e: impl std::fmt::Display) -> AuthError {
    AuthError::Store(e.to_string())
}

/// In-memory store (tests).
#[derive(Debug, Default)]
pub struct MemoryStore(Mutex<Option<Token>>);

impl TokenStore for MemoryStore {
    fn load(&self) -> Result<Option<Token>, AuthError> {
        Ok(self.0.lock().map_err(store_err)?.clone())
    }
    fn save(&self, t: &Token) -> Result<(), AuthError> {
        *self.0.lock().map_err(store_err)? = Some(t.clone());
        Ok(())
    }
    fn delete(&self) -> Result<(), AuthError> {
        *self.0.lock().map_err(store_err)? = None;
        Ok(())
    }
}

/// A JSON file readable only by the current user.
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    /// Uses `path` for the token file.
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }
}

impl TokenStore for FileStore {
    fn load(&self) -> Result<Option<Token>, AuthError> {
        match fs::read(&self.path) {
            Ok(b) => serde_json::from_slice(&b).map(Some).map_err(store_err),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(store_err(e)),
        }
    }
    fn save(&self, t: &Token) -> Result<(), AuthError> {
        let b = serde_json::to_vec(t).map_err(store_err)?;
        write_private_atomic(&self.path, &b).map_err(store_err)
    }
    fn delete(&self) -> Result<(), AuthError> {
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(store_err(e)),
            _ => Ok(()),
        }
    }
}

/// The operating system's credential store.
#[derive(Debug, Clone)]
pub struct KeyringStore {
    service: String,
    user: String,
}

impl KeyringStore {
    /// One keychain entry identified by service and user.
    #[must_use]
    pub fn new(service: &str, user: &str) -> Self {
        Self {
            service: service.into(),
            user: user.into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry, AuthError> {
        keyring::Entry::new(&self.service, &self.user).map_err(store_err)
    }
}

impl TokenStore for KeyringStore {
    fn load(&self) -> Result<Option<Token>, AuthError> {
        match self.entry()?.get_password() {
            Ok(s) => serde_json::from_str(&s).map(Some).map_err(store_err),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(store_err(e)),
        }
    }
    fn save(&self, t: &Token) -> Result<(), AuthError> {
        let s = serde_json::to_string(t).map_err(store_err)?;
        self.entry()?.set_password(&s).map_err(store_err)
    }
    fn delete(&self) -> Result<(), AuthError> {
        match self.entry()?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(store_err(e)),
        }
    }
}

/// Keychain service name.
const SERVICE: &str = "gd-sync";
/// Keychain user name of the single sign-in kept by 0.2.
const LEGACY_USER: &str = "google-account";

/// Keeps only letters and digits, so an account ID can never reach outside its
/// own keychain entry or token file.
fn safe_id(id: &str) -> String {
    id.chars().filter(char::is_ascii_alphanumeric).collect()
}

/// The keychain entry of one account: `google-account:<id>` (ACCT-004).
#[must_use]
pub fn account_key(id: &str) -> String {
    format!("{LEGACY_USER}:{}", safe_id(id))
}

/// The private file of one account when there is no keychain: `<data_dir>/tokens/<id>.json`.
#[must_use]
pub fn account_token_path(data_dir: &Path, id: &str) -> PathBuf {
    data_dir.join("tokens").join(format!("{}.json", safe_id(id)))
}

/// Where one account's sign-in is kept: the OS keychain when it works on this
/// system, otherwise a private file under `<data_dir>/tokens/`.
#[must_use]
pub fn account_store(data_dir: &Path, id: &str) -> Arc<dyn TokenStore> {
    let k = KeyringStore::new(SERVICE, &account_key(id));
    match k.load() {
        Ok(_) => Arc::new(k),
        Err(e) => {
            tracing::warn!("OS keychain unavailable ({e}); storing the sign-in in a private file instead");
            Arc::new(FileStore::new(account_token_path(data_dir, id)))
        }
    }
}

/// The places 0.2 kept its single sign-in: the keychain entry, then `<data_dir>/token.json`.
#[must_use]
pub fn legacy_stores(data_dir: &Path) -> Vec<Arc<dyn TokenStore>> {
    vec![
        Arc::new(KeyringStore::new(SERVICE, LEGACY_USER)),
        Arc::new(FileStore::new(data_dir.join("token.json"))),
    ]
}
