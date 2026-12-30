//! Saved Drive tree kept current from Drive's change log (SCALE-001..006).
//! Test IDs refer to docs/test-catalogue.md.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use common::Env;
use gds_core::engine::Syncer;
use gds_core::remote::{Change, RemoteFile, FOLDER_MIME};
use gds_core::remote_index::{Applied, Indexed, RemoteIndex};
use gds_core::testing::{FakeRemote, ROOT};

type Index = Arc<Mutex<RemoteIndex>>;

/// The test's syncer, with Drive reached through the saved tree.
fn indexed(env: &Env, idx: &Index) -> Syncer<Indexed<FakeRemote>> {
    Syncer {
        remote: Indexed::new(env.remote.clone(), Arc::clone(idx)),
        device_id: env.syncer.device_id.clone(),
        device_name: env.syncer.device_name.clone(),
        recovery_root: env.syncer.recovery_root.clone(),
        state_dir: env.syncer.state_dir.clone(),
        settle: env.syncer.settle,
        os: env.syncer.os,
        clock: Arc::clone(&env.syncer.clock),
        log: Arc::clone(&env.syncer.log),
        limits: env.syncer.limits,
        progress: None,
        live_excludes: None,
    }
}

/// A new saved tree, starting at the change log's current position.
fn start(drive: &FakeRemote) -> Index {
    let mut i = RemoteIndex::new();
    i.token = Some(drive.start_token());
    Arc::new(Mutex::new(i))
}

/// One poll of the change log, as the app does every minute.
fn poll(drive: &FakeRemote, idx: &Index) -> Applied {
    let tok = idx.lock().unwrap().token.clone().unwrap();
    let (changes, next) = drive.changes_since(&tok);
    let mut g = idx.lock().unwrap();
    let roots: HashSet<&str> = [ROOT].into_iter().collect();
    let a = g.apply(&changes, &roots);
    g.token = Some(next);
    a
}

async fn sync(s: &Syncer<Indexed<FakeRemote>>, env: &Env) {
    let r = s.sync_pair(&env.pair).await.unwrap();
    assert_eq!(r.errors, 0, "{:#?}", env.events());
}

/// Drive: Work/ (a.txt), Work/Deep/ (b.txt), Work/Deep/Deeper/ (c.txt).
fn tree(drive: &FakeRemote) -> (String, String, String) {
    let work = drive.add_folder(ROOT, "Work");
    let deep = drive.add_folder(&work, "Deep");
    let deeper = drive.add_folder(&deep, "Deeper");
    drive.web_put(&work, "a.txt", b"a", "Bob");
    drive.web_put(&deep, "b.txt", b"b", "Bob");
    drive.web_put(&deeper, "c.txt", b"c", "Bob");
    (work, deep, deeper)
}

#[tokio::test]
async fn scale_001_folders_are_listed_once_then_kept_current_from_the_change_log() {
    let drive = FakeRemote::new();
    let (work, deep, _) = tree(&drive);
    let env = Env::new(&drive, "pc");
    let idx = start(&drive);
    let s = indexed(&env, &idx);

    sync(&s, &env).await;
    assert_eq!(env.read("Work/Deep/Deeper/c.txt").as_deref(), Some("c"));
    let listed = drive.list_calls();
    assert_eq!(listed, 4, "the root and three folders, once each");

    // Nothing changed: a sync costs no listing at all.
    assert!(poll(&drive, &idx).roots.is_empty());
    sync(&s, &env).await;
    assert_eq!(drive.list_calls(), listed);

    // Changes on the web arrive through the change log with their details: a new
    // file, a renamed file and a trashed file need no listing either.
    drive.web_put(&deep, "new.txt", b"new", "Bob");
    let a = drive.find("Work/a.txt").unwrap();
    drive.move_item(&a.id, &work, "renamed.txt");
    drive.trash_path("Work/Deep/b.txt");
    let applied = poll(&drive, &idx);
    assert_eq!(applied.roots, [ROOT.to_string()].into_iter().collect());
    sync(&s, &env).await;
    assert_eq!(drive.list_calls(), listed);
    assert_eq!(env.read("Work/Deep/new.txt").as_deref(), Some("new"));
    assert_eq!(env.read("Work/renamed.txt").as_deref(), Some("a"));
    assert!(!env.exists("Work/a.txt"));
    assert!(!env.exists("Work/Deep/b.txt"));

    // A folder made on the web is listed once, and only it.
    let fresh = drive.add_folder(&work, "Fresh");
    drive.web_put(&fresh, "f.txt", b"f", "Bob");
    poll(&drive, &idx);
    sync(&s, &env).await;
    assert_eq!(env.read("Work/Fresh/f.txt").as_deref(), Some("f"));
    assert_eq!(drive.list_calls(), listed + 1);
}

