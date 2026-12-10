//! ACCT-004, ACCT-012..016, ACCT-020 (docs/test-catalogue.md): several Google accounts.
#![allow(missing_docs, clippy::unwrap_used)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use gds_core::config::{AccountIdentity, Config, PairConfig};
use gds_drive::accounts::{identity_of, migrate_from_v02, photo_data_url, photo_link_ok, MAX_PHOTO_BYTES};
use gds_drive::client::DriveUser;
use gds_drive::oauth::Token;
use gds_drive::quota::{QuotaGate, ALL_ACCOUNTS_UNITS_PER_MIN, DEFAULT_UNITS_PER_MIN, PROJECT_UNITS_PER_MIN};
use gds_drive::token_store::{account_key, account_token_path, FileStore, MemoryStore, TokenStore};

fn tok(email: Option<&str>) -> Token {
    Token {
        access_token: "a".into(),
        refresh_token: "r".into(),
        expires_at_ms: 5,
        email: email.map(Into::into),
    }
}

fn old_pair(local: &std::path::Path) -> PairConfig {
    PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: "r1".into(),
        remote_name: "Work".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: local.to_path_buf(),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    }
}

fn file_targets(dir: &std::path::Path) -> impl Fn(&str) -> Arc<dyn TokenStore> + '_ {
    move |id: &str| Arc::new(FileStore::new(account_token_path(dir, id))) as Arc<dyn TokenStore>
}

#[test]
fn acct_004_each_account_has_its_own_keychain_entry_and_file() {
    assert_eq!(account_key("ab12"), "google-account:ab12");
    assert_ne!(account_key("a"), account_key("b"));
    let dir = std::path::Path::new("/data");
    let p = account_token_path(dir, "ab12");
    assert!(p.ends_with("tokens/ab12.json"), "{p:?}");
    // An odd ID can never leave the tokens folder or reach another account's entry.
    let evil = account_token_path(dir, "../../etc/passwd");
    assert!(evil.starts_with("/data/tokens"), "{evil:?}");
    assert_eq!(account_key("a/../b"), "google-account:ab");
}

#[test]
fn acct_012_upgrade_moves_the_single_sign_in_to_the_first_account() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::load_or_init(dir.path(), "pc").unwrap();
    cfg.pairs.push(old_pair(&dir.path().join("m")));
    let legacy: Arc<dyn TokenStore> = Arc::new(MemoryStore::default());
    legacy.save(&tok(Some("me@gmail.com"))).unwrap();
    let make = file_targets(dir.path());

    let id = migrate_from_v02(&mut cfg, dir.path(), &[Arc::clone(&legacy)], &make)
        .unwrap()
        .expect("upgraded");

    assert_eq!(cfg.accounts.len(), 1);
    assert_eq!(cfg.accounts[0].id, id);
    assert_eq!(cfg.accounts[0].email, "me@gmail.com");
    assert!(!cfg.accounts[0].disconnected);
    assert_eq!(cfg.pairs[0].account_id, id, "existing folders go to the first account");
    assert_eq!(make(&id).load().unwrap().unwrap(), tok(Some("me@gmail.com")));
    assert!(legacy.load().unwrap().is_none(), "the old sign-in is removed after the copy");

    // Running it again changes nothing.
    assert!(migrate_from_v02(&mut cfg, dir.path(), &[legacy], &make).unwrap().is_none());
    assert_eq!(cfg.accounts.len(), 1);
}

#[test]
fn acct_012_upgrade_of_a_signed_out_0_2_keeps_the_folders_on_a_placeholder() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::load_or_init(dir.path(), "pc").unwrap();
    cfg.pairs.push(old_pair(&dir.path().join("m")));
    let legacy: Arc<dyn TokenStore> = Arc::new(MemoryStore::default());
    let make = file_targets(dir.path());
    let id = migrate_from_v02(&mut cfg, dir.path(), &[legacy], &make).unwrap().unwrap();
    assert!(cfg.accounts[0].disconnected && cfg.accounts[0].email.is_empty());
    assert_eq!(cfg.pairs[0].account_id, id);

    // The first account that signs in takes the placeholder over, so the folders carry on.
    let who = AccountIdentity {
        google_id: Some("g1".into()),
        email: "me@gmail.com".into(),
        name: "Me".into(),
    };
    assert_eq!(cfg.upsert_account(&who).unwrap(), id);
    assert_eq!(cfg.accounts.len(), 1);
    assert!(!cfg.accounts[0].disconnected);
    assert_eq!(cfg.accounts[0].google_id.as_deref(), Some("g1"));
}

#[test]
fn acct_012_nothing_to_upgrade_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::load_or_init(dir.path(), "pc").unwrap();
    let legacy: Arc<dyn TokenStore> = Arc::new(MemoryStore::default());
    let make = file_targets(dir.path());
    assert!(migrate_from_v02(&mut cfg, dir.path(), &[legacy], &make).unwrap().is_none());
    assert!(cfg.accounts.is_empty(), "a first-time install starts with no accounts");
}

