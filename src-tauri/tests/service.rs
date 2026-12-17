//! PAIR-006, PAIR-007, PAIR-010, PAIR-011, SEC-009, SEC-010 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use gd_sync_lib::service::{
    add_pair, apply_settings, check_open_path, relocate_drive, relocate_local, remove_pair, SettingsInput,
};
use gds_core::config::{Config, Missing, MissingSide};
use gds_core::names::Os;
use gds_core::state::PairState;
use gds_core::testing::{FakeRemote, ROOT};

fn setup() -> (tempfile::TempDir, Config) {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Config::load_or_init(&dir.path().join("data"), "host").unwrap();
    (dir, cfg)
}

#[tokio::test]
async fn pair_006_edit_access_required() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let editable = r.add_folder(ROOT, "editable");
    let data = dir.path().join("data");
    // The root becomes view-only; the sub-folder stays editable.
    r.set_root_edit_access(false);
    let err = add_pair(&r, &mut cfg, &data, ROOT, &dir.path().join("a"), Os::current())
        .await
        .unwrap_err();
    assert!(err.contains("view"), "{err}");
    let ok = add_pair(
        &r,
        &mut cfg,
        &data,
        &editable,
        &dir.path().join("b"),
        Os::current(),
    )
    .await
    .unwrap();
    assert_eq!(ok.remote_name, "editable");
    assert!(dir.path().join("b").is_dir(), "local folder created");
    assert_eq!(cfg.pairs.len(), 1);
}

#[tokio::test]
async fn sec_010_inputs_validated_in_rust() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    assert!(
        add_pair(&r, &mut cfg, &data, ROOT, Path::new("relative"), Os::current())
            .await
            .is_err()
    );
    assert!(add_pair(
        &r,
        &mut cfg,
        &data,
        "missing-id",
        &dir.path().join("x"),
        Os::current()
    )
    .await
    .is_err());
    let file = r.web_put(ROOT, "file.txt", b"x", "a");
    assert!(
        add_pair(&r, &mut cfg, &data, &file, &dir.path().join("y"), Os::current())
            .await
            .is_err()
    );
    let long = "x".repeat(10_000);
    assert!(
        add_pair(&r, &mut cfg, &data, &long, &dir.path().join("z"), Os::current())
            .await
            .is_err()
    );

    let bad = [
        SettingsInput {
            device_name: String::new(),
            recovery_path: dir.path().join("r"),
            retention_days: 1,
            interval_secs: 30,
            parallel_files: 30,
            parallel_mb: 100,
            ownership_batch: 1000,
            ownership_wait_min: 10,
        },
        SettingsInput {
            device_name: "pc".into(),
            recovery_path: PathBuf::from("rel"),
            retention_days: 1,
            interval_secs: 30,
            parallel_files: 30,
            parallel_mb: 100,
            ownership_batch: 1000,
            ownership_wait_min: 10,
        },
        SettingsInput {
            device_name: "pc".into(),
            recovery_path: dir.path().join("r"),
            retention_days: 99_999,
            interval_secs: 30,
            parallel_files: 30,
            parallel_mb: 100,
            ownership_batch: 1000,
            ownership_wait_min: 10,
        },
        SettingsInput {
            device_name: "pc".into(),
            recovery_path: dir.path().join("r"),
            retention_days: 1,
            interval_secs: 1,
            parallel_files: 30,
            parallel_mb: 100,
            ownership_batch: 1000,
            ownership_wait_min: 10,
        },
    ];
    for b in bad {
        assert!(
            apply_settings(&mut cfg, b.clone(), Os::current()).is_err(),
            "{b:?}"
        );
    }
    assert_eq!(cfg.interval_secs, 60, "rejected settings leave config unchanged");
}

#[tokio::test]
async fn sec_010_recovery_cannot_overlap_a_pair() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    add_pair(
        &r,
        &mut cfg,
        &data,
        ROOT,
        &dir.path().join("mirror"),
        Os::current(),
    )
    .await
    .unwrap();
    let s = SettingsInput {
        device_name: "pc".into(),
        recovery_path: dir.path().join("mirror/rec"),
        retention_days: 1,
        interval_secs: 30,
        parallel_files: 30,
        parallel_mb: 100,
        ownership_batch: 1000,
        ownership_wait_min: 10,
    };
    assert!(apply_settings(&mut cfg, s, Os::current()).is_err());
}

