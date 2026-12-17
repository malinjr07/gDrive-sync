//! Validation and state changes behind the IPC commands, kept free of Tauri
//! types so they can be tested directly (PAIR-006/007, SEC-009/010).

use std::fs;
use std::path::{Path, PathBuf};

use gds_core::config::{overlaps, random_id, same_path, validate_settings, Config, PairConfig};
use gds_core::exclude::{add_rule, ExcludeKind, ExcludeRule};
use gds_core::names::Os;
use gds_core::remote::Remote;
use gds_core::state::PairState;
use serde::{Deserialize, Serialize};

/// The settings form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsInput {
    /// This device's name.
    pub device_name: String,
    /// Recovery folder.
    pub recovery_path: PathBuf,
    /// Days to keep recovered files (0 = forever).
    pub retention_days: u32,
    /// Seconds between checks.
    pub interval_secs: u32,
    /// Transfers that always run together (1–100).
    #[serde(default = "thirty")]
    pub parallel_files: u32,
    /// Megabytes in flight for extra small-file transfers (1–4096).
    #[serde(default = "hundred")]
    pub parallel_mb: u32,
    /// Ownership requests per batch (1–1000).
    #[serde(default = "thousand")]
    pub ownership_batch: u32,
    /// Minutes between ownership batches (1–1440).
    #[serde(default = "ten")]
    pub ownership_wait_min: u32,
}

fn thousand() -> u32 {
    1000
}

fn ten() -> u32 {
    10
}

fn thirty() -> u32 {
    30
}

fn hundred() -> u32 {
    100
}

/// Drive IDs are short and URL-safe; anything else is rejected before it reaches the API.
#[must_use]
pub fn valid_drive_id(id: &str) -> bool {
    (1..=200).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Adds a folder pair after checking edit access, paths and overlaps. Saves nothing;
/// the caller saves the config.
pub async fn add_pair<R: Remote>(
    remote: &R,
    cfg: &mut Config,
    data_dir: &Path,
    remote_id: &str,
    local: &Path,
    os: Os,
) -> Result<PairConfig, String> {
    if !valid_drive_id(remote_id) {
        return Err("That is not a valid Google Drive folder ID.".into());
    }
    if !local.is_absolute() {
        return Err("Choose a full local folder path.".into());
    }
    let f = remote
        .get_file(remote_id)
        .await
        .map_err(|e| format!("Could not open the Drive folder: {e}"))?;
    if !f.is_folder() || f.trashed {
        return Err("Pick a Google Drive folder, not a file.".into());
    }
    if !f.can_add_children {
        return Err("You only have view access to this folder. Two-way mirroring needs edit access.".into());
    }
    cfg.check_new_pair(data_dir, &f.id, local, os)
        .map_err(|e| e.to_string())?;
    fs::create_dir_all(local).map_err(|e| format!("Could not create {}: {e}", local.display()))?;
    let pair = PairConfig {
        id: random_id(6),
        account_id: String::new(),
        remote_id: f.id,
        remote_name: f.name,
        remote_owner: if f.owned_by_me { None } else { f.owner },
        remote_path: Vec::new(),
        local_path: local.to_path_buf(),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    };
    cfg.pairs.push(pair.clone());
    Ok(pair)
}

/// "Locate folder" for a pair whose local folder went missing: points it at `local`,
/// an existing folder, and clears the alert. The old sync state is dropped so the
/// first run merges both sides without deleting anything (PAIR-010).
pub fn relocate_local(
    cfg: &mut Config,
    data_dir: &Path,
    id: &str,
    local: &Path,
    os: Os,
) -> Result<(), String> {
    if !local.is_absolute() {
        return Err("Choose a full local folder path.".into());
    }
    if !local.is_dir() {
        return Err(format!("{} is not a folder on this computer.", local.display()));
    }
    let remote_id = cfg
        .pairs
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.remote_id.clone())
        .ok_or("No such folder pair.")?;
    cfg.check_pair(Some(id), data_dir, &remote_id, local, os)
        .map_err(|e| e.to_string())?;
    let p = cfg
        .pairs
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or("No such folder pair.")?;
    p.local_path = local.to_path_buf();
    p.missing = None;
    PairState::delete(data_dir, id).map_err(|e| e.to_string())?;
    Ok(())
}

