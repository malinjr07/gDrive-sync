//! PAIR-001..005, SET-001..004, DEV-005, SEC-020 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use gds_core::config::{overlaps, validate_settings, Config, ConfigError, PairConfig};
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
        remote_id: "r1".into(),
        remote_name: "Work".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: local.to_path_buf(),
        enabled: true,
        missing: None,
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