#[tokio::test]
async fn pair_007_remove_pair_deletes_state_but_not_files() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    let local = dir.path().join("mirror");
    let p = add_pair(&r, &mut cfg, &data, ROOT, &local, Os::current())
        .await
        .unwrap();
    std::fs::write(local.join("keep.txt"), "mine").unwrap();
    let sp = PairState::path_for(&data, &p.id);
    PairState::default().save(&sp).unwrap();
    remove_pair(&mut cfg, &data, &p.id).unwrap();
    assert!(cfg.pairs.is_empty());
    assert!(!sp.exists());
    assert!(local.join("keep.txt").exists());
    assert!(remove_pair(&mut cfg, &data, "nope").is_err());
}

#[tokio::test]
async fn sec_009_open_path_only_known_folders() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    let local = dir.path().join("mirror");
    add_pair(&r, &mut cfg, &data, ROOT, &local, Os::current())
        .await
        .unwrap();
    assert!(check_open_path(&cfg, &local).is_ok());
    assert!(check_open_path(&cfg, &cfg.recovery_path.clone()).is_ok());
    for bad in [
        dir.path().to_path_buf(),
        local.join(".."),
        PathBuf::from("/etc"),
        PathBuf::from("C:\\Windows"),
    ] {
        assert!(check_open_path(&cfg, &bad).is_err(), "{}", bad.display());
    }
}

// ---------- CRED-001..004: the OAuth client comes from the environment, never from a form ----------

mod creds {
    use std::collections::HashMap;
    use std::fs;

    use gd_sync_lib::service::{parse_dotenv, resolve_creds};

    const ID: &str = "123-abc.apps.googleusercontent.com";

    fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn cred_001_process_environment_wins() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join(".env");
        fs::write(
            &f,
            "GOOGLE_CLIENT_ID=999-zzz.apps.googleusercontent.com\nGOOGLE_CLIENT_SECRET=file",
        )
        .unwrap();
        let got = resolve_creds(
            env_of(&[("GOOGLE_CLIENT_ID", ID), ("GOOGLE_CLIENT_SECRET", "env")]),
            &[f],
            (None, None),
            ("", ""),
        );
        assert_eq!(got, Some((ID.to_string(), "env".to_string())));
    }

    #[test]
    fn cred_002_dotenv_file_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("nope/.env");
        let f = dir.path().join(".env");
        fs::write(
            &f,
            format!("# comment\r\n\r\nexport GOOGLE_CLIENT_ID=\"{ID}\"\r\nGOOGLE_CLIENT_SECRET = 'sec ret' \r\nOTHER=x\r\n"),
        )
        .unwrap();
        let got = resolve_creds(env_of(&[]), &[missing, f], (None, None), ("", ""));
        assert_eq!(got, Some((ID.to_string(), "sec ret".to_string())));
        assert_eq!(parse_dotenv("A=1\n#B=2\nC = \"x=y\"").len(), 2);
    }

    #[test]
    fn cred_003_build_time_values_then_saved_config() {
        let got = resolve_creds(env_of(&[]), &[], (Some(ID), Some("embedded")), ("", ""));
        assert_eq!(got.unwrap().1, "embedded");
        let got = resolve_creds(env_of(&[]), &[], (None, None), (ID, "saved"));
        assert_eq!(got.unwrap().1, "saved");
        assert_eq!(resolve_creds(env_of(&[]), &[], (None, None), ("", "")), None);
    }

    #[test]
    fn cred_004_invalid_values_are_skipped() {
        let got = resolve_creds(
            env_of(&[
                ("GOOGLE_CLIENT_ID", "not-a-client-id"),
                ("GOOGLE_CLIENT_SECRET", "x"),
            ]),
            &[],
            (Some(ID), Some("")),
            (ID, "saved"),
        );
        assert_eq!(
            got,
            Some((ID.to_string(), "saved".to_string())),
            "bad env and empty embedded secret are ignored"
        );
    }
}

