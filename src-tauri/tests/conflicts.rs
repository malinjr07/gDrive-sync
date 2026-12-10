//! UI-019: conflict review — the store, the activity-log backfill and the three
//! choices (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gd_sync_lib::conflicts::{backfill, current_path, resolve, Choice, ConflictRecord, ConflictStore};
use gds_core::config::PairConfig;
use gds_core::engine::{Action, ConflictInfo, Event};

struct Setup {
    _dir: tempfile::TempDir,
    data: PathBuf,
    local: PathBuf,
    recovery: PathBuf,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let local = dir.path().join("Mirror");
    let recovery = dir.path().join("Recovery");
    for d in [&data, &local, &recovery] {
        fs::create_dir_all(d).unwrap();
    }
    Setup {
        data,
        local,
        recovery,
        _dir: dir,
    }
}

fn pair(local: &Path) -> PairConfig {
    PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: "root".into(),
        remote_name: "Work".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: local.to_path_buf(),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    }
}

/// A conflict on `docs/plan.txt`: newer version in place, older one in recovery.
fn conflict(s: &Setup) -> ConflictRecord {
    fs::create_dir_all(s.local.join("docs")).unwrap();
    fs::write(s.local.join("docs/plan.txt"), "newer").unwrap();
    let saved = s
        .recovery
        .join("My Mac-2026-12-08/Work/docs/plan (synced 2026-12-08 10-00-00).txt");
    fs::create_dir_all(saved.parent().unwrap()).unwrap();
    fs::write(&saved, "older").unwrap();
    ConflictRecord {
        id: "c1".into(),
        time_ms: 1,
        pair_id: "p1".into(),
        pair: "Work".into(),
        path: "docs/plan.txt".into(),
        kept_from: Some("ACER".into()),
        other_from: "My Mac".into(),
        other_copy: saved,
    }
}

fn event(action: Action, path: &str, device: &str, detail: &str, conflict: Option<ConflictInfo>) -> Event {
    Event {
        time_ms: 5,
        pair: "Work".into(),
        action,
        path: path.into(),
        device: Some(device.into()),
        detail: Some(detail.into()),
        conflict,
    }
}

#[test]
fn ui_019_keep_newer_deletes_only_the_older_copy() {
    let s = setup();
    let c = conflict(&s);
    resolve(&c, &s.local, &s.recovery, Choice::KeepNewer, SystemTime::now()).unwrap();
    assert!(!c.other_copy.exists());
    assert_eq!(
        fs::read_to_string(s.local.join("docs/plan.txt")).unwrap(),
        "newer"
    );
}

#[test]
fn ui_019_keep_older_puts_it_back_as_the_newest_version() {
    let s = setup();
    let c = conflict(&s);
    let now = UNIX_EPOCH + Duration::from_secs(1_900_000_000);
    resolve(&c, &s.local, &s.recovery, Choice::KeepOlder, now).unwrap();
    let cur = s.local.join("docs/plan.txt");
    assert_eq!(fs::read_to_string(&cur).unwrap(), "older");
    assert_eq!(
        fs::metadata(&cur).unwrap().modified().unwrap(),
        now,
        "newest, so it syncs everywhere"
    );
    assert!(!c.other_copy.exists());
    let leftovers: Vec<_> = fs::read_dir(s.local.join("docs")).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "no temp file left behind");
}

#[test]
fn ui_019_keep_both_moves_the_older_copy_next_to_the_file() {
    let s = setup();
    let c = conflict(&s);
    let dest = resolve(&c, &s.local, &s.recovery, Choice::KeepBoth, SystemTime::now()).unwrap();
    assert_eq!(dest, s.local.join("docs/plan (from My Mac).txt"));
    assert_eq!(fs::read_to_string(&dest).unwrap(), "older");
    assert_eq!(
        fs::read_to_string(s.local.join("docs/plan.txt")).unwrap(),
        "newer"
    );
    // A second one gets a new name.
    let c2 = conflict(&s);
    let dest2 = resolve(&c2, &s.local, &s.recovery, Choice::KeepBoth, SystemTime::now()).unwrap();
    assert_eq!(dest2, s.local.join("docs/plan (from My Mac 2).txt"));
}

