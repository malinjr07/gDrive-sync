//! App settings and folder pairs, with the validation rules the UI and the
//! IPC commands both rely on.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::exclude::ExcludeRule;
use crate::fsutil::write_private_atomic;
use crate::names::Os;

/// One Drive folder mirrored to one local folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairConfig {
    /// Random ID.
    pub id: String,
    /// The Google account this folder belongs to (an [`AccountConfig::id`]). Empty only
    /// in settings written by 0.2, until the upgrade assigns the first account.
    #[serde(default)]
    pub account_id: String,
    /// Drive folder ID.
    pub remote_id: String,
    /// Drive folder name (for display and recovery paths).
    pub remote_name: String,
    /// Owner, when the folder is shared with the user.
    #[serde(default)]
    pub remote_owner: Option<String>,
    /// Where the Drive folder sits, top first, e.g. `["My Drive", "Work", "Reels"]`.
    /// Refreshed when Drive changes, so a moved folder shows its new place.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_path: Vec<String>,
    /// Absolute local folder.
    pub local_path: PathBuf,
    /// Whether syncing is on.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Set when one side of the pair disappeared; syncing waits for the user (PAIR-009).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub missing: Option<Missing>,
    /// Things this folder pair leaves alone on both sides (sync exceptions, v0.4.0).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub excludes: Vec<ExcludeRule>,
}

/// Which side of a pair is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissingSide {
    /// The folder on this computer is not at its path (moved, renamed, deleted, disk unplugged).
    Local,
    /// The Drive folder was deleted, trashed, or is no longer shared with the user.
    Drive,
    /// The Drive folder is still there but the user lost edit access.
    DriveAccess,
}

/// A pair whose folder disappeared. The pair stays paused until the user locates
/// the folder or stops mirroring it, or the folder comes back by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing {
    /// Which side.
    pub side: MissingSide,
    /// When it was noticed (Unix ms).
    pub since_ms: i64,
    /// What to show the user.
    pub message: String,
}

fn yes() -> bool {
    true
}

/// Most Google accounts that can be added on one computer.
pub const MAX_ACCOUNTS: usize = 10;

/// One Google account added to this computer. The sign-in itself is not kept here;
/// it lives in the OS keychain (or a private file) under `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountConfig {
    /// Random ID made by GD Sync. Folder pairs and ownership jobs refer to it.
    pub id: String,
    /// Google's stable ID for the account (Drive's `permissionId`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub google_id: Option<String>,
    /// Email address, as last seen.
    #[serde(default)]
    pub email: String,
    /// Display name, as last seen.
    #[serde(default)]
    pub name: String,
    /// Set by Disconnect: the sign-in was removed, the folders stay listed and wait.
    #[serde(default)]
    pub disconnected: bool,
}

/// What Google says about an account that just signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountIdentity {
    /// Google's stable account ID, when Google gave one.
    pub google_id: Option<String>,
    /// Email address.
    pub email: String,
    /// Display name.
    pub name: String,
}

/// Everything the app stores in `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// OAuth client ID (the user's own Google Cloud desktop client).
    #[serde(default)]
    pub client_id: String,
    /// OAuth client secret (not truly secret for desktop clients, but never logged).
    #[serde(default)]
    pub client_secret: String,
    /// Random, stable per install.
    pub device_id: String,
    /// Shown to other devices and used in recovery folder names.
    pub device_name: String,
    /// Where overwritten or deleted versions are kept.
    pub recovery_path: PathBuf,
    /// Days to keep recovered files (0 = forever).
    pub retention_days: u32,
    /// Seconds between checks.
    pub interval_secs: u32,
    /// Google accounts added on this computer (at most [`MAX_ACCOUNTS`]).
    #[serde(default)]
    pub accounts: Vec<AccountConfig>,
    /// Folder pairs.
    #[serde(default)]
    pub pairs: Vec<PairConfig>,
    /// Transfers that may always run together, whatever their size.
    #[serde(default = "default_parallel_files")]
    pub parallel_files: u32,
    /// Megabytes that may be in flight when more transfers than `parallel_files` run.
    #[serde(default = "default_parallel_mb")]
    pub parallel_mb: u32,
    /// Ownership requests sent or accepted per batch (OWN-003).
    #[serde(default = "default_ownership_batch")]
    pub ownership_batch: u32,
    /// Minutes to wait between ownership batches.
    #[serde(default = "default_ownership_wait")]
    pub ownership_wait_min: u32,
    /// All syncing paused from the toolbar (UI-020).
    #[serde(default)]
    pub paused: bool,
}

fn default_ownership_batch() -> u32 {
    crate::ownership::MAX_BATCH
}

fn default_ownership_wait() -> u32 {
    10
}

/// Checks the ownership batch settings (OWN-003).
pub fn validate_ownership_batching(batch: u32, wait_min: u32) -> Result<(), ConfigError> {
    if !(1..=crate::ownership::MAX_BATCH).contains(&batch) {
        return Err(invalid("Ownership requests per batch must be 1 to 1000."));
    }
    if !(1..=1440).contains(&wait_min) {
        return Err(invalid("The wait between batches must be 1 to 1440 minutes."));
    }
    Ok(())
}

