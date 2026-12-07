//! Validation and state changes behind the IPC commands, kept free of Tauri
//! types so they can be tested directly (PAIR-006/007, SEC-009/010).

use std::fs;
use std::path::{Path, PathBuf};

use gds_core::config::{overlaps, random_id, same_path, validate_settings, Config, PairConfig};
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
        remote_id: f.id,
        remote_name: f.name,
        remote_owner: if f.owned_by_me { None } else { f.owner },
        local_path: local.to_path_buf(),
        enabled: true,
    };
    cfg.pairs.push(pair.clone());
    Ok(pair)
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

/// Validates and applies the settings form. On error nothing changes.
pub fn apply_settings(cfg: &mut Config, input: SettingsInput, os: Os) -> Result<(), String> {
    validate_settings(
        &input.device_name,
        &input.recovery_path,
        input.retention_days,
        input.interval_secs,
    )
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

/// Reads `GOOGLE_CLIENT_ID` and `GOOGLE_CLIENT_SECRET` from process env or a `.env` file.
pub fn load_env_creds(env_path: &Path) -> Option<(String, String)> {
    let from_dotenv = std::fs::read_to_string(env_path).ok().map(|raw| {
        let mut id = None;
        let mut secret = None;
        for line in raw.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let val = v.trim().trim_matches('"').trim_matches('\'').trim();
                match k.trim() {
                    "GOOGLE_CLIENT_ID" => id = Some(val.to_string()),
                    "GOOGLE_CLIENT_SECRET" => secret = Some(val.to_string()),
                    _ => {}
                }
            }
        }
        (id, secret)
    });
    let id = std::env::var("GOOGLE_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| from_dotenv.as_ref().and_then(|(i, _)| i.clone()))?;
    let secret = std::env::var("GOOGLE_CLIENT_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| from_dotenv.and_then(|(_, s)| s))?;
    check_client(&id, &secret).ok()?;
    Some((id.trim().to_string(), secret.trim().to_string()))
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