#[tokio::test]
async fn scale_002_gd_syncs_own_uploads_are_known_at_once_and_wake_nothing() {
    let drive = FakeRemote::new();
    let env = Env::new(&drive, "pc");
    let idx = start(&drive);
    let s = indexed(&env, &idx);
    sync(&s, &env).await;

    env.write("up/one.txt", "1", 0);
    env.write("up/two.txt", "2", 0);
    env.write("three.txt", "3", 0);
    sync(&s, &env).await;
    assert_eq!(drive.text("up/one.txt").as_deref(), Some("1"));
    let files = drive.file_count();
    let ops = drive.op_count();

    // A local check finds nothing new before the change log is read: the uploads
    // are already in the saved tree, so nothing is downloaded, re-uploaded or deleted.
    sync(&s, &env).await;
    assert_eq!(drive.file_count(), files);
    assert!(env.exists("up/one.txt") && env.exists("three.txt"));

    // When the change log reports the uploads, they are recognised as GD Sync's own.
    let applied = poll(&drive, &idx);
    assert!(applied.roots.is_empty(), "{applied:?}");
    assert!(applied.unchanged >= 4, "{applied:?}");
    sync(&s, &env).await;
    assert_eq!(drive.file_count(), files);
    assert!(drive.op_count() - ops <= 4, "only the root check per run");
}

#[tokio::test]
async fn scale_003_changes_elsewhere_in_drive_are_ignored() {
    let drive = FakeRemote::new();
    let env = Env::new(&drive, "pc");
    let idx = start(&drive);
    let s = indexed(&env, &idx);
    sync(&s, &env).await;

    let other = drive.add_folder("someone-elses-folder", "Holiday");
    drive.web_put(&other, "photo.jpg", b"jpg", "Bob");
    let applied = poll(&drive, &idx);
    assert!(applied.roots.is_empty());
    assert_eq!(applied.elsewhere, 2);
    assert!(idx.lock().unwrap().get(&other).is_none());
}

#[tokio::test]
async fn scale_004_folders_moved_out_and_back_in() {
    let drive = FakeRemote::new();
    let (work, deep, _) = tree(&drive);
    let env = Env::new(&drive, "pc");
    let idx = start(&drive);
    let s = indexed(&env, &idx);
    sync(&s, &env).await;
    let listed = drive.list_calls();

    // Moved out of the mirrored folder on the web: gone here too.
    drive.move_item(&deep, "outside", "Deep");
    assert_eq!(poll(&drive, &idx).roots.len(), 1);
    assert!(idx.lock().unwrap().get(&deep).is_none());
    sync(&s, &env).await;
    assert!(!env.exists("Work/Deep"));

    // Moved back in: its contents are listed again, since they were forgotten.
    drive.move_item(&deep, &work, "Deep");
    poll(&drive, &idx);
    sync(&s, &env).await;
    assert_eq!(env.read("Work/Deep/Deeper/c.txt").as_deref(), Some("c"));
    assert_eq!(drive.list_calls(), listed + 2, "Deep and Deeper");

    // A trashed folder takes everything inside with it.
    drive.trash_path("Work/Deep");
    poll(&drive, &idx);
    assert!(idx.lock().unwrap().get(&deep).is_none());
    sync(&s, &env).await;
    assert!(!env.exists("Work/Deep"));
    assert_eq!(env.read("Work/a.txt").as_deref(), Some("a"));
}

