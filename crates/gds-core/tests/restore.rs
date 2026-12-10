//! Deletions and restores (SYNC-040..042, docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::{Env, HOUR};
use gds_core::engine::{Action, Event};
use gds_core::state::PairState;
use gds_core::testing::FakeRemote;

/// Makes the activity sink look at the state file on disk each time something is deleted, and
/// note every deleted item that the file still lists. (The state on disk is what a restarted
/// app would load, so it must never list something that was already deleted.)
fn watch_state_file(e: &mut Env, actions: &'static [Action]) -> Arc<Mutex<Vec<String>>> {
    let bad = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&bad);
    let inner = Arc::clone(&e.events);
    let path = PairState::path_for(&e.syncer.state_dir, &e.pair.id);
    e.syncer.log = Arc::new(move |ev: Event| {
        if actions.contains(&ev.action) {
            let st = PairState::load(&path).unwrap();
            if st.entries.values().any(|x| x.rel == ev.path) {
                seen.lock().unwrap().push(ev.path.clone());
            }
        }
        inner.lock().unwrap().push(ev);
    });
    bad
}

#[tokio::test]
async fn sync_040_a_local_deletion_is_saved_before_the_drive_copy_is_trashed() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    for n in ["a", "b", "c"] {
        e.write(&format!("{n}.txt"), n, r.now_ms() - HOUR);
    }
    e.sync().await;
    let bad = watch_state_file(&mut e, &[Action::Trash]);
    for n in ["a", "b", "c"] {
        e.remove(&format!("{n}.txt"));
    }
    let res = e.sync().await;
    assert_eq!(res.trashed_remote, 3);
    assert!(bad.lock().unwrap().is_empty(), "state on disk still listed: {:?}", bad.lock().unwrap());
}

#[tokio::test]
async fn sync_041_a_drive_deletion_is_saved_before_the_local_copy_is_moved_away() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    for n in ["a", "b", "c"] {
        e.write(&format!("{n}.txt"), n, r.now_ms() - HOUR);
    }
    e.sync().await;
    let bad = watch_state_file(&mut e, &[Action::Recover]);
    for n in ["a", "b", "c"] {
        r.trash_path(&format!("{n}.txt"));
    }
    e.sync().await;
    assert!(!e.exists("a.txt"));
    assert!(bad.lock().unwrap().is_empty(), "state on disk still listed: {:?}", bad.lock().unwrap());
}

#[tokio::test]
async fn sync_042_a_file_restored_on_drive_is_downloaded_again_not_trashed() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "keep me", r.now_ms() - HOUR);
    e.write("b.txt", "b", r.now_ms() - HOUR);
    e.sync().await;
    let id = r.find("a.txt").unwrap().id;

    // Deleted here: the Drive copy goes to the trash.
    e.remove("a.txt");
    assert_eq!(e.sync().await.trashed_remote, 1);
    assert!(r.find("a.txt").is_none());

    // Restored on Drive ("Restore" in the trash): same file, same content.
    r.untrash_id(&id);
    let res = e.sync().await;
    assert_eq!((res.downloaded, res.trashed_remote), (1, 0));
    assert_eq!(e.read("a.txt").as_deref(), Some("keep me"));
    assert_eq!(r.text("a.txt").as_deref(), Some("keep me"));

    // And it stays: nothing happens on the next runs.
    let again = e.sync().await;
    assert_eq!(again.downloaded + again.uploaded + again.trashed_remote + again.conflicts, 0);
    assert!(e.exists("a.txt"));
}

#[tokio::test]
async fn sync_043_a_file_trashed_and_restored_on_drive_is_kept_here() {
    let r = FakeRemote::new();
    let e = Env::new(&r, "pc");
    e.write("a.txt", "x", r.now_ms() - HOUR);
    e.sync().await;
    let id = r.find("a.txt").unwrap().id;
    // Drive deletes it; this computer moves its copy to recovery. Then Drive restores it.
    r.trash_path("a.txt");
    e.sync().await;
    assert!(!e.exists("a.txt"));
    r.untrash_id(&id);
    let res = e.sync().await;
    assert_eq!(res.trashed_remote, 0);
    assert_eq!(e.read("a.txt").as_deref(), Some("x"));
    assert!(r.find("a.txt").is_some());
}
