//! Several Google accounts on one computer: telling a signed-in account from the
//! ones already here, the upgrade from 0.2's single sign-in, and profile pictures.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use gds_core::config::{AccountIdentity, Config};
use gds_core::ownership::JobFiles;

use crate::client::DriveUser;
use crate::token_store::TokenStore;

/// Largest profile picture that is accepted (ACCT-016).
pub const MAX_PHOTO_BYTES: usize = 1024 * 1024;

/// What Google told us about the account, as the config records it.
#[must_use]
pub fn identity_of(u: &DriveUser) -> AccountIdentity {
    AccountIdentity {
        google_id: u.permission_id.clone().filter(|g| !g.is_empty()),
        email: u.email_address.trim().to_string(),
        name: u.display_name.trim().to_string(),
    }
}

/// Upgrade from 0.2, which had one sign-in and no account list: moves that sign-in
/// to the first account and gives every existing folder and transfer to it. Works
/// offline: nothing is asked of Google. Returns the new account's ID, or `None`
/// when there was nothing to upgrade. The caller saves `cfg`.
///
/// `legacy` are the places the old sign-in may be; `target` makes the store for the
/// new account. The old sign-in is removed only after it was saved under the new ID.
pub fn migrate_from_v02(
    cfg: &mut Config,
    data_dir: &Path,
    legacy: &[Arc<dyn TokenStore>],
    target: &dyn Fn(&str) -> Arc<dyn TokenStore>,
) -> Result<Option<String>, String> {
    if !cfg.accounts.is_empty() {
        return Ok(None);
    }
    let jobs = JobFiles::new(data_dir);
    let has_unowned = cfg.pairs.iter().any(|p| p.account_id.is_empty())
        || jobs.load_all().iter().any(|j| j.account_id.is_empty());
    let old = legacy
        .iter()
        .find_map(|s| s.load().ok().flatten());
    if old.is_none() && !has_unowned {
        return Ok(None);
    }
    let email = old
        .as_ref()
        .and_then(|t| t.email.clone())
        .unwrap_or_default();
    let who = AccountIdentity {
        google_id: None,
        email,
        name: String::new(),
    };
    let id = cfg.upsert_account(&who).map_err(|e| e.to_string())?;
    match old {
        Some(token) => {
            target(&id).save(&token).map_err(|e| e.to_string())?;
            for s in legacy {
                let _ = s.delete();
            }
        }
        None => {
            // 0.2 was signed out: keep the folders on a placeholder account that the
            // next sign-in takes over.
            if let Some(a) = cfg.accounts.iter_mut().find(|a| a.id == id) {
                a.disconnected = true;
            }
        }
    }
    cfg.assign_unowned_pairs(&id);
    jobs.assign_unowned(&id);
    Ok(Some(id))
}

/// A picture host Google serves profile pictures from.
fn photo_host_ok(u: &url::Url) -> bool {
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.host_str().is_some_and(|h| {
            h == "googleusercontent.com" || h.ends_with(".googleusercontent.com")
        })
}

/// Whether `link` may be downloaded as a profile picture.
#[must_use]
pub fn photo_link_ok(link: &str) -> bool {
    url::Url::parse(link).is_ok_and(|u| photo_host_ok(&u))
}

/// Turns downloaded bytes into a `data:` URL, if they are a small PNG, JPEG, GIF or
/// WebP picture. The type is taken from the bytes, never from the server.
#[must_use]
pub fn photo_data_url(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() || bytes.len() > MAX_PHOTO_BYTES {
        return None;
    }
    let mime = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "image/png"
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF8") {
        "image/gif"
    } else if bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return None;
    };
    Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

/// Downloads a profile picture from Google's picture host, without any sign-in
/// token, and returns it as a `data:` URL. Anything else (another host, a redirect
/// elsewhere, a big or non-image answer) gives `None` (ACCT-016).
pub async fn fetch_photo(link: &str) -> Option<String> {
    let first = url::Url::parse(link).ok().filter(photo_host_ok)?;
    let client = reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("gd-sync/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::custom(|a| {
            if a.previous().len() < 3 && photo_host_ok(a.url()) {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .build()
        .ok()?;
    let resp = client.get(first).send().await.ok()?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n > MAX_PHOTO_BYTES as u64) {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    photo_data_url(&bytes)
}