fn default_parallel_files() -> u32 {
    30
}

fn default_parallel_mb() -> u32 {
    100
}

/// Checks the parallel transfer settings (XFER-007).
pub fn validate_transfer_limits(files: u32, mb: u32) -> Result<(), ConfigError> {
    if !(1..=100).contains(&files) {
        return Err(invalid("Parallel files must be 1 to 100."));
    }
    if !(1..=4096).contains(&mb) {
        return Err(invalid("Parallel data must be 1 to 4096 MB."));
    }
    Ok(())
}

/// Configuration errors.
#[derive(Debug)]
pub enum ConfigError {
    /// File system error.
    Io(io::Error),
    /// `config.json` is damaged.
    Corrupt(String),
    /// A value breaks a rule; the message is shown to the user.
    Invalid(String),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "settings I/O error: {e}"),
            Self::Corrupt(m) => write!(f, "settings file is damaged: {m}"),
            Self::Invalid(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ConfigError {}

impl From<io::Error> for ConfigError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

fn invalid(m: impl Into<String>) -> ConfigError {
    ConfigError::Invalid(m.into())
}

/// `n` random bytes as lower-case hex (OS random generator).
#[must_use]
pub fn random_id(n: usize) -> String {
    let bytes: Vec<u8> = (0..n).map(|_| rand::random::<u8>()).collect();
    hex::encode(bytes)
}

impl Config {
    fn path(dir: &Path) -> PathBuf {
        dir.join("config.json")
    }

    /// Loads `config.json` from `dir`, creating defaults on first run.
    pub fn load_or_init(dir: &Path, host_name: &str) -> Result<Self, ConfigError> {
        crate::fsutil::create_private_dir(dir)?;
        match fs::read(Self::path(dir)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| ConfigError::Corrupt(e.to_string())),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let name = host_name.trim();
                let c = Self {
                    client_id: String::new(),
                    client_secret: String::new(),
                    device_id: random_id(8),
                    device_name: if name.is_empty() {
                        "device".into()
                    } else {
                        name.chars().take(60).collect()
                    },
                    recovery_path: dir.join("Recovery"),
                    retention_days: 30,
                    interval_secs: 30,
                    accounts: Vec::new(),
                    pairs: Vec::new(),
                    parallel_files: default_parallel_files(),
                    parallel_mb: default_parallel_mb(),
                    ownership_batch: default_ownership_batch(),
                    ownership_wait_min: default_ownership_wait(),
                    paused: false,
                };
                c.save(dir)?;
                Ok(c)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Saves `config.json` atomically.
    pub fn save(&self, dir: &Path) -> Result<(), ConfigError> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| ConfigError::Corrupt(e.to_string()))?;
        write_private_atomic(&Self::path(dir), &bytes)?;
        Ok(())
    }

    /// The account entry with this ID.
    #[must_use]
    pub fn account(&self, id: &str) -> Option<&AccountConfig> {
        self.accounts.iter().find(|a| a.id == id)
    }

    /// Finds an account that is already on this computer: Google's stable ID first,
    /// then the email address (ignoring case) (ACCT-003).
    #[must_use]
    pub fn find_account(&self, who: &AccountIdentity) -> Option<&AccountConfig> {
        if let Some(g) = who.google_id.as_deref().filter(|g| !g.is_empty()) {
            if let Some(a) = self.accounts.iter().find(|a| a.google_id.as_deref() == Some(g)) {
                return Some(a);
            }
        }
        let email = who.email.trim();
        if email.is_empty() {
            return None;
        }
        self.accounts
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(email))
    }

    /// Records a signed-in account: updates it when it is already here (so it never
    /// appears twice, and its folders carry on), otherwise adds it. Returns its ID.
    /// Saves nothing; the caller saves the config.
    pub fn upsert_account(&mut self, who: &AccountIdentity) -> Result<String, ConfigError> {
        // A placeholder (folders upgraded from a signed-out 0.2, email unknown) is
        // taken over by the first account that signs in.
        let found = self.find_account(who).map(|a| a.id.clone()).or_else(|| {
            let placeholders: Vec<&AccountConfig> = self
                .accounts
                .iter()
                .filter(|a| a.email.is_empty() && a.google_id.is_none() && a.disconnected)
                .collect();
            match placeholders.as_slice() {
                [only] if !who.email.is_empty() => Some(only.id.clone()),
                _ => None,
            }
        });
        if let Some(id) = found {
            if let Some(a) = self.accounts.iter_mut().find(|a| a.id == id) {
                if who.google_id.is_some() {
                    a.google_id.clone_from(&who.google_id);
                }
                a.email.clone_from(&who.email);
                a.name.clone_from(&who.name);
                a.disconnected = false;
            }
            return Ok(id);
        }
        if self.accounts.len() >= MAX_ACCOUNTS {
            return Err(invalid(format!(
                "At most {MAX_ACCOUNTS} Google accounts can be added on one computer. Remove an account you no longer use first (Disconnect it, then Remove)."
            )));
        }
        let id = random_id(6);
        self.accounts.push(AccountConfig {
            id: id.clone(),
            google_id: who.google_id.clone().filter(|g| !g.is_empty()),
            email: who.email.clone(),
            name: who.name.clone(),
            disconnected: false,
        });
        Ok(id)
    }

    /// Forgets an account that was disconnected and has no folders left.
    /// Saves nothing; the caller saves the config.
    pub fn remove_account(&mut self, id: &str) -> Result<(), ConfigError> {
        let a = self.account(id).ok_or_else(|| invalid("No such account."))?;
        if !a.disconnected {
            return Err(invalid("Disconnect the account first."));
        }
        if self.pairs.iter().any(|p| p.account_id == id) {
            return Err(invalid("Stop mirroring this account's folders first."));
        }
        self.accounts.retain(|a| a.id != id);
        Ok(())
    }

    /// Upgrade from 0.2: puts every folder pair that has no account on `account_id`.
    /// Returns how many pairs were assigned.
    pub fn assign_unowned_pairs(&mut self, account_id: &str) -> usize {
        let mut n = 0;
        for p in self.pairs.iter_mut().filter(|p| p.account_id.is_empty()) {
            p.account_id = account_id.to_string();
            n += 1;
        }
        n
    }

    /// Checks whether a new pair may be added (PAIR-001..005).
    pub fn check_new_pair(
        &self,
        data_dir: &Path,
        remote_id: &str,
        local: &Path,
        os: Os,
    ) -> Result<(), ConfigError> {
        self.check_pair(None, data_dir, remote_id, local, os)
    }

    /// Like [`Self::check_new_pair`], for moving pair `id` to a new local folder or
    /// Drive folder: the pair itself is not counted as an overlap (PAIR-010).
    pub fn check_pair(
        &self,
        except: Option<&str>,
        data_dir: &Path,
        remote_id: &str,
        local: &Path,
        os: Os,
    ) -> Result<(), ConfigError> {
        if !local.is_absolute() {
            return Err(invalid("Choose a full local folder path."));
        }
        if overlaps(local, &self.recovery_path, os) {
            return Err(invalid(
                "The local folder cannot be the recovery folder, or contain it, or sit inside it.",
            ));
        }
        if overlaps(local, data_dir, os) {
            return Err(invalid("Pick a folder outside the app's own data folder."));
        }
        for p in self.pairs.iter().filter(|p| Some(p.id.as_str()) != except) {
            if p.remote_id == remote_id {
                return Err(invalid("This Drive folder is already mirrored on this device."));
            }
            if overlaps(local, &p.local_path, os) {
                return Err(invalid(format!(
                    "This overlaps the folder already mirrored at {}.",
                    p.local_path.display()
                )));
            }
        }
        Ok(())
    }
}