/// "Locate folder" for a pair whose Drive folder went missing: points it at another
/// Drive folder the user can edit, and clears the alert. The old sync state is
/// dropped so the first run merges both sides without deleting anything (PAIR-011).
pub async fn relocate_drive<R: Remote>(
    remote: &R,
    cfg: &mut Config,
    data_dir: &Path,
    id: &str,
    remote_id: &str,
    os: Os,
) -> Result<(), String> {
    if !valid_drive_id(remote_id) {
        return Err("That is not a valid Google Drive folder ID.".into());
    }
    let local = cfg
        .pairs
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.local_path.clone())
        .ok_or("No such folder pair.")?;
    let f = remote
        .get_file(remote_id)
        .await
        .map_err(|e| format!("Could not open the Drive folder: {e}"))?;
    if !f.is_folder() || f.trashed {
        return Err("Pick a Google Drive folder, not a file.".into());
    }
    if !f.can_add_children {
        return Err("You only have view access to this folder. Two-way mirroring needs edit access.".into());
    }
    cfg.check_pair(Some(id), data_dir, &f.id, &local, os)
        .map_err(|e| e.to_string())?;
    let p = cfg
        .pairs
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or("No such folder pair.")?;
    p.remote_id = f.id;
    p.remote_name = f.name;
    p.remote_owner = if f.owned_by_me { None } else { f.owner };
    p.remote_path = Vec::new();
    p.missing = None;
    PairState::delete(data_dir, id).map_err(|e| e.to_string())?;
    Ok(())
}

/// Removes a pair and its sync state. Files stay where they are.
pub fn remove_pair(cfg: &mut Config, data_dir: &Path, id: &str) -> Result<(), String> {
    let i = cfg
        .pairs
        .iter()
        .position(|p| p.id == id)
        .ok_or("No such folder pair.")?;
    cfg.pairs.remove(i);
    PairState::delete(data_dir, id).map_err(|e| e.to_string())?;
    Ok(())
}

/// Pauses or resumes a pair.
pub fn toggle_pair(cfg: &mut Config, id: &str) -> Result<bool, String> {
    let p = cfg
        .pairs
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or("No such folder pair.")?;
    p.enabled = !p.enabled;
    Ok(p.enabled)
}

/// Turns a folder or file picked on this computer into the path an exception stores:
/// relative to the pair's local folder, with `/`. Anything outside that folder, or the
/// folder itself, is refused with a message for the user.
pub fn exclude_path_in_pair(local_root: &Path, picked: &Path) -> Result<String, String> {
    // Resolve links and `..` on both sides, so a link inside the folder cannot point out of it.
    let root = fs::canonicalize(local_root).unwrap_or_else(|_| local_root.to_path_buf());
    let picked = fs::canonicalize(picked).map_err(|_| "That item could not be found.".to_string())?;
    let rel = picked.strip_prefix(&root).map_err(|_| {
        format!(
            "That is outside the mirrored folder. Pick something inside {}.",
            local_root.display()
        )
    })?;
    if rel.as_os_str().is_empty() {
        return Err("That is the mirrored folder itself. Pick something inside it.".into());
    }
    let mut parts = Vec::new();
    for c in rel.components() {
        let s = c.as_os_str().to_str().ok_or("That name has characters that cannot be used.")?;
        parts.push(s.to_string());
    }
    Ok(parts.join("/"))
}

/// Adds a sync exception to a pair. Returns whether the list changed (a repeat is not an error).
pub fn add_exclude(cfg: &mut Config, id: &str, kind: ExcludeKind, value: &str, os: Os) -> Result<bool, String> {
    let p = cfg
        .pairs
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or("No such folder pair.")?;
    let rule = ExcludeRule::parse(kind, value, p.local_path.to_str())?;
    add_rule(&mut p.excludes, rule, os)
}