#[test]
fn xfer_007_parallel_settings_are_validated_and_saved() {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = Config::load_or_init(dir.path(), "host").unwrap();
    assert_eq!((cfg.parallel_files, cfg.parallel_mb), (30, 100), "defaults");
    let mk = |f, m| SettingsInput {
        device_name: "pc".into(),
        recovery_path: dir.path().join("rec"),
        retention_days: 30,
        interval_secs: 30,
        parallel_files: f,
        parallel_mb: m,
        ownership_batch: 1000,
        ownership_wait_min: 10,
    };
    for (f, m) in [(0, 100), (101, 100), (30, 0), (30, 5000)] {
        assert!(
            apply_settings(&mut cfg, mk(f, m), Os::current()).is_err(),
            "{f} {m}"
        );
    }
    apply_settings(&mut cfg, mk(50, 250), Os::current()).unwrap();
    assert_eq!((cfg.parallel_files, cfg.parallel_mb), (50, 250));
}

fn mark_missing(cfg: &mut Config, side: MissingSide) {
    cfg.pairs[0].missing = Some(Missing {
        side,
        since_ms: 1,
        message: "gone".into(),
    });
}

/// PAIR-010: "Locate folder" on this computer.
#[tokio::test]
async fn pair_010_locate_moved_local_folder() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    let other_drive = r.add_folder(ROOT, "other");
    add_pair(&r, &mut cfg, &data, ROOT, &dir.path().join("a"), Os::current())
        .await
        .unwrap();
    add_pair(
        &r,
        &mut cfg,
        &data,
        &other_drive,
        &dir.path().join("b"),
        Os::current(),
    )
    .await
    .unwrap();
    let id = cfg.pairs[0].id.clone();
    let mut st = PairState::default();
    st.root_id = ROOT.into();
    st.save(&PairState::path_for(&data, &id)).unwrap();
    // The user moved the folder.
    std::fs::rename(dir.path().join("a"), dir.path().join("moved")).unwrap();
    mark_missing(&mut cfg, MissingSide::Local);

    // Not a folder / inside another pair / relative: refused, nothing changes.
    for bad in [
        dir.path().join("nope"),
        dir.path().join("b/inner"),
        PathBuf::from("rel"),
    ] {
        let _ = std::fs::create_dir_all(dir.path().join("b/inner"));
        assert!(
            relocate_local(&mut cfg, &data, &id, &bad, Os::current()).is_err(),
            "{bad:?}"
        );
        assert!(cfg.pairs[0].missing.is_some());
    }

    relocate_local(&mut cfg, &data, &id, &dir.path().join("moved"), Os::current()).unwrap();
    assert_eq!(cfg.pairs[0].local_path, dir.path().join("moved"));
    assert!(cfg.pairs[0].missing.is_none(), "alert cleared");
    assert!(
        !PairState::path_for(&data, &id).exists(),
        "state reset so the next run merges without deleting"
    );
}

/// PAIR-011: "Locate folder" on Drive.
#[tokio::test]
async fn pair_011_locate_drive_folder() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    let old = r.add_folder(ROOT, "old");
    let taken = r.add_folder(ROOT, "taken");
    let new = r.add_folder(ROOT, "new home");
    add_pair(&r, &mut cfg, &data, &old, &dir.path().join("a"), Os::current())
        .await
        .unwrap();
    add_pair(&r, &mut cfg, &data, &taken, &dir.path().join("b"), Os::current())
        .await
        .unwrap();
    let id = cfg.pairs[0].id.clone();
    mark_missing(&mut cfg, MissingSide::Drive);

    let err = relocate_drive(&r, &mut cfg, &data, &id, &taken, Os::current())
        .await
        .unwrap_err();
    assert!(err.contains("already mirrored"), "{err}");
    assert!(relocate_drive(&r, &mut cfg, &data, &id, "bad id!", Os::current())
        .await
        .is_err());
    assert!(cfg.pairs[0].missing.is_some());

    relocate_drive(&r, &mut cfg, &data, &id, &new, Os::current())
        .await
        .unwrap();
    let p = &cfg.pairs[0];
    assert_eq!(p.remote_id, new);
    assert_eq!(p.remote_name, "new home");
    assert_eq!(p.local_path, dir.path().join("a"), "local folder unchanged");
    assert!(p.missing.is_none());
}

