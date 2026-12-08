//! Sync engine tests. Test IDs refer to docs/test-catalogue.md.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::time::Duration;

use common::{Env, HOUR, MINUTE};
use gds_core::engine::{Action, SyncError};
use gds_core::names::{Os, LINK_SUFFIX};
use gds_core::remote::{PROP_DEVICE_ID, PROP_DEVICE_NAME, PROP_SYNCED_AT};
use gds_core::testing::{FakeRemote, ROOT};

fn base(r: &FakeRemote) -> i64 {
    r.now_ms()
}

// ---------- 1. Functional ----------

#[tokio::test]
async fn sync_001_first_sync_merges_both_sides() {
    let r = FakeRemote::new();
    let docs = r.add_folder(ROOT, "docs");
    r.web_put(&docs, "a.txt", b"remote a", "Alice");
    let e = Env::new(&r, "ubuntu-pc");
    e.write("b.txt", "local b", base(&r) - HOUR);
    e.write("new/deep/c.txt", "local c", base(&r) - HOUR);

    let res = e.sync().await;
    assert_eq!((res.uploaded, res.downloaded), (2, 1));
    assert_eq!(e.read("docs/a.txt").as_deref(), Some("remote a"));
    assert_eq!(r.text("new/deep/c.txt").as_deref(), Some("local c"));
    assert_eq!(r.text("b.txt").as_deref(), Some("local b"));
    assert!(r.find("new").unwrap().is_folder());
}

#[tokio::test]
async fn sync_002_second_run_is_idempotent() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "r.txt", b"r", "Alice");
    let e = Env::new(&r, "pc");
    e.write("l.txt", "l", base(&r) - HOUR);
    e.sync().await;
    let res = e.sync().await;
    assert_eq!(
        res.uploaded + res.downloaded + res.conflicts + res.recovered + res.trashed_remote,
        0
    );
}

#[tokio::test]
async fn sync_003_local_edit_updates_same_drive_file() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "v1", base(&r) - HOUR);
    e.sync().await;
    let id = r.find("a.txt").unwrap().id;
    e.write("a.txt", "v2", base(&r) + MINUTE);
    let res = e.sync().await;
    assert_eq!(res.uploaded, 1);
    let f = r.find("a.txt").unwrap();
    assert_eq!(f.id, id, "must update, not create a duplicate");
    assert_eq!(r.text("a.txt").as_deref(), Some("v2"));
    assert_eq!(r.file_count(), 1);
}

#[tokio::test]
async fn sync_004_drive_edit_downloads() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "a.txt", b"v1", "Alice");
    let e = Env::new(&r, "pc");
    e.sync().await;
    r.web_put(ROOT, "a.txt", b"v2 from web", "Alice");
    let res = e.sync().await;
    assert_eq!(res.downloaded, 1);
    assert_eq!(e.read("a.txt").as_deref(), Some("v2 from web"));
}

#[tokio::test]
async fn sync_005_touch_without_change_does_not_upload() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "same", base(&r) - HOUR);
    e.sync().await;
    e.write("a.txt", "same", base(&r) + HOUR);
    assert_eq!(e.sync().await.uploaded, 0);
}

#[tokio::test]
async fn sync_006_identical_content_without_state_is_adopted() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "same.txt", b"identical", "Alice");
    let e = Env::new(&r, "pc");
    e.write("same.txt", "identical", base(&r) + HOUR);
    let res = e.sync().await;
    assert_eq!(
        (res.conflicts, res.uploaded, res.downloaded, res.recovered),
        (0, 0, 0, 0)
    );
}

#[tokio::test]
async fn sync_007_conflict_local_newer_wins_drive_version_recovered() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "plan.txt", b"base", "Alice");
    let e = Env::new(&r, "ubuntu-pc");
    e.sync().await;
    r.web_put(ROOT, "plan.txt", b"remote edit", "Alice");
    e.write("plan.txt", "local edit", base(&r) + HOUR);

    let res = e.sync().await;
    assert_eq!((res.conflicts, res.recovered), (1, 1));
    assert_eq!(r.text("plan.txt").as_deref(), Some("local edit"));
    assert_eq!(e.read("plan.txt").as_deref(), Some("local edit"));
    let rec = e.recovery_files();
    assert_eq!(rec.len(), 1, "{rec:?}");
    let (path, content) = rec.iter().next().unwrap();
    assert_eq!(content, "remote edit");
    let prefix = format!("Drive web (Alice)-{}/Shared/plan (synced ", e.today());
    assert!(path.starts_with(&prefix) && path.ends_with(").txt"), "{path}");
}