#[tokio::test]
async fn scale_005_the_saved_tree_survives_a_restart() {
    let drive = FakeRemote::new();
    tree(&drive);
    let env = Env::new(&drive, "pc");
    let idx = start(&drive);
    sync(&indexed(&env, &idx), &env).await;
    let path = env.dir.path().join("remote-index.json");
    idx.lock().unwrap().save(&path).unwrap();
    assert!(!idx.lock().unwrap().is_dirty());

    let back = RemoteIndex::load(&path);
    let g = idx.lock().unwrap();
    assert_eq!(back.token, g.token);
    assert_eq!(back.len(), g.len());
    assert!(back.is_complete(ROOT));
    let names = |i: &RemoteIndex| {
        let mut v: Vec<String> = i.children(ROOT).unwrap().into_iter().map(|f| f.name).collect();
        v.sort();
        v
    };
    assert_eq!(names(&back), names(&g));
    drop(g);

    // After a restart a sync needs no listing.
    let listed = drive.list_calls();
    let idx2 = Arc::new(Mutex::new(back));
    sync(&indexed(&env, &idx2), &env).await;
    assert_eq!(drive.list_calls(), listed);

    // A damaged or missing file means listing again, never a wrong tree.
    std::fs::write(&path, b"{not json").unwrap();
    assert!(RemoteIndex::load(&path).is_empty());
    assert!(RemoteIndex::load(&env.dir.path().join("nope.json"))
        .token
        .is_none());
}

#[test]
fn scale_006_apply_rules() {
    let roots: HashSet<&str> = ["R"].into_iter().collect();
    let file = |id: &str, parent: &str, name: &str, md5: &str| RemoteFile {
        id: id.into(),
        name: name.into(),
        parents: vec![parent.into()],
        md5: Some(md5.into()),
        ..RemoteFile::default()
    };
    let folder = |id: &str, parent: &str| RemoteFile {
        mime_type: FOLDER_MIME.into(),
        ..file(id, parent, id, "")
    };
    let upd = |f: RemoteFile| Change {
        file_id: f.id.clone(),
        removed: false,
        file: Some(f),
    };
    let mut i = RemoteIndex::new();
    i.set_children("R", &[folder("F", "R"), file("x", "R", "x.txt", "1")]);
    i.set_children("F", &[file("y", "F", "y.txt", "2")]);
    assert_eq!(i.root_of("y", &roots).as_deref(), Some("R"));

    // Same details: nothing to do. New details: the root is woken.
    let a = i.apply(&[upd(file("x", "R", "x.txt", "1"))], &roots);
    assert_eq!((a.unchanged, a.roots.len()), (1, 0));
    let a = i.apply(&[upd(file("x", "R", "x.txt", "9"))], &roots);
    assert_eq!(a.roots.len(), 1);
    assert_eq!(i.get("x").unwrap().md5.as_deref(), Some("9"));

    // Removed for good (or access lost) and trashed both forget the item.
    let a = i.apply(
        &[Change {
            file_id: "x".into(),
            removed: true,
            file: None,
        }],
        &roots,
    );
    assert_eq!(a.roots.len(), 1);
    assert!(i.get("x").is_none());
    let mut trashed = folder("F", "R");
    trashed.trashed = true;
    i.apply(&[upd(trashed)], &roots);
    assert!(
        i.get("F").is_none() && i.get("y").is_none(),
        "the folder and its contents"
    );
    assert_eq!(i.children("R").unwrap().len(), 0);

    // Removing something never known is about another part of Drive.
    let a = i.apply(
        &[Change {
            file_id: "zzz".into(),
            removed: true,
            file: None,
        }],
        &roots,
    );
    assert_eq!((a.elsewhere, a.roots.len()), (1, 0));

    // A rename of the mirrored folder itself wakes it.
    let a = i.apply(&[upd(folder("R", "MyDrive"))], &roots);
    assert_eq!(a.roots.len(), 1);

    // clear() forgets everything, keeping the change-log position.
    i.token = Some("7".into());
    i.clear();
    assert!(i.is_empty() && i.children("R").is_none());
    assert_eq!(i.token.as_deref(), Some("7"));
}