/// Validates the settings form (SET-001, SET-002).
pub fn validate_settings(
    device_name: &str,
    recovery: &Path,
    retention_days: u32,
    interval_secs: u32,
) -> Result<(), ConfigError> {
    let n = device_name.trim().chars().count();
    if n == 0 || n > 60 {
        return Err(invalid("Device name must be 1 to 60 characters."));
    }
    if !recovery.is_absolute() {
        return Err(invalid("The recovery folder must be a full path."));
    }
    if retention_days > 3650 {
        return Err(invalid("Keep recovered files for 0 (forever) to 3650 days."));
    }
    if !(10..=3600).contains(&interval_secs) {
        return Err(invalid("The check interval must be 10 to 3600 seconds."));
    }
    Ok(())
}

fn normal_parts(p: &Path, os: Os) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |part: &str| match part {
        "" | "." => {}
        ".." => {
            out.pop();
        }
        other => out.push(if os.case_insensitive() {
            other.to_lowercase()
        } else {
            other.to_string()
        }),
    };
    if os == Os::Windows {
        // Split on both separators so Windows rules can be checked on any host.
        let s = p.to_string_lossy();
        for part in s.split(['\\', '/']) {
            push(part);
        }
    } else {
        for c in p.components() {
            match c {
                Component::RootDir => push("/"),
                other => push(&other.as_os_str().to_string_lossy()),
            }
        }
    }
    out
}

/// Whether `a` and `b` are the same folder or one contains the other.
#[must_use]
pub fn overlaps(a: &Path, b: &Path, os: Os) -> bool {
    let (pa, pb) = (normal_parts(a, os), normal_parts(b, os));
    let n = pa.len().min(pb.len());
    pa[..n] == pb[..n]
}

/// Whether `a` and `b` name the same folder (after resolving `.`/`..` and, on Windows, ignoring case).
#[must_use]
pub fn same_path(a: &Path, b: &Path, os: Os) -> bool {
    normal_parts(a, os) == normal_parts(b, os)
}