#[tokio::test]
async fn sync_008_conflict_drive_newer_wins_local_version_recovered() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "laptop");
    e.write("notes/n.md", "base", base(&r) - HOUR);
    e.sync().await;
    e.write("notes/n.md", "local edit", base(&r) - 30 * MINUTE);
    let notes = r.find("notes").unwrap().id;
    r.web_put(&notes, "n.md", b"remote edit", "Bob");

    let res = e.sync().await;
    assert_eq!(res.conflicts, 1);
    assert_eq!(e.read("notes/n.md").as_deref(), Some("remote edit"));
    let prefix = format!("laptop-{}/Shared/notes/n (synced ", e.today());
    assert!(
        e.recovery_files()
            .iter()
            .any(|(p, c)| p.starts_with(&prefix) && c == "local edit"),
        "{:?}",
        e.recovery_files()
    );
}

/// UI-019: each conflict event says where the older version was saved and whose
/// it was, so the user can review it later.
#[tokio::test]
async fn ui_019_conflict_events_point_to_the_saved_older_version() {
    // This computer's edit is newer.
    let r = FakeRemote::new();
    r.web_put(ROOT, "plan.txt", b"base", "Alice");
    let e = Env::new(&r, "ubuntu-pc");
    e.sync().await;
    r.web_put(ROOT, "plan.txt", b"remote edit", "Alice");
    e.write("plan.txt", "local edit", base(&r) + HOUR);
    e.sync().await;
    let ev = e.events();
    let c = ev.iter().find(|x| x.action == Action::Conflict).unwrap();
    let info = c.conflict.as_ref().expect("conflict info");
    assert_eq!(info.pair_id, e.pair.id);
    assert_eq!(c.device.as_deref(), Some("ubuntu-pc"), "kept version's device");
    assert_eq!(info.other_from, "Drive web (Alice)");
    assert_eq!(fs::read_to_string(&info.other_copy).unwrap(), "remote edit");
    assert!(info.other_copy.starts_with(&e.syncer.recovery_root));

    // The Drive edit is newer.
    let r = FakeRemote::new();
    let e = Env::new(&r, "laptop");
    e.write("n.md", "base", base(&r) - HOUR);
    e.sync().await;
    e.write("n.md", "local edit", base(&r) - 30 * MINUTE);
    r.web_put(ROOT, "n.md", b"remote edit", "Bob");
    e.sync().await;
    let ev = e.events();
    let c = ev.iter().find(|x| x.action == Action::Conflict).unwrap();
    let info = c.conflict.as_ref().unwrap();
    assert_eq!(info.other_from, "laptop");
    assert_eq!(fs::read_to_string(&info.other_copy).unwrap(), "local edit");
    // Other events carry no conflict info.
    assert!(ev
        .iter()
        .filter(|x| x.action != Action::Conflict)
        .all(|x| x.conflict.is_none()));
}

#[tokio::test]
async fn sync_009_local_delete_trashes_on_drive() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("x.txt", "x", base(&r) - HOUR);
    e.write("keep.txt", "k", base(&r) - HOUR);
    e.sync().await;
    e.remove("x.txt");
    let res = e.sync().await;
    assert_eq!(res.trashed_remote, 1);
    assert!(r.find("x.txt").is_none());
    assert!(r.find("keep.txt").is_some());
}

#[tokio::test]
async fn sync_010_drive_delete_moves_local_copy_to_recovery() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("y.txt", "keep me safe", base(&r) - HOUR);
    e.sync().await;
    r.trash_path("y.txt");
    let res = e.sync().await;
    assert_eq!(res.recovered, 1);
    assert!(!e.exists("y.txt"));
    assert!(e.recovery_files().values().any(|c| c == "keep me safe"));
}

#[tokio::test]
async fn sync_011_local_delete_but_drive_edit_redownloads() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "z.txt", b"v1", "Alice");
    let e = Env::new(&r, "pc");
    e.sync().await;
    e.remove("z.txt");
    r.web_put(ROOT, "z.txt", b"v2", "Alice");
    e.sync().await;
    assert_eq!(e.read("z.txt").as_deref(), Some("v2"));
    assert!(r.find("z.txt").is_some());
}

#[tokio::test]
async fn sync_012_drive_delete_but_local_edit_reuploads() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("w.txt", "v1", base(&r) - HOUR);
    e.sync().await;
    r.trash_path("w.txt");
    e.write("w.txt", "v2 local", base(&r) + HOUR);
    e.sync().await;
    assert_eq!(r.text("w.txt").as_deref(), Some("v2 local"));
}

