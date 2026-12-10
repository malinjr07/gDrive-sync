//! PAIR-001..005, SET-001..004, DEV-005, SEC-020 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use gds_core::config::{
    overlaps, validate_settings, AccountIdentity, Config, ConfigError, PairConfig, MAX_ACCOUNTS,
};
use gds_core::names::Os;

fn abs(p: &str) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(format!("C:\\{}", p.trim_start_matches('/').replace('/', "\\")))
    } else {
        PathBuf::from(p)
    }
}

fn with_pair(local: &Path) -> Config {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Config::load_or_init(dir.path(), "host").unwrap();
    c.pairs.push(PairConfig {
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
    });
    c
}

#[test]
fn set_003_defaults_on_first_run_and_dev_005_stable_device_id() {
    let dir = tempfile::tempdir().unwrap();
    let c = Config::load_or_init(dir.path(), "my-host").unwrap();
    assert_eq!(c.device_name, "my-host");
    assert_eq!(c.recovery_path, dir.path().join("Recovery"));
    assert_eq!((c.retention_days, c.interval_secs), (30, 30));
    assert_eq!(c.device_id.len(), 16);
    assert!(c.device_id.chars().all(|ch| ch.is_ascii_hexdigit()));
    let again = Config::load_or_init(dir.path(), "other-host").unwrap();
    assert_eq!(again.device_id, c.device_id, "device ID must survive restarts");
    assert_eq!(again.device_name, "my-host");
    let other = Config::load_or_init(tempfile::tempdir().unwrap().path(), "h").unwrap();
    assert_ne!(other.device_id, c.device_id, "each install gets its own ID");
}

#[test]
fn set_004_save_round_trip_and_corrupt_config() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Config::load_or_init(dir.path(), "h").unwrap();
    c.retention_days = 7;
    c.save(dir.path()).unwrap();
    assert_eq!(Config::load_or_init(dir.path(), "h").unwrap().retention_days, 7);
    fs::write(dir.path().join("config.json"), "{not json").unwrap();
    assert!(matches!(
        Config::load_or_init(dir.path(), "h"),
        Err(ConfigError::Corrupt(_))
    ));
}

#[test]
fn set_001_device_name_rules() {
    let rec = abs("/recovery");
    assert!(validate_settings("pc", &rec, 30, 30).is_ok());
    assert!(validate_settings("   ", &rec, 30, 30).is_err());
    assert!(validate_settings(&"x".repeat(61), &rec, 30, 30).is_err());
    assert!(validate_settings(&"x".repeat(60), &rec, 30, 30).is_ok());
}

#[test]
fn set_002_ranges() {
    let rec = abs("/recovery");
    assert!(validate_settings("pc", &rec, 0, 10).is_ok());
    assert!(validate_settings("pc", &rec, 3650, 3600).is_ok());
    assert!(validate_settings("pc", &rec, 3651, 30).is_err());
    assert!(validate_settings("pc", &rec, 30, 9).is_err());
    assert!(validate_settings("pc", &rec, 30, 3601).is_err());
    assert!(validate_settings("pc", Path::new("relative/rec"), 30, 30).is_err());
}

#[test]
fn pair_001_absolute_path_required() {
    let c = with_pair(&abs("/home/u/Work"));
    let data = abs("/data");
    assert!(c
        .check_new_pair(&data, "r2", Path::new("relative/dir"), Os::current())
        .is_err());
    assert!(c
        .check_new_pair(&data, "r2", &abs("/home/u/Other"), Os::current())
        .is_ok());
}

