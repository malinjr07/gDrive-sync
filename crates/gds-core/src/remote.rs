//! The interface between the sync engine and a Drive-like remote store.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Counts the bytes one transfer has moved so far, for per-file progress (UI-018).
/// Cheap to clone; all clones share one counter.
#[derive(Debug, Clone, Default)]
pub struct Meter(Arc<AtomicU64>);

impl Meter {
    /// A new meter at zero.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
    /// Sets the byte count (e.g. after resuming at an offset).
    pub fn set(&self, n: u64) {
        self.0.store(n, Ordering::Relaxed);
    }
    /// Adds `n` bytes.
    pub fn add(&self, n: u64) {
        self.0.fetch_add(n, Ordering::Relaxed);
    }
    /// Bytes moved so far.
    #[must_use]
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
}

/// MIME type of Drive folders.
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
/// MIME type of Drive shortcuts.
pub const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";
/// Prefix of Google-native types (Docs, Sheets, ...), which have no file content.
pub const GOOGLE_APPS_PREFIX: &str = "application/vnd.google-apps.";

/// File property: ID of the device that synced this version.
pub const PROP_DEVICE_ID: &str = "gds_dev";
/// File property: name of the device that synced this version.
pub const PROP_DEVICE_NAME: &str = "gds_dn";
/// File property: when this version was synced (RFC 3339, UTC).
pub const PROP_SYNCED_AT: &str = "gds_at";
/// Drive's limit on key + value length of one custom property, in bytes.
pub const MAX_PROPERTY_BYTES: usize = 124;

/// Custom file properties.
pub type Props = BTreeMap<String, String>;

/// Metadata of one Drive item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteFile {
    /// Drive file ID.
    pub id: String,
    /// Name (Drive allows any characters, including `/`).
    pub name: String,
    /// MIME type.
    pub mime_type: String,
    /// MD5 of the content (absent for folders and Google-native files).
    pub md5: Option<String>,
    /// Size in bytes.
    pub size: u64,
    /// Last modification time, Unix milliseconds.
    pub modified_ms: i64,
    /// Parent folder IDs.
    pub parents: Vec<String>,
    /// Whether the item is in the trash.
    pub trashed: bool,
    /// Custom properties (device tracking).
    pub properties: Props,
    /// Whether the signed-in user owns it.
    pub owned_by_me: bool,
    /// Owner's email or name, if known.
    pub owner: Option<String>,
    /// Display name of whoever last modified it.
    pub last_modifying_user: Option<String>,
    /// Whether the user may add items inside (edit access to a folder).
    pub can_add_children: bool,
    /// Link to open it in a browser.
    pub web_view_link: Option<String>,
}

impl RemoteFile {
    /// Whether this is a folder.
    #[must_use]
    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER_MIME
    }

    /// Whether this is a Drive shortcut.
    #[must_use]
    pub fn is_shortcut(&self) -> bool {
        self.mime_type == SHORTCUT_MIME
    }

    /// Whether this is a Google Doc, Sheet, Slide or other content-less item.
    #[must_use]
    pub fn is_google_native(&self) -> bool {
        self.mime_type.starts_with(GOOGLE_APPS_PREFIX) && !self.is_folder()
    }
}

/// One entry of Drive's change log (`changes.list`), oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The item that changed.
    pub file_id: String,
    /// Deleted for good, or the user lost access to it.
    pub removed: bool,
    /// Its state now, when it was not removed (a trashed item has `trashed` set).
    pub file: Option<RemoteFile>,
}

/// Errors from the remote store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteError {
    /// The item does not exist.
    NotFound(String),
    /// The user may not do this.
    Forbidden(String),
    /// Too many requests, even after retries.
    RateLimited(String),
    /// Sign-in problem.
    Auth(String),
    /// Network or server trouble.
    Network(String),
    /// Anything else.
    Other(String),
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(m) => write!(f, "not found: {m}"),
            Self::Forbidden(m) => write!(f, "permission denied: {m}"),
            Self::RateLimited(m) => write!(f, "Google Drive rate limit: {m}"),
            Self::Auth(m) => write!(f, "sign-in problem: {m}"),
            Self::Network(m) => write!(f, "network error: {m}"),
            Self::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for RemoteError {}

/// What the engine needs from Drive. Implemented by the real client and by the test fake.
pub trait Remote: Send + Sync {
    /// Metadata of one item.
    fn get_file(&self, id: &str) -> impl Future<Output = Result<RemoteFile, RemoteError>> + Send;
    /// Non-trashed items directly inside a folder (all pages).
    fn list_children(
        &self,
        folder_id: &str,
    ) -> impl Future<Output = Result<Vec<RemoteFile>, RemoteError>> + Send;
    /// Writes a file's content to `dest` (which must not be read until this returns).
    fn download_to(&self, id: &str, dest: &Path) -> impl Future<Output = Result<(), RemoteError>> + Send;
    /// Creates a folder.
    fn create_folder(
        &self,
        parent: &str,
        name: &str,
        props: &Props,
    ) -> impl Future<Output = Result<RemoteFile, RemoteError>> + Send;
    /// Uploads a new file.
    fn upload(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> impl Future<Output = Result<RemoteFile, RemoteError>> + Send;
    /// Replaces an existing file's content.
    fn update(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
    ) -> impl Future<Output = Result<RemoteFile, RemoteError>> + Send;
    /// [`Self::download_to`], reporting bytes written to `meter` as they arrive.
    /// The default reports nothing until the end.
    fn download_metered(
        &self,
        id: &str,
        dest: &Path,
        meter: &Meter,
    ) -> impl Future<Output = Result<(), RemoteError>> + Send {
        let _ = meter;
        self.download_to(id, dest)
    }
    /// [`Self::upload`], reporting bytes sent to `meter`.
    fn upload_metered(
        &self,
        parent: &str,
        name: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
        meter: &Meter,
    ) -> impl Future<Output = Result<RemoteFile, RemoteError>> + Send {
        let _ = meter;
        self.upload(parent, name, local, modified_ms, props)
    }
    /// [`Self::update`], reporting bytes sent to `meter`.
    fn update_metered(
        &self,
        id: &str,
        local: &Path,
        modified_ms: i64,
        props: &Props,
        meter: &Meter,
    ) -> impl Future<Output = Result<RemoteFile, RemoteError>> + Send {
        let _ = meter;
        self.update(id, local, modified_ms, props)
    }
    /// Moves an item to the trash (or removes it from `parent` if trashing is not allowed).
    fn trash(&self, id: &str, parent: Option<&str>) -> impl Future<Output = Result<(), RemoteError>> + Send;
}