#[tokio::test]
async fn sync_013_local_folder_delete_trashes_drive_folder() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("old/a.txt", "a", base(&r) - HOUR);
    e.write("old/deep/b.txt", "b", base(&r) - HOUR);
    e.write("other.txt", "o", base(&r) - HOUR);
    e.sync().await;
    e.remove("old");
    e.sync().await;
    assert!(r.find("old").is_none());
    assert!(r.find("other.txt").is_some());
}

#[tokio::test]
async fn sync_014_drive_folder_delete_removes_empty_local_folder_keeps_new_content() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("gone/a.txt", "a", base(&r) - HOUR);
    e.write("busy/b.txt", "b", base(&r) - HOUR);
    e.sync().await;
    r.trash_path("gone");
    r.trash_path("busy");
    e.write("busy/new.txt", "new local file", base(&r) + HOUR);
    e.sync().await;
    assert!(!e.exists("gone"), "empty folder should be removed");
    assert!(e.exists("busy/new.txt"));
    assert_eq!(
        r.text("busy/new.txt").as_deref(),
        Some("new local file"),
        "folder re-created on Drive"
    );
}

#[tokio::test]
async fn sync_015_empty_files_sync_both_ways() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "remote-empty", b"", "Alice");
    let e = Env::new(&r, "pc");
    e.write("local-empty", "", base(&r) - HOUR);
    e.sync().await;
    assert_eq!(e.read("remote-empty").as_deref(), Some(""));
    assert_eq!(r.content("local-empty").unwrap().len(), 0);
}

#[tokio::test]
async fn sync_016_unicode_names() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "বাংলা ফাইল.txt", b"bn", "Alice");
    let e = Env::new(&r, "pc");
    e.write("café 😀/naïve.md", "fr", base(&r) - HOUR);
    e.sync().await;
    assert_eq!(e.read("বাংলা ফাইল.txt").as_deref(), Some("bn"));
    assert_eq!(r.text("café 😀/naïve.md").as_deref(), Some("fr"));
    assert_eq!(e.sync().await.uploaded, 0);
}

#[tokio::test]
async fn sync_017_ignored_files_never_upload() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    for name in [
        "desktop.ini",
        "Thumbs.db",
        ".DS_Store",
        "~$report.docx",
        ".~lock.sheet.ods#",
        "x.gdsync-part",
    ] {
        e.write(name, "junk", base(&r) - HOUR);
    }
    e.write("real.txt", "real", base(&r) - HOUR);
    let res = e.sync().await;
    assert_eq!(res.uploaded, 1);
    assert_eq!(r.file_count(), 1);
}

#[tokio::test]
async fn sync_018_019_google_docs_become_link_files_and_are_removed() {
    let r = FakeRemote::new();
    let doc = r.put_native(
        ROOT,
        "Budget",
        "application/vnd.google-apps.spreadsheet",
        "https://docs.google.com/x",
    );
    let e = Env::new(&r, "pc");
    let res = e.sync().await;
    let link = e.read(&format!("Budget{LINK_SUFFIX}")).expect("link file");
    assert!(link.contains("https://docs.google.com/x"));
    assert_eq!(res.uploaded, 0);
    assert_eq!(e.sync().await.uploaded, 0, "link files must never upload");
    r.trash_path("Budget");
    let _ = doc;
    e.sync().await;
    assert!(!e.exists(&format!("Budget{LINK_SUFFIX}")));
}

#[tokio::test]
async fn sync_020_shortcuts_are_skipped() {
    let r = FakeRemote::new();
    r.put_shortcut(ROOT, "Shortcut to elsewhere");
    let e = Env::new(&r, "pc");
    e.sync().await;
    assert!(!e.exists("Shortcut to elsewhere"));
}

#[tokio::test]
async fn sync_021_duplicate_drive_names_keep_newest_and_report() {
    let r = FakeRemote::new();
    r.put_duplicate(ROOT, "dup.txt", b"older");
    r.put_duplicate(ROOT, "dup.txt", b"newer");
    let e = Env::new(&r, "pc");
    let res = e.sync().await;
    assert_eq!(e.read("dup.txt").as_deref(), Some("newer"));
    assert!(res.skipped >= 1);
    assert!(e
        .events()
        .iter()
        .any(|ev| ev.action == Action::Warn && ev.path == "dup.txt"));
}