/// PAIR-012: an active pair can be pointed at another local or Drive folder.
#[tokio::test]
async fn pair_012_change_destinations_of_an_active_pair() {
    let (dir, mut cfg) = setup();
    let r = FakeRemote::new();
    let data = dir.path().join("data");
    let target = r.add_folder(ROOT, "Target");
    add_pair(&r, &mut cfg, &data, ROOT, &dir.path().join("a"), Os::current())
        .await
        .unwrap();
    let id = cfg.pairs[0].id.clone();
    assert!(cfg.pairs[0].missing.is_none());

    std::fs::create_dir_all(dir.path().join("new-local")).unwrap();
    relocate_local(&mut cfg, &data, &id, &dir.path().join("new-local"), Os::current()).unwrap();
    assert_eq!(cfg.pairs[0].local_path, dir.path().join("new-local"));
    assert_eq!(cfg.pairs[0].remote_id, ROOT, "Drive side unchanged");

    cfg.pairs[0].remote_path = vec!["My Drive".into()];
    relocate_drive(&r, &mut cfg, &data, &id, &target, Os::current())
        .await
        .unwrap();
    assert_eq!(cfg.pairs[0].remote_id, target);
    assert_eq!(cfg.pairs[0].remote_name, "Target");
    assert!(
        cfg.pairs[0].remote_path.is_empty(),
        "old path cleared until refreshed"
    );
    assert_eq!(
        cfg.pairs[0].local_path,
        dir.path().join("new-local"),
        "local side unchanged"
    );
}

#[test]
fn ign_006_gdsignore_is_read_and_saved_in_the_mirrored_folder() {
    use gd_sync_lib::service::{read_ignore_file, write_ignore_file};
    let (dir, mut cfg) = setup();
    let local = dir.path().join("Work");
    std::fs::create_dir_all(&local).unwrap();
    cfg.pairs.push(gds_core::config::PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: "r1".into(),
        remote_name: "Work".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: local.clone(),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    });
    let os = Os::current();

    let v = read_ignore_file(&cfg, "p1", os).unwrap();
    assert!(!v.exists && v.text.is_empty() && v.patterns == 0);
    assert!(v.template.contains(".DS_Store"));
    assert_eq!(PathBuf::from(&v.path), local.join(".gdsignore"));

    let v = write_ignore_file(&cfg, "p1", "# junk\r\n*.tmp\r\ncache/", os).unwrap();
    assert!(v.exists);
    assert_eq!(v.patterns, 2);
    assert_eq!(
        std::fs::read_to_string(local.join(".gdsignore")).unwrap(),
        "# junk\n*.tmp\ncache/\n"
    );
    let leftovers: Vec<_> = std::fs::read_dir(&local)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(leftovers.len(), 1, "no temporary file left behind: {leftovers:?}");

    // Too large, or not plain text: refused, file unchanged.
    assert!(write_ignore_file(&cfg, "p1", &"x".repeat(70 * 1024), os).is_err());
    assert!(write_ignore_file(&cfg, "p1", "a\0b", os).is_err());
    assert_eq!(read_ignore_file(&cfg, "p1", os).unwrap().patterns, 2);

    // Empty text removes the file.
    let v = write_ignore_file(&cfg, "p1", "  \n", os).unwrap();
    assert!(!v.exists && !local.join(".gdsignore").exists());

    // Unknown pair, or a mirrored folder that is not on this computer.
    assert!(read_ignore_file(&cfg, "nope", os).is_err());
    std::fs::remove_dir_all(&local).unwrap();
    assert!(write_ignore_file(&cfg, "p1", "*.tmp", os).is_err());
}