#[test]
fn acct_012_upgrade_works_with_no_network_at_all() {
    // The function takes no client and no endpoints: it cannot reach Google.
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::load_or_init(dir.path(), "pc").unwrap();
    let legacy: Arc<dyn TokenStore> = Arc::new(MemoryStore::default());
    legacy.save(&tok(None)).unwrap();
    let make = file_targets(dir.path());
    let id = migrate_from_v02(&mut cfg, dir.path(), &[legacy], &make).unwrap().unwrap();
    assert!(cfg.accounts[0].email.is_empty(), "the email is filled in later, online");
    assert!(make(&id).load().unwrap().is_some());
}

#[test]
fn acct_003_identity_comes_from_googles_stable_id_and_email() {
    let u = DriveUser {
        display_name: " Ann ".into(),
        email_address: " ann@gmail.com ".into(),
        permission_id: Some("123".into()),
        photo_link: None,
    };
    let who = identity_of(&u);
    assert_eq!(who.google_id.as_deref(), Some("123"));
    assert_eq!((who.email.as_str(), who.name.as_str()), ("ann@gmail.com", "Ann"));
    let none = DriveUser {
        permission_id: Some(String::new()),
        ..u
    };
    assert!(identity_of(&none).google_id.is_none());
}

#[test]
fn acct_016_only_googles_picture_host_is_trusted() {
    assert!(photo_link_ok("https://lh3.googleusercontent.com/a/abc=s64"));
    assert!(photo_link_ok("https://googleusercontent.com/x"));
    assert!(!photo_link_ok("http://lh3.googleusercontent.com/a"));
    assert!(!photo_link_ok("https://evil.com/lh3.googleusercontent.com"));
    assert!(!photo_link_ok("https://googleusercontent.com.evil.com/a"));
    assert!(!photo_link_ok("https://notgoogleusercontent.com/a"));
    assert!(!photo_link_ok("https://user:pw@lh3.googleusercontent.com/a"));
    assert!(!photo_link_ok("https://lh3.googleusercontent.com:8443/a"));
    assert!(!photo_link_ok("file:///etc/passwd"));
    assert!(!photo_link_ok("data:image/png;base64,AAAA"));
}

#[test]
fn acct_016_only_small_real_pictures_become_data_urls() {
    let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];
    assert!(photo_data_url(&png).unwrap().starts_with("data:image/png;base64,"));
    let jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 0];
    assert!(photo_data_url(&jpg).unwrap().starts_with("data:image/jpeg;base64,"));
    assert!(photo_data_url(b"GIF89a....").unwrap().starts_with("data:image/gif;base64,"));
    let mut webp = b"RIFF\0\0\0\0WEBPVP8 ".to_vec();
    webp.extend_from_slice(&[0; 8]);
    assert!(photo_data_url(&webp).unwrap().starts_with("data:image/webp;base64,"));
    // Not pictures, or too big: refused, whatever the server said they were.
    assert!(photo_data_url(b"<svg onload=alert(1)>").is_none());
    assert!(photo_data_url(b"<html></html>").is_none());
    assert!(photo_data_url(&[]).is_none());
    let mut big = vec![0x89, b'P', b'N', b'G'];
    big.resize(MAX_PHOTO_BYTES + 1, 0);
    assert!(photo_data_url(&big).is_none());
}

#[test]
fn acct_020_all_accounts_together_stay_under_googles_project_limit() {
    assert!(DEFAULT_UNITS_PER_MIN < ALL_ACCOUNTS_UNITS_PER_MIN);
    assert!(ALL_ACCOUNTS_UNITS_PER_MIN < PROJECT_UNITS_PER_MIN);
    assert_eq!(ALL_ACCOUNTS_UNITS_PER_MIN, 800_000);
}

#[tokio::test]
async fn acct_020_a_shared_gate_makes_accounts_wait_for_each_other() {
    // Each account has its own budget, and every request also counts against one
    // gate shared by all accounts (a short window keeps the test quick).
    let window = Duration::from_millis(400);
    let shared = Arc::new(QuotaGate::with_window(1_000, window));
    let own_a = QuotaGate::with_window(1_000, window);
    let own_b = QuotaGate::with_window(1_000, window);
    let start = Instant::now();
    own_a.take(600).await;
    shared.take(600).await;
    own_b.take(600).await; // fits account B's own budget...
    shared.take(600).await; // ...but not the shared one until A's request leaves the window
    assert!(start.elapsed() >= Duration::from_millis(350), "{:?}", start.elapsed());
    assert_eq!(own_a.used(), 600, "each account's own budget is separate");
}