#[test]
fn apply_with_empty_roots_never_deletes_cached_items_or_ambiguous_changes() {
    let mut i = RemoteIndex::new();
    let f = RemoteFile {
        id: "x".into(),
        name: "x.txt".into(),
        parents: vec!["R".into()],
        md5: Some("1".into()),
        ..RemoteFile::default()
    };
    i.set_children("R", std::slice::from_ref(&f));
    let empty: HashSet<&str> = HashSet::new();
    let a = i.apply(
        &[Change {
            file_id: "x".into(),
            removed: true,
            file: None,
        }],
        &empty,
    );
    assert_eq!((a.elsewhere, a.roots.len()), (1, 0));
    assert!(i.get("x").is_some(), "empty roots must not delete cached items");

    let mut trashed = f.clone();
    trashed.trashed = true;
    i.apply(
        &[Change {
            file_id: "x".into(),
            removed: false,
            file: Some(trashed),
        }],
        &empty,
    );
    assert!(i.get("x").is_some(), "empty roots must not drop trashed items");

    // Non-removed change with no file metadata must not be treated as a deletion.
    let roots: HashSet<&str> = ["R"].into_iter().collect();
    let a = i.apply(
        &[Change {
            file_id: "x".into(),
            removed: false,
            file: None,
        }],
        &roots,
    );
    assert_eq!((a.elsewhere, a.roots.len()), (1, 0));
    assert!(i.get("x").is_some());
}

#[test]
fn full_list_age_and_tracked_roots_persist_and_invalidate_readded_roots() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("drive-tree.json");
    let mut i = RemoteIndex::new();
    let roots: HashSet<&str> = ["R"].into_iter().collect();
    i.token = Some("10".into());
    i.set_children(
        "R",
        &[RemoteFile {
            id: "x".into(),
            name: "x.txt".into(),
            parents: vec!["R".into()],
            ..RemoteFile::default()
        }],
    );
    assert!(i.needs_full_list(1_000, 86_400_000), "no last_full_list_ms => full list");
    i.mark_full_list(&roots, 1_000);
    assert!(!i.needs_full_list(1_000 + 60_000, 86_400_000));
    assert!(i.needs_full_list(1_000 + 86_400_000, 86_400_000));
    i.save(&path).unwrap();

    // Reload keeps last_full_list_ms and tracked_roots.
    let mut back = RemoteIndex::load(&path);
    assert!(!back.needs_full_list(2_000, 86_400_000));
    assert!(back.ensure_roots(&roots).is_empty());

    // Removing and re-adding R clears its cached subtree so it is listed fresh.
    let empty: HashSet<&str> = HashSet::new();
    assert!(back.ensure_roots(&empty).is_empty());
    let added = back.ensure_roots(&roots);
    assert_eq!(added, ["R".to_string()].into_iter().collect());
    assert!(back.children("R").is_none());
    assert!(back.get("x").is_none());

    // Old format without last_full_list_ms triggers a full listing on load.
    let old = serde_json::json!({
        "version": 1,
        "token": "5",
        "complete": ["R"],
        "items": [{"id": "x", "name": "x.txt", "parents": ["R"]}]
    });
    std::fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
    let loaded = RemoteIndex::load(&path);
    assert!(loaded.needs_full_list(2_000, 86_400_000));
}

#[tokio::test]
async fn stale_cached_checksum_refreshes_from_live_drive_and_marks_drift() {
    let drive = FakeRemote::new();
    drive.web_put(ROOT, "doc.txt", b"v1", "Bob");
    let env = Env::new(&drive, "pc");
    let idx = start(&drive);
    let s = indexed(&env, &idx);
    sync(&s, &env).await;
    assert_eq!(env.read("doc.txt").as_deref(), Some("v1"));

    // Simulate a missed change: Drive has v2, while the cached tree still holds a stale MD5.
    drive.web_put(ROOT, "doc.txt", b"version-two", "Bob");
    let live = drive.find("doc.txt").unwrap();
    {
        let mut g = idx.lock().unwrap();
        let mut stale = live.clone();
        stale.md5 = Some("00000000000000000000000000000000".into());
        stale.size = 2;
        stale.modified_ms = live.modified_ms - 60_000;
        g.upsert(stale);
    }
    std::fs::remove_file(env.pair.local_path.join("doc.txt")).unwrap();
    {
        let sp = gds_core::state::PairState::path_for(&env.syncer.state_dir, &env.pair.id);
        let mut st = gds_core::state::PairState::load(&sp).unwrap();
        st.entries.remove("doc.txt");
        st.save(&sp).unwrap();
    }

    let r = s.sync_pair(&env.pair).await.unwrap();
    assert_eq!(r.errors, 0, "stale cache MD5 should refresh via get_file: {:#?}", env.events());
    assert_eq!(env.read("doc.txt").as_deref(), Some("version-two"));
    assert!(idx.lock().unwrap().drift, "drift flag must be set when cache disagrees with live Drive");
    assert_eq!(idx.lock().unwrap().get(&live.id).unwrap().md5, live.md5);
}
