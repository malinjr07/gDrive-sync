//! SEC-001, SEC-020 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use gds_drive::oauth::Token;
use gds_drive::token_store::{FileStore, KeyringStore, TokenStore};

fn tok() -> Token {
    Token {
        access_token: "a".into(),
        refresh_token: "r".into(),
        expires_at_ms: 5,
        email: Some("me@x.com".into()),
    }
}

#[test]
fn sec_001_file_store_round_trip_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let s = FileStore::new(dir.path().join("token.json"));
    assert!(s.load().unwrap().is_none());
    s.save(&tok()).unwrap();
    assert_eq!(s.load().unwrap().unwrap(), tok());
    s.delete().unwrap();
    assert!(s.load().unwrap().is_none());
    s.delete().unwrap(); // deleting twice is fine
}

#[cfg(unix)]
#[test]
fn sec_020_file_store_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("token.json");
    FileStore::new(p.clone()).save(&tok()).unwrap();
    assert_eq!(std::fs::metadata(p).unwrap().permissions().mode() & 0o777, 0o600);
}

/// Uses the real OS keychain. Run with `cargo test -- --ignored` on a desktop session.
#[test]
#[ignore = "needs an unlocked OS keychain (Windows Credential Manager / Linux Secret Service)"]
fn sec_001_keyring_round_trip() {
    let s = KeyringStore::new("gd-sync-test", "test-user");
    s.save(&tok()).unwrap();
    assert_eq!(s.load().unwrap().unwrap(), tok());
    s.delete().unwrap();
    assert!(s.load().unwrap().is_none());
}