#[tokio::test]
async fn sync_035_identical_duplicates_are_synced_once_without_warnings() {
    let r = FakeRemote::new();
    // Two devices uploaded the same new file at the same moment.
    let first = r.put_duplicate_from_device(ROOT, "same.png", b"pixels", "dev-a");
    let extra = r.put_duplicate_from_device(ROOT, "same.png", b"pixels", "dev-b");
    // Someone else's identical copies are left alone.
    let theirs1 = r.put_duplicate(ROOT, "shared.png", b"pix");
    let theirs2 = r.put_duplicate(ROOT, "shared.png", b"pix");
    let e = Env::new(&r, "pc");
    let res = e.sync().await;
    assert_eq!(res.errors, 0);
    assert_eq!(e.read("same.png").as_deref(), Some("pixels"));
    assert_eq!(e.read("shared.png").as_deref(), Some("pix"));
    assert!(
        !e.events().iter().any(|ev| ev.action == Action::Warn),
        "identical copies are not a problem"
    );
    // Exactly one of GD Sync's own copies went to the Drive trash; the other stays.
    assert_ne!(r.is_trashed(&first), r.is_trashed(&extra));
    assert!(e
        .events()
        .iter()
        .any(|ev| ev.action == Action::Trash && ev.path == "same.png"));
    assert!(!r.is_trashed(&theirs1) && !r.is_trashed(&theirs2));

    // Later runs are quiet and keep the same copy.
    let res = e.sync().await;
    assert_eq!(res.errors + res.skipped, 0);
    assert_eq!(e.read("same.png").as_deref(), Some("pixels"));
}

#[tokio::test]
async fn sync_036_drive_names_this_computer_cannot_store_are_skipped_quietly() {
    let r = FakeRemote::new();
    let folder = r.add_folder(ROOT, "POV");
    r.web_put(&folder, "Icon\r", b"icon", "Mac");
    r.web_put(&folder, "._Icon", b"fork", "Mac");
    r.web_put(&folder, "real.txt", b"ok", "Mac");
    let e = Env::new(&r, "pc");
    let res = e.sync().await;
    assert_eq!(res.errors, 0);
    assert_eq!(e.read("POV/real.txt").as_deref(), Some("ok"));
    assert!(!e.exists("POV/._Icon"));
    assert!(!e.events().iter().any(|ev| ev.action == Action::Error));
}

/// PAIR-012: after a pair is pointed at another local folder, old sync state (even
/// one a still-running sync wrote back) is not used, so nothing reads as deleted.
#[tokio::test]
async fn pair_012_state_from_another_local_folder_is_not_used() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    e.write("a.txt", "a", base(&r) - HOUR);
    e.write("dir/c.txt", "c", base(&r) - HOUR);
    e.sync().await;
    assert!(r.find("a.txt").is_some());

    // Same pair, new local folder that only has b.txt; the old state file is still there.
    let new_root = e.dir.path().join("elsewhere");
    fs::create_dir_all(&new_root).unwrap();
    e.pair.local_path = new_root;
    e.write("b.txt", "b", base(&r) - HOUR);
    let res = e.sync().await;
    assert_eq!(res.trashed_remote, 0, "nothing may be trashed on Drive");
    assert!(r.find("a.txt").is_some() && r.find("dir/c.txt").is_some());
    assert_eq!(
        e.read("a.txt").as_deref(),
        Some("a"),
        "merged into the new folder"
    );
    assert_eq!(e.read("dir/c.txt").as_deref(), Some("c"));
    assert!(r.find("b.txt").is_some());
}

#[tokio::test]
async fn sync_022_file_vs_folder_mismatch_is_skipped_not_deleted() {
    let r = FakeRemote::new();
    r.add_folder(ROOT, "thing");
    let e = Env::new(&r, "pc");
    e.write("thing", "i am a file", base(&r) - HOUR);
    let res = e.sync().await;
    assert!(res.skipped >= 1);
    assert_eq!(e.read("thing").as_deref(), Some("i am a file"));
    assert!(r.find("thing").unwrap().is_folder());
}

#[tokio::test]
async fn sync_023_file_still_being_written_waits_for_settle_time() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    e.syncer.settle = Duration::from_secs(3);
    e.write("busy.log", "partial", common::CLOCK_START_MS); // modified "now"
    assert_eq!(e.sync().await.uploaded, 0);
    e.clock.advance(Duration::from_secs(5));
    assert_eq!(e.sync().await.uploaded, 1);
}