#[test]
fn pair_002_no_overlapping_pairs() {
    let c = with_pair(&abs("/home/u/Work"));
    let data = abs("/data");
    for bad in ["/home/u/Work", "/home/u/Work/sub", "/home/u", "/home/u/Work/"] {
        assert!(
            c.check_new_pair(&data, "r2", &abs(bad), Os::current()).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn pair_003_overlap_rules() {
    assert!(!overlaps(&abs("/a/b"), &abs("/a/bc"), Os::Linux));
    assert!(overlaps(&abs("/a/b"), &abs("/a/b/c"), Os::Linux));
    assert!(!overlaps(&abs("/A/B"), &abs("/a/b"), Os::Linux));
    assert!(overlaps(
        Path::new("C:\\Users\\Me\\Work"),
        Path::new("c:\\users\\me\\work\\sub"),
        Os::Windows
    ));
    assert!(overlaps(&abs("/a/./b"), &abs("/a/b"), Os::Linux));
}

#[test]
fn pair_004_not_recovery_or_data_folder() {
    let dir = tempfile::tempdir().unwrap();
    let c = Config::load_or_init(dir.path(), "h").unwrap();
    assert!(c
        .check_new_pair(dir.path(), "r", &c.recovery_path, Os::current())
        .is_err());
    assert!(c
        .check_new_pair(dir.path(), "r", dir.path(), Os::current())
        .is_err());
    assert!(c
        .check_new_pair(dir.path(), "r", &c.recovery_path.join("x"), Os::current())
        .is_err());
}

#[test]
fn pair_005_same_drive_folder_twice() {
    let c = with_pair(&abs("/home/u/Work"));
    assert!(c
        .check_new_pair(&abs("/data"), "r1", &abs("/elsewhere"), Os::current())
        .is_err());
}

#[cfg(unix)]
#[test]
fn sec_020_config_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    Config::load_or_init(dir.path(), "h").unwrap();
    let mode = fs::metadata(dir.path().join("config.json"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}

fn who(google_id: Option<&str>, email: &str) -> AccountIdentity {
    AccountIdentity {
        google_id: google_id.map(Into::into),
        email: email.into(),
        name: "Name".into(),
    }
}

fn fresh() -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir().unwrap();
    let c = Config::load_or_init(dir.path(), "host").unwrap();
    (dir, c)
}

#[test]
fn acct_001_accounts_are_added_with_their_own_random_ids() {
    let (_d, mut c) = fresh();
    assert!(c.accounts.is_empty(), "a new install has no account yet");
    let a = c.upsert_account(&who(Some("g1"), "ann@gmail.com")).unwrap();
    let b = c.upsert_account(&who(Some("g2"), "bob@gmail.com")).unwrap();
    assert_ne!(a, b);
    assert_eq!(c.accounts.len(), 2);
    assert!(!a.is_empty() && a.chars().all(|ch| ch.is_ascii_hexdigit()));
}

#[test]
fn acct_003_signing_in_again_updates_the_account_instead_of_adding_a_copy() {
    let (_d, mut c) = fresh();
    let id = c.upsert_account(&who(Some("g1"), "ann@gmail.com")).unwrap();
    c.accounts[0].disconnected = true;
    // Same Google ID, new email (the user renamed the address): the same account.
    let again = c.upsert_account(&who(Some("g1"), "ann.new@gmail.com")).unwrap();
    assert_eq!(again, id);
    assert_eq!(c.accounts.len(), 1);
    assert_eq!(c.accounts[0].email, "ann.new@gmail.com");
    assert!(!c.accounts[0].disconnected, "signing in again reconnects it");
    // No Google ID known on either side: the email decides, ignoring case.
    let (_d2, mut c2) = fresh();
    let first = c2.upsert_account(&who(None, "Ann@Gmail.com")).unwrap();
    assert_eq!(c2.upsert_account(&who(None, "ann@gmail.com")).unwrap(), first);
    assert_eq!(c2.accounts.len(), 1);
}

#[test]
fn acct_003_google_id_is_checked_before_the_email() {
    let (_d, mut c) = fresh();
    let a = c.upsert_account(&who(Some("g1"), "ann@gmail.com")).unwrap();
    let b = c.upsert_account(&who(Some("g2"), "bob@gmail.com")).unwrap();
    // Bob's address now arrives with Ann's Google ID: Google's ID wins.
    assert_eq!(c.upsert_account(&who(Some("g1"), "bob@gmail.com")).unwrap(), a);
    assert_ne!(a, b);
}

#[test]
fn acct_002_at_most_ten_accounts_per_computer() {
    let (_d, mut c) = fresh();
    for i in 0..MAX_ACCOUNTS {
        c.upsert_account(&who(Some(&format!("g{i}")), &format!("u{i}@gmail.com"))).unwrap();
    }
    let err = c.upsert_account(&who(Some("g99"), "late@gmail.com")).unwrap_err();
    assert!(matches!(err, ConfigError::Invalid(_)));
    assert!(err.to_string().contains("10"), "{err}");
    assert_eq!(c.accounts.len(), MAX_ACCOUNTS);
    // An account that is already here can still sign in again at the limit.
    assert!(c.upsert_account(&who(Some("g3"), "u3@gmail.com")).is_ok());
}

#[test]
fn acct_005_only_a_disconnected_account_without_folders_can_be_removed() {
    let (d, mut c) = fresh();
    let id = c.upsert_account(&who(Some("g1"), "ann@gmail.com")).unwrap();
    assert!(c.remove_account(&id).is_err(), "still connected");
    c.accounts[0].disconnected = true;
    let p = PairConfig {
        id: "p1".into(),
        account_id: id.clone(),
        remote_id: "r".into(),
        remote_name: "W".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: d.path().join("x"),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    };
    c.pairs.push(p);
    assert!(c.remove_account(&id).is_err(), "it still has a folder");
    c.pairs.clear();
    assert!(c.remove_account(&id).is_ok());
    assert!(c.accounts.is_empty());
    assert!(c.remove_account(&id).is_err(), "already gone");
}

#[test]
fn acct_012_settings_from_0_2_still_load_and_folders_get_the_first_account() {
    let dir = tempfile::tempdir().unwrap();
    let local = abs("/work");
    let old = format!(
        r#"{{"device_id": "d1", "device_name": "pc", "recovery_path": {}, "retention_days": 30, "interval_secs": 30,
            "pairs": [{{"id": "p1", "remote_id": "r1", "remote_name": "Work", "local_path": {}}}]}}"#,
        serde_json::to_string(&abs("/rec")).unwrap(),
        serde_json::to_string(&local).unwrap()
    );
    fs::write(dir.path().join("config.json"), old).unwrap();
    let mut c = Config::load_or_init(dir.path(), "pc").unwrap();
    assert!(c.accounts.is_empty());
    assert_eq!(c.pairs[0].account_id, "", "0.2 folders have no account until the upgrade");
    assert_eq!(c.assign_unowned_pairs("acct1"), 1);
    assert_eq!(c.pairs[0].account_id, "acct1");
    assert_eq!(c.assign_unowned_pairs("acct2"), 0, "folders that have an account are left alone");
    c.save(dir.path()).unwrap();
    let again = Config::load_or_init(dir.path(), "pc").unwrap();
    assert_eq!(again.pairs[0].account_id, "acct1");
}

#[test]
fn acct_015_every_folder_records_its_account() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = with_pair(&abs("/a"));
    c.pairs[0].account_id = "acct9".into();
    c.save(dir.path()).unwrap();
    let back = Config::load_or_init(dir.path(), "pc").unwrap();
    assert_eq!(back.pairs[0].account_id, "acct9");
}