/// A folder's `.gdsignore`, for the exceptions dialog (IGN-006).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct IgnoreFileView {
    /// Where the file is (or would be) on this computer.
    pub path: String,
    /// Whether the folder has one.
    pub exists: bool,
    /// Its text (empty when there is none).
    pub text: String,
    /// How many patterns are in use.
    pub patterns: usize,
    /// A starting point offered when there is none.
    pub template: String,
}

fn pair_root(cfg: &Config, id: &str) -> Result<PathBuf, String> {
    cfg.pairs
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.local_path.clone())
        .ok_or_else(|| "No such folder pair.".to_string())
}

/// Reads a folder pair's `.gdsignore` (IGN-006).
///
/// # Errors
/// When there is no such pair, or the file exists but cannot be read as text.
pub fn read_ignore_file(cfg: &Config, id: &str, os: Os) -> Result<IgnoreFileView, String> {
    use gds_core::ignore_file::{IgnorePatterns, IGNORE_FILE, MAX_IGNORE_BYTES, TEMPLATE};
    let path = pair_root(cfg, id)?.join(IGNORE_FILE);
    let (exists, text) = match fs::read(&path) {
        Ok(b) if b.len() > MAX_IGNORE_BYTES => {
            return Err(format!(
                "{IGNORE_FILE} is larger than {} KB.",
                MAX_IGNORE_BYTES / 1024
            ))
        }
        Ok(b) => (
            true,
            String::from_utf8(b).map_err(|_| format!("{IGNORE_FILE} is not a text file."))?,
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (false, String::new()),
        Err(e) => return Err(format!("Could not read {IGNORE_FILE}: {e}")),
    };
    Ok(IgnoreFileView {
        path: path.to_string_lossy().into_owned(),
        exists,
        patterns: IgnorePatterns::parse(&text, os).len(),
        text,
        template: TEMPLATE.to_string(),
    })
}

/// Saves a folder pair's `.gdsignore`; empty text removes the file (IGN-006).
/// Returns the file as it is now.
///
/// # Errors
/// When there is no such pair, the mirrored folder is missing, or the text is too
/// large or not plain text.
pub fn write_ignore_file(cfg: &Config, id: &str, text: &str, os: Os) -> Result<IgnoreFileView, String> {
    use gds_core::ignore_file::{IGNORE_FILE, MAX_IGNORE_BYTES};
    let root = pair_root(cfg, id)?;
    if !root.is_dir() {
        return Err("The mirrored folder is not on this computer. Locate it first.".into());
    }
    if text.len() > MAX_IGNORE_BYTES {
        return Err(format!(
            "Keep {IGNORE_FILE} under {} KB.",
            MAX_IGNORE_BYTES / 1024
        ));
    }
    if text.contains('\0') {
        return Err("That text contains characters that cannot be saved.".into());
    }
    let path = root.join(IGNORE_FILE);
    if text.trim().is_empty() {
        match fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("Could not remove {IGNORE_FILE}: {e}")),
        }
    } else {
        let mut body = text.replace("\r\n", "\n");
        if !body.ends_with('\n') {
            body.push('\n');
        }
        // Written beside it under a name syncing always skips, then moved into
        // place, so a sync never reads half a file.
        let tmp = root.join(format!("{IGNORE_FILE}{}", gds_core::names::PART_SUFFIX));
        fs::write(&tmp, body).map_err(|e| format!("Could not save {IGNORE_FILE}: {e}"))?;
        fs::rename(&tmp, &path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Could not save {IGNORE_FILE}: {e}")
        })?;
    }
    read_ignore_file(cfg, id, os)
}

/// Removes a sync exception from a pair. Returns whether it was there.
pub fn remove_exclude(cfg: &mut Config, id: &str, kind: ExcludeKind, value: &str, os: Os) -> Result<bool, String> {
    let p = cfg
        .pairs
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or("No such folder pair.")?;
    // Compared the way matching compares, so the list the UI shows always works.
    let want = ExcludeRule::parse(kind, value, p.local_path.to_str())?;
    let before = p.excludes.len();
    let fold = |r: &ExcludeRule| match r.kind {
        ExcludeKind::Folder | ExcludeKind::File => gds_core::names::key_of(&r.value, os),
        ExcludeKind::Extension | ExcludeKind::Name => r.value.to_lowercase(),
    };
    p.excludes.retain(|r| !(r.kind == want.kind && fold(r) == fold(&want)));
    Ok(p.excludes.len() != before)
}