#[tokio::test]
async fn sync_024_local_file_created_before_download_is_not_overwritten() {
    // The engine re-checks the destination right before writing (SEC-021 TOCTOU).
    // Simulated by a local file that appears with no saved state and different content:
    // that is a conflict, and the newest wins; nothing is silently overwritten.
    let r = FakeRemote::new();
    r.web_put(ROOT, "race.txt", b"from drive", "Alice");
    let e = Env::new(&r, "pc");
    e.write("race.txt", "made locally, newer", base(&r) + HOUR);
    let res = e.sync().await;
    assert_eq!(res.conflicts, 1);
    assert_eq!(e.read("race.txt").as_deref(), Some("made locally, newer"));
    assert!(e.recovery_files().values().any(|c| c == "from drive"));
}

#[tokio::test]
async fn sync_025_two_devices_converge_and_attribute_devices() {
    let r = FakeRemote::new();
    let a = Env::new(&r, "ubuntu-pc");
    let b = Env::new(&r, "windows-pc");
    a.write("report.txt", "from ubuntu", base(&r) - HOUR);
    a.sync().await;
    b.sync().await;
    assert_eq!(b.read("report.txt").as_deref(), Some("from ubuntu"));
    // DEV-002: B logs the download as coming from A.
    assert!(b
        .events()
        .iter()
        .any(|ev| ev.action == Action::Download && ev.device.as_deref() == Some("ubuntu-pc")));

    b.write("report.txt", "edited on windows", base(&r) + HOUR);
    b.sync().await;
    let res = a.sync().await;
    assert_eq!(a.read("report.txt").as_deref(), Some("edited on windows"));
    // DEV-003
    assert_eq!(res.devices.first().map(|d| d.name.as_str()), Some("windows-pc"));
}

#[tokio::test]
async fn sync_027_deep_and_wide_trees() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    let deep = (0..10).map(|i| format!("d{i}")).collect::<Vec<_>>().join("/");
    e.write(&format!("{deep}/leaf.txt"), "leaf", base(&r) - HOUR);
    for i in 0..2000 {
        e.write(&format!("wide/f{i:04}.txt"), &format!("{i}"), base(&r) - HOUR);
    }
    let started = std::time::Instant::now();
    let res = e.sync().await;
    assert_eq!(res.uploaded, 2001);
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "PERF-003: took {:?}",
        started.elapsed()
    );
    assert_eq!(e.sync().await.uploaded, 0);
    assert_eq!(r.text(&format!("{deep}/leaf.txt")).as_deref(), Some("leaf"));
}

#[tokio::test]
async fn sync_028_shared_folder_owned_by_someone_else() {
    // Root owned by someone else but editable: everything works the same.
    let r = FakeRemote::new();
    r.web_put(ROOT, "theirs.txt", b"from owner", "Owner");
    let e = Env::new(&r, "pc");
    e.write("mine.txt", "from me", base(&r) - HOUR);
    e.sync().await;
    assert_eq!(e.read("theirs.txt").as_deref(), Some("from owner"));
    assert_eq!(r.text("mine.txt").as_deref(), Some("from me"));
}

#[tokio::test]
async fn sync_029_local_changed_detection() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "a", base(&r) - HOUR);
    assert!(e.syncer.local_changed(&e.pair), "never synced");
    e.sync().await;
    assert!(!e.syncer.local_changed(&e.pair));
    e.write("b.txt", "b", base(&r) - HOUR);
    assert!(e.syncer.local_changed(&e.pair), "add");
    e.sync().await;
    e.write("a.txt", "a2!", base(&r));
    assert!(e.syncer.local_changed(&e.pair), "edit");
    e.sync().await;
    e.remove("b.txt");
    assert!(e.syncer.local_changed(&e.pair), "delete");
}

#[tokio::test]
async fn sync_030_upload_checksum_mismatch_is_retried() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("u.txt", "data", base(&r) - HOUR);
    r.wrong_upload_md5(true);
    let res = e.try_sync().await.unwrap();
    assert_eq!(res.errors, 1);
    r.clear_failures();
    let res = e.sync().await;
    assert_eq!(res.uploaded, 1, "retried on the next run");
}

#[tokio::test]
async fn sync_031_download_checksum_mismatch_keeps_old_file() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "d.txt", b"v1", "Alice");
    let e = Env::new(&r, "pc");
    e.sync().await;
    r.web_put(ROOT, "d.txt", b"v2", "Alice");
    r.corrupt_downloads(true);
    let res = e.try_sync().await.unwrap();
    assert_eq!(res.errors, 1);
    assert_eq!(e.read("d.txt").as_deref(), Some("v1"));
    assert!(!e.exists("d.txt.gdsync-part"), "temp file cleaned up");
    r.clear_failures();
    e.sync().await;
    assert_eq!(e.read("d.txt").as_deref(), Some("v2"));
}

