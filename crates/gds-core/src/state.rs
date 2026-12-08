//! Saved sync state: what each item looked like the last time both sides agreed.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil::write_private_atomic;

/// The in-sync snapshot of one file or folder.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StateEntry {
    /// Relative path with `/` separators, in its real letter case.
    pub rel: String,
    /// Drive ID.
    pub id: String,
    /// Whether it is a folder.
    #[serde(default)]
    pub is_dir: bool,
    /// Drive MD5 at the time of sync.
    #[serde(default)]
    pub md5: Option<String>,
    /// Drive size at the time of sync.
    #[serde(default)]
    pub size: u64,
    /// Drive modification time at the time of sync (Unix ms).
    #[serde(default)]
    pub remote_mod_ms: i64,
    /// Local modification time at the time of sync (Unix ns).
    #[serde(default)]
    pub local_mod_ns: i64,
    /// Local size at the time of sync.
    #[serde(default)]
    pub local_size: u64,
}

/// Saved state of one folder pair, keyed by the match key of each relative path.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairState {
    /// Drive folder ID this state belongs to.
    #[serde(default)]
    pub root_id: String,
    /// Local folder this state belongs to. Older state files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_root: Option<String>,
    /// Entries by match key.
    #[serde(default)]
    pub entries: BTreeMap<String, StateEntry>,
    /// When the last successful sync finished (Unix ms).
    #[serde(default)]
    pub last_sync_ms: Option<i64>,
}

/// Errors reading or writing state.
#[derive(Debug)]
pub enum StateError {
    /// File system error.
    Io(io::Error),
    /// The file is not valid state JSON.
    Corrupt(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "sync state I/O error: {e}"),
            Self::Corrupt(m) => write!(f, "sync state file is damaged: {m}"),
        }
    }
}

impl std::error::Error for StateError {}

impl From<io::Error> for StateError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl PairState {
    /// Where a pair's state is stored inside the app data folder.
    #[must_use]
    pub fn path_for(data_dir: &Path, pair_id: &str) -> PathBuf {
        data_dir.join("state").join(format!("{pair_id}.json"))
    }

    /// Loads state; a missing file means "never synced".
    pub fn load(path: &Path) -> Result<Self, StateError> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| StateError::Corrupt(e.to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(StateError::Io(e)),
        }
    }

    /// Saves state atomically.
    pub fn save(&self, path: &Path) -> Result<(), StateError> {
        let bytes = serde_json::to_vec(self).map_err(|e| StateError::Corrupt(e.to_string()))?;
        write_private_atomic(path, &bytes)?;
        Ok(())
    }

    /// Deletes a pair's saved state (missing is fine).
    pub fn delete(data_dir: &Path, pair_id: &str) -> io::Result<()> {
        match fs::remove_file(Self::path_for(data_dir, pair_id)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Number of files (not folders) in the state.
    #[must_use]
    pub fn file_count(&self) -> usize {
        self.entries.values().filter(|e| !e.is_dir).count()
    }
}