#[test]
fn ui_019_refuses_paths_outside_the_folders() {
    let s = setup();
    let mut c = conflict(&s);
    c.path = "../escape.txt".into();
    assert!(resolve(&c, &s.local, &s.recovery, Choice::KeepOlder, SystemTime::now()).is_err());
    assert!(current_path(&s.local, "a/./b").is_err());
    assert!(current_path(&s.local, "C:/x").is_err());

    // The "older copy" must be in the recovery folder.
    let mut c = conflict(&s);
    let outside = s.data.join("secret.txt");
    fs::write(&outside, "x").unwrap();
    c.other_copy = outside.clone();
    assert!(resolve(&c, &s.local, &s.recovery, Choice::KeepNewer, SystemTime::now()).is_err());
    assert!(outside.exists(), "never deleted");
}

#[test]
fn ui_019_store_keeps_records_until_resolved_or_the_copy_is_gone() {
    let s = setup();
    let store = ConflictStore::open(&s.data, &[pair(&s.local)]);
    assert!(store.list().is_empty());
    let c = conflict(&s);
    let e = event(
        Action::Conflict,
        "docs/plan.txt",
        "ACER",
        "both sides changed",
        Some(ConflictInfo {
            pair_id: "p1".into(),
            other_copy: c.other_copy.clone(),
            other_from: "My Mac".into(),
        }),
    );
    store.add(ConflictRecord::from_event(&e).unwrap());
    assert!(ConflictRecord::from_event(&event(Action::Upload, "x", "d", "", None)).is_none());

    // Survives a restart.
    let store = ConflictStore::open(&s.data, &[]);
    let list = store.list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].kept_from.as_deref(), Some("ACER"));
    let id = list[0].id.clone();
    assert!(store.get(&id).is_some());
    store.remove(&id);
    assert!(store.list().is_empty());

    // Saved copy removed by retention: the record disappears.
    let store = ConflictStore::open(&s.data, &[]);
    let c = conflict(&s);
    store.add(c.clone());
    fs::remove_file(&c.other_copy).unwrap();
    assert!(store.list().is_empty());
}

#[test]
fn ui_019_conflicts_from_before_this_version_are_found_in_the_activity_log() {
    let s = setup();
    let c = conflict(&s);
    let saved = c.other_copy.display().to_string();
    let lines = [
        serde_json::to_string(&event(Action::Upload, "other.txt", "ACER", "", None)).unwrap(),
        serde_json::to_string(&event(
            Action::Recover,
            "docs/plan.txt",
            "My Mac",
            &format!("older than the copy from ACER; saved to {saved}"),
            None,
        ))
        .unwrap(),
        serde_json::to_string(&event(
            Action::Conflict,
            "docs/plan.txt",
            "ACER",
            "both sides changed",
            None,
        ))
        .unwrap(),
        // A conflict whose saved copy no longer exists is skipped.
        serde_json::to_string(&event(
            Action::Recover,
            "gone.txt",
            "X",
            "saved to /nowhere/gone.txt",
            None,
        ))
        .unwrap(),
        serde_json::to_string(&event(
            Action::Conflict,
            "gone.txt",
            "ACER",
            "both sides changed",
            None,
        ))
        .unwrap(),
    ];
    let found = backfill(lines.iter().map(String::as_str), &[pair(&s.local)]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].pair_id, "p1");
    assert_eq!(found[0].path, "docs/plan.txt");
    assert_eq!(found[0].other_from, "My Mac");
    assert_eq!(found[0].other_copy, c.other_copy);

    // The store does this by itself the first time it opens.
    fs::write(s.data.join("activity.log"), lines.join("\n")).unwrap();
    let store = ConflictStore::open(&s.data, &[pair(&s.local)]);
    assert_eq!(store.list().len(), 1);
}