// ---------- 2. Safety ----------

async fn six_files(e: &Env, r: &FakeRemote) {
    for i in 0..6 {
        e.write(&format!("f{i}.txt"), "x", base(r) - HOUR);
    }
    e.sync().await;
}

#[tokio::test]
async fn safe_001_local_folder_emptied_stops() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    six_files(&e, &r).await;
    fs::remove_dir_all(&e.pair.local_path).unwrap();
    fs::create_dir_all(&e.pair.local_path).unwrap();
    assert!(matches!(e.try_sync().await, Err(SyncError::SafetyStop(_))));
    assert_eq!(r.file_count(), 6, "nothing trashed");
}

#[tokio::test]
async fn safe_002_drive_folder_emptied_stops() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    six_files(&e, &r).await;
    for i in 0..6 {
        r.trash_path(&format!("f{i}.txt"));
    }
    assert!(matches!(e.try_sync().await, Err(SyncError::SafetyStop(_))));
    assert!(e.exists("f0.txt"), "nothing removed locally");
    assert!(e.recovery_files().is_empty());
}

#[tokio::test]
async fn safe_003_local_root_missing_stops() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    six_files(&e, &r).await;
    fs::remove_dir_all(&e.pair.local_path).unwrap();
    assert!(matches!(e.try_sync().await, Err(SyncError::LocalMissing(_))));
    assert!(!e.pair.local_path.exists(), "must not silently re-create");
    assert_eq!(r.file_count(), 6, "nothing deleted on Drive");
}

#[tokio::test]
async fn safe_004_listing_failure_aborts_before_any_delete() {
    let r = FakeRemote::new();
    let sub = r.add_folder(ROOT, "sub");
    r.web_put(&sub, "a.txt", b"a", "Alice");
    let e = Env::new(&r, "pc");
    e.write("local.txt", "l", base(&r) - HOUR);
    e.sync().await;
    r.fail_listing(&sub);
    assert!(matches!(e.try_sync().await, Err(SyncError::Remote(_))));
    assert!(e.exists("sub/a.txt"));
    assert!(e.recovery_files().is_empty());
}

#[tokio::test]
async fn safe_005_crash_mid_run_then_resume_converges() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    for i in 0..40 {
        e.write(&format!("batch/f{i:02}.txt"), &format!("{i}"), base(&r) - HOUR);
    }
    r.fail_after(15);
    let _ = e.try_sync().await; // partial run (errors expected)
    r.clear_failures();
    e.sync().await;
    assert_eq!(r.file_count(), 40, "no duplicates and nothing missing");
    for i in 0..40 {
        assert_eq!(r.text(&format!("batch/f{i:02}.txt")), Some(format!("{i}")));
    }
    assert_eq!(e.sync().await.uploaded, 0);
}

#[tokio::test]
async fn safe_009_lost_edit_access_stops() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.sync().await;
    r.set_root_edit_access(false);
    assert!(matches!(e.try_sync().await, Err(SyncError::NoEditAccess)));
}

#[tokio::test]
async fn safe_010_trashed_drive_folder_stops() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "a", base(&r) - HOUR);
    e.sync().await;
    r.trash_root();
    assert!(matches!(e.try_sync().await, Err(SyncError::RemoteMissing)));
    assert!(e.exists("a.txt"));
}

#[cfg(unix)]
#[tokio::test]
async fn safe_011_write_error_keeps_original_and_reports() {
    use std::os::unix::fs::PermissionsExt;
    let r = FakeRemote::new();
    let sub = r.add_folder(ROOT, "ro");
    r.web_put(&sub, "a.txt", b"v1", "Alice");
    let e = Env::new(&r, "pc");
    e.sync().await;
    r.web_put(&sub, "a.txt", b"v2", "Alice");
    let dir = e.local("ro");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let res = e.try_sync().await.unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if res.errors == 0 {
        return; // running as root: permissions are not enforced
    }
    assert_eq!(e.read("ro/a.txt").as_deref(), Some("v1"));
}

// ---------- Recovery and devices ----------