/// Validates and applies the settings form. On error nothing changes.
pub fn apply_settings(cfg: &mut Config, input: SettingsInput, os: Os) -> Result<(), String> {
    validate_settings(
        &input.device_name,
        &input.recovery_path,
        input.retention_days,
        input.interval_secs,
    )
    .map_err(|e| e.to_string())?;
    gds_core::config::validate_transfer_limits(input.parallel_files, input.parallel_mb)
        .map_err(|e| e.to_string())?;
    gds_core::config::validate_ownership_batching(input.ownership_batch, input.ownership_wait_min)
        .map_err(|e| e.to_string())?;
    for p in &cfg.pairs {
        if overlaps(&input.recovery_path, &p.local_path, os) {
            return Err(format!(
                "The recovery folder cannot overlap the mirrored folder {}.",
                p.local_path.display()
            ));
        }
    }
    cfg.device_name = input.device_name.trim().to_string();
    cfg.recovery_path = input.recovery_path;
    cfg.retention_days = input.retention_days;
    cfg.interval_secs = input.interval_secs;
    cfg.parallel_files = input.parallel_files;
    cfg.parallel_mb = input.parallel_mb;
    cfg.ownership_batch = input.ownership_batch;
    cfg.ownership_wait_min = input.ownership_wait_min;
    Ok(())
}

/// Only mirrored folders and the recovery folder may be opened from the UI (SEC-009).
pub fn check_open_path(cfg: &Config, path: &Path) -> Result<(), String> {
    let os = Os::current();
    let allowed = same_path(path, &cfg.recovery_path, os)
        || cfg.pairs.iter().any(|p| same_path(path, &p.local_path, os));
    if allowed {
        Ok(())
    } else {
        Err("Only mirrored folders and the recovery folder can be opened.".into())
    }
}

/// Checks a pasted OAuth client ID and secret.
pub fn check_client(client_id: &str, client_secret: &str) -> Result<(), String> {
    let id = client_id.trim();
    if !id.ends_with(".apps.googleusercontent.com") || id.len() > 256 || id.contains(char::is_whitespace) {
        return Err("The client ID should end with .apps.googleusercontent.com".into());
    }
    if client_secret.trim().is_empty() || client_secret.len() > 256 {
        return Err("Paste the client secret from the same OAuth client.".into());
    }
    Ok(())
}

/// Reads `KEY=value` pairs from a `.env` file (comments and blank lines skipped,
/// surrounding quotes removed). A missing file gives an empty list.
#[must_use]
pub fn parse_dotenv(raw: &str) -> Vec<(String, String)> {
    raw.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.strip_prefix("export ").unwrap_or(l).split_once('='))
        .map(|(k, v)| {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|x| x.strip_suffix('"'))
                .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
                .unwrap_or(v);
            (k.trim().to_string(), v.trim().to_string())
        })
        .collect()
}