#[tokio::test]
async fn rec_002_003_origin_device_and_sync_time_in_recovery_name() {
    let r = FakeRemote::new();
    let a = Env::new(&r, "ubuntu-pc");
    let b = Env::new(&r, "windows-pc");
    a.write("s.txt", "base", base(&r) - HOUR);
    a.sync().await;
    b.sync().await;
    // A edits and syncs; B edits later (newer) without syncing first.
    a.write("s.txt", "ubuntu version", base(&r) + MINUTE);
    a.sync().await;
    let synced_at = r.find("s.txt").unwrap().properties[PROP_SYNCED_AT].clone();
    b.write("s.txt", "windows version", base(&r) + HOUR);
    b.sync().await;
    let rec = b.recovery_files();
    let (path, content) = rec.iter().next().expect("ubuntu version saved");
    assert_eq!(content, "ubuntu version");
    assert!(path.starts_with(&format!("ubuntu-pc-{}/", b.today())), "{path}");
    // the stamp is derived from the gds_at property (local time, YYYY-MM-DD HH-MM-SS)
    let t: chrono::DateTime<chrono::Local> = chrono::DateTime::parse_from_rfc3339(&synced_at)
        .unwrap()
        .with_timezone(&chrono::Local);
    assert!(
        path.contains(&t.format("(synced %Y-%m-%d %H-%M-%S)").to_string()),
        "{path}"
    );
}

#[tokio::test]
async fn rec_009_recovery_folder_inside_mirror_is_never_uploaded() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    e.syncer.recovery_root = e.pair.local_path.join("Recovery");
    e.write("a.txt", "base", base(&r) - HOUR);
    e.sync().await;
    r.trash_path("a.txt");
    e.sync().await; // a.txt moves into <mirror>/Recovery/...
    e.sync().await;
    assert!(r.find("Recovery").is_none());
}

#[tokio::test]
async fn dev_001_uploads_and_folders_carry_device_properties() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "ubuntu-pc");
    e.write("dir/f.txt", "x", base(&r) - HOUR);
    e.sync().await;
    for path in ["dir", "dir/f.txt"] {
        let p = r.find(path).unwrap().properties;
        assert_eq!(
            p.get(PROP_DEVICE_NAME).map(String::as_str),
            Some("ubuntu-pc"),
            "{path}"
        );
        assert_eq!(
            p.get(PROP_DEVICE_ID).map(String::as_str),
            Some("ubuntu-pc-id"),
            "{path}"
        );
        assert!(
            chrono::DateTime::parse_from_rfc3339(&p[PROP_SYNCED_AT]).is_ok(),
            "{path}"
        );
    }
}

#[tokio::test]
async fn dev_004_long_multibyte_device_name_is_truncated_safely() {
    let r = FakeRemote::new();
    let name = "ল্যাপটপ".repeat(20); // multi-byte, well over the limit
    let e = Env::new(&r, &name);
    e.write("a.txt", "a", base(&r) - HOUR);
    e.sync().await;
    let stored = r.find("a.txt").unwrap().properties[PROP_DEVICE_NAME].clone();
    assert!(
        PROP_DEVICE_NAME.len() + stored.len() <= 124,
        "Drive limit is 124 bytes per property"
    );
    assert!(name.starts_with(&stored));
}

// ---------- Names, paths, security ----------

#[tokio::test]
async fn name_007_invalid_drive_names_skipped_on_windows_rules() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "a:b.txt", b"x", "Alice");
    r.web_put(ROOT, "CON.txt", b"x", "Alice");
    r.web_put(ROOT, "fine.txt", b"x", "Alice");
    let e = Env::with_os(&r, "pc", Os::Windows);
    let res = e.sync().await;
    assert_eq!(res.downloaded, 1);
    assert!(res.skipped >= 2);
}

#[tokio::test]
async fn sec_006_traversal_names_from_drive_are_rejected() {
    let r = FakeRemote::new();
    for evil in ["..", ".", "../escape.txt", "a/b.txt", "..\\win.txt"] {
        r.put_duplicate(ROOT, evil, b"evil");
    }
    let e = Env::new(&r, "pc");
    e.sync().await;
    let parent = e.pair.local_path.parent().unwrap();
    assert!(!parent.join("escape.txt").exists());
    assert!(!parent.join("win.txt").exists());
    assert!(!e.exists("a/b.txt"));
}

#[tokio::test]
async fn sec_008_link_file_escapes_html() {
    let r = FakeRemote::new();
    r.put_native(
        ROOT,
        "<b onmouseover=x>",
        "application/vnd.google-apps.document",
        "https://e.com/\"><script>",
    );
    let e = Env::new(&r, "pc");
    e.sync().await;
    let html = e.read(&format!("<b onmouseover=x>{LINK_SUFFIX}"));
    // On Windows that name is invalid and skipped; on Linux check escaping.
    if let Some(html) = html {
        assert!(!html.contains("<script>") && !html.contains("<b "), "{html}");
        assert!(html.contains("&lt;script&gt;") && html.contains("&lt;b onmouseover=x&gt;"));
    }
}