/// Finds the Google OAuth client the app signs in with, so users never type it.
///
/// Order (first valid pair wins):
/// 1. `GOOGLE_CLIENT_ID` / `GOOGLE_CLIENT_SECRET` in the process environment;
/// 2. the same keys in the first `.env` file found in `dotenv_files`;
/// 3. the values embedded at build time from the repository's `.env` (see `build.rs`);
/// 4. a client saved in the app's settings by an older version.
///
/// Invalid values (wrong shape, empty) are skipped (CRED-001..004).
pub fn resolve_creds(
    env: impl Fn(&str) -> Option<String>,
    dotenv_files: &[PathBuf],
    embedded: (Option<&str>, Option<&str>),
    saved: (&str, &str),
) -> Option<(String, String)> {
    let valid = |id: &str, secret: &str| {
        check_client(id, secret)
            .ok()
            .map(|()| (id.trim().to_string(), secret.trim().to_string()))
    };
    if let (Some(id), Some(secret)) = (env("GOOGLE_CLIENT_ID"), env("GOOGLE_CLIENT_SECRET")) {
        if let Some(c) = valid(&id, &secret) {
            return Some(c);
        }
    }
    for f in dotenv_files {
        let Ok(raw) = fs::read_to_string(f) else { continue };
        let pairs = parse_dotenv(&raw);
        let get = |k: &str| pairs.iter().rev().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let (Some(id), Some(secret)) = (get("GOOGLE_CLIENT_ID"), get("GOOGLE_CLIENT_SECRET")) {
            if let Some(c) = valid(&id, &secret) {
                return Some(c);
            }
        }
    }
    if let (Some(id), Some(secret)) = embedded {
        if let Some(c) = valid(id, secret) {
            return Some(c);
        }
    }
    valid(saved.0, saved.1)
}

/// `.env` locations checked at run time: the working folder and its two parents
/// (covers `npm run tauri dev`, which runs from `src-tauri`), and the executable's folder.
#[must_use]
pub fn dotenv_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        out.extend(cwd.ancestors().take(3).map(|d| d.join(".env")));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        out.push(dir.join(".env"));
    }
    out
}

/// The two legal pages the account menu links to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Legal {
    /// The privacy policy.
    Privacy,
    /// The terms of service.
    Terms,
}

impl Legal {
    fn env_key(self) -> &'static str {
        match self {
            Self::Privacy => "GDS_PRIVACY_URL",
            Self::Terms => "GDS_TERMS_URL",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::Privacy => "PRIVACY.md",
            Self::Terms => "TERMS.md",
        }
    }
}

/// `s` as a normalised `https` address without a user name or password, or `None`.
/// Only such addresses are ever opened from the app (ACCT-017).
#[must_use]
pub fn https_url(s: &str) -> Option<String> {
    let u = url::Url::parse(s.trim()).ok()?;
    (u.scheme() == "https" && u.host_str().is_some() && u.username().is_empty() && u.password().is_none())
        .then(|| u.to_string())
}

/// Where a legal page lives: `GDS_PRIVACY_URL` / `GDS_TERMS_URL` from the
/// environment or a `.env` file when they are valid `https` addresses, otherwise
/// the page in the repository (`<repository>/blob/main/PRIVACY.md`).
#[must_use]
pub fn legal_url(
    kind: Legal,
    env: impl Fn(&str) -> Option<String>,
    dotenv_files: &[PathBuf],
    repository: &str,
) -> Option<String> {
    let key = kind.env_key();
    if let Some(u) = env(key).as_deref().and_then(https_url) {
        return Some(u);
    }
    for f in dotenv_files {
        let Ok(raw) = fs::read_to_string(f) else { continue };
        let pairs = parse_dotenv(&raw);
        if let Some(u) = pairs
            .iter()
            .rev()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| https_url(v))
        {
            return Some(u);
        }
    }
    let repo = repository.trim().trim_end_matches('/');
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    https_url(&format!("{repo}/blob/main/{}", kind.file()))
}

/// Drive's own address for opening a folder, home page or storage page as one of
/// several signed-in Google accounts (`authuser` picks the account).
#[must_use]
pub fn drive_web_url(base: &str, email: Option<&str>) -> String {
    match email.filter(|e| !e.is_empty()) {
        Some(e) => match url::Url::parse_with_params(base, [("authuser", e)]) {
            Ok(u) => u.to_string(),
            Err(_) => base.to_string(),
        },
        None => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_checks() {
        assert!(check_client("1-a.apps.googleusercontent.com", "s").is_ok());
        assert!(check_client("evil.com", "s").is_err());
        assert!(check_client("1-a.apps.googleusercontent.com", " ").is_err());
    }

    #[test]
    fn drive_ids() {
        assert!(valid_drive_id("1AbC_-x"));
        assert!(!valid_drive_id(""));
        assert!(!valid_drive_id("a/b"));
        assert!(!valid_drive_id("' or 1=1"));
    }
}