#[tokio::test]
async fn sec_022_huge_names_and_many_entries_do_not_panic() {
    let r = FakeRemote::new();
    r.web_put(ROOT, &"n".repeat(300), b"x", "Alice"); // > 255 bytes: skipped
    for i in 0..500 {
        r.web_put(ROOT, &format!("bulk{i}"), b"b", "Alice");
    }
    let e = Env::new(&r, "pc");
    let res = e.sync().await;
    assert_eq!(res.downloaded, 500);
    assert!(res.skipped >= 1);
}

#[cfg(unix)]
#[tokio::test]
async fn name_008_symlinks_are_not_followed() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    let outside = e.dir.path().join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("secret.txt"), "do not upload").unwrap();
    fs::create_dir_all(&e.pair.local_path).unwrap();
    std::os::unix::fs::symlink(&outside, e.local("link")).unwrap();
    e.sync().await;
    assert!(r.find("link").is_none());
    assert_eq!(r.file_count(), 0);
}

#[tokio::test]
async fn perf_002_unchanged_files_are_not_rehashed_or_relisted_needlessly() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "a", base(&r) - HOUR);
    e.sync().await;
    let ops = r.op_count();
    e.sync().await;
    // A clean re-run lists folders and reads the root, but never uploads or downloads.
    assert!(r.op_count() - ops <= 3, "ops used: {}", r.op_count() - ops);
}

// ---------- SYNC-032..034: a folder that already matches Drive (e.g. an external disk moved to another PC) ----------

/// Device B mirrors the very same local folder (same disk) that device A already synced.
fn same_disk(a: &Env, r: &FakeRemote, device: &str) -> Env {
    let mut b = Env::new(r, device);
    b.pair.local_path = a.pair.local_path.clone();
    b
}

#[tokio::test]
async fn sync_032_identical_folder_on_second_pc_transfers_nothing() {
    let r = FakeRemote::new();
    let a = Env::new(&r, "windows-pc");
    for i in 0..20 {
        a.write(
            &format!("project/f{i}.txt"),
            &format!("content {i}"),
            base(&r) - HOUR,
        );
    }
    a.sync().await;
    let ops_before = r.op_count();

    let b = same_disk(&a, &r, "ubuntu-pc");
    let res = b.sync().await;
    assert_eq!(
        (res.uploaded, res.downloaded, res.conflicts, res.recovered),
        (0, 0, 0, 0),
        "{res:?}"
    );
    assert_eq!(res.identical, 20);
    assert!(b.recovery_files().is_empty());
    // Only listing calls were made: no uploads or downloads.
    assert!(
        r.op_count() - ops_before <= 4,
        "ops: {}",
        r.op_count() - ops_before
    );
    assert_eq!(b.sync().await.identical, 0, "matched files are remembered");
}

#[tokio::test]
async fn sync_033_identical_bytes_with_different_dates_are_not_transferred() {
    // Byte-for-byte equal wins over timestamps (FAT/exFAT disks and other OSes shift times).
    let r = FakeRemote::new();
    r.web_put(ROOT, "photo.jpg", b"same bytes", "Alice");
    let e = Env::new(&r, "ubuntu-pc");
    e.write("photo.jpg", "same bytes", base(&r) + 5 * HOUR);
    let res = e.sync().await;
    assert_eq!(
        (res.uploaded, res.downloaded, res.conflicts, res.identical),
        (0, 0, 0, 1)
    );
}

#[tokio::test]
async fn sync_034_only_real_differences_move_after_reattaching_a_disk() {
    let r = FakeRemote::new();
    let a = Env::new(&r, "windows-pc");
    for name in ["same.txt", "cloud-newer.txt", "disk-newer.txt"] {
        a.write(name, "v1", base(&r) - HOUR);
    }
    a.sync().await;
    // While the disk is unplugged: someone edits one file on Drive...
    r.web_put(ROOT, "cloud-newer.txt", b"v2 from drive", "Alice");
    // ...and one file on the disk was edited after the last sync (newer than Drive's copy).
    a.write("disk-newer.txt", "v2 on disk", base(&r) + HOUR);
    let b = same_disk(&a, &r, "ubuntu-pc");
    let res = b.sync().await;
    assert_eq!(res.identical, 1, "same.txt matched without transfer");
    assert_eq!(res.downloaded, 1);
    assert_eq!(res.uploaded, 1);
    assert_eq!(b.read("cloud-newer.txt").as_deref(), Some("v2 from drive"));
    assert_eq!(r.text("disk-newer.txt").as_deref(), Some("v2 on disk"));
}
