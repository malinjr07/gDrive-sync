//! PERF-006..009: threaded hashing, progress reporting, parallel listing and
//! level-by-level folder creation (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::sync::{Arc, Mutex};

use common::{Env, HOUR};
use gds_core::engine::{Action, Progress, Stage};
use gds_core::testing::FakeRemote;

fn collect(e: &mut Env) -> Arc<Mutex<Vec<Progress>>> {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    e.syncer.progress = Some(Arc::new(move |p| sink.lock().unwrap().push(p)));
    seen
}

#[tokio::test]
async fn perf_007_progress_reports_every_stage() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    let seen = collect(&mut e);
    for i in 0..6 {
        e.write(&format!("a/b{i}/f.txt"), "hello", r.now_ms() - HOUR);
    }
    let res = e.sync().await;
    assert_eq!(res.uploaded, 6);

    let seen = seen.lock().unwrap().clone();
    let stages: Vec<Stage> = seen.iter().map(|p| p.stage).collect();
    for want in [
        Stage::Scanning,
        Stage::Listing,
        Stage::Folders,
        Stage::Checking,
        Stage::Transferring,
    ] {
        assert!(stages.contains(&want), "missing {want:?} in {stages:?}");
    }
    // Stages come in order.
    let first = |s: Stage| stages.iter().position(|x| *x == s).unwrap();
    assert!(first(Stage::Scanning) < first(Stage::Listing));
    assert!(first(Stage::Listing) < first(Stage::Folders));
    assert!(first(Stage::Folders) < first(Stage::Checking));
    assert!(first(Stage::Checking) < first(Stage::Transferring));

    // Folder count: a + six b's.
    let folders = seen.iter().rfind(|p| p.stage == Stage::Folders).unwrap();
    assert_eq!((folders.done, folders.total), (7, 7));
    // The last transfer report is complete.
    let last = seen.iter().rfind(|p| p.stage == Stage::Transferring).unwrap();
    assert_eq!((last.done, last.total), (6, 6));
    assert_eq!(last.bytes_done, last.bytes_total);
    assert_eq!(last.bytes_total, 30);
}

#[tokio::test]
async fn perf_009_new_folder_tree_is_created_once_and_mirrored() {
    let r = FakeRemote::new();
    let a = Env::new(&r, "pc-a");
    for top in 0..3 {
        for sub in 0..4 {
            a.write(&format!("t{top}/s{sub}/deep/f.txt"), "x", r.now_ms() - HOUR);
        }
        a.write(&format!("t{top}/empty-{top}/.keep"), "", r.now_ms() - HOUR);
    }
    let res = a.sync().await;
    assert_eq!(res.errors, 0);
    // 3 tops + 12 subs + 12 deeps + 3 empties, each created exactly once.
    let mkdirs = a.events().iter().filter(|e| e.action == Action::Mkdir).count();
    assert_eq!(mkdirs, 30);
    assert!(r.find("t2/s3/deep/f.txt").is_some());

    // A second run creates nothing new.
    let res = a.sync().await;
    assert_eq!(res.errors, 0);
    let mkdirs = a.events().iter().filter(|e| e.action == Action::Mkdir).count();
    assert_eq!(mkdirs, 30);

    // Another device gets the same tree.
    let b = Env::new(&r, "pc-b");
    b.sync().await;
    assert_eq!(b.read("t1/s2/deep/f.txt").as_deref(), Some("x"));
    assert!(b.exists("t0/empty-0/.keep"));
}

#[tokio::test]
async fn perf_008_deep_and_wide_drive_tree_is_listed_completely() {
    let r = FakeRemote::new();
    let a = Env::new(&r, "pc-a");
    for i in 0..25 {
        a.write(
            &format!("w{i}/x/y/z/f{i}.txt"),
            &format!("{i}"),
            r.now_ms() - HOUR,
        );
    }
    a.sync().await;
    let mut b = Env::new(&r, "pc-b");
    let seen = collect(&mut b);
    let res = b.sync().await;
    assert_eq!(res.downloaded, 25);
    assert_eq!(b.read("w24/x/y/z/f24.txt").as_deref(), Some("24"));
    // Root + 25 × (w, x, y, z) folders listed.
    let listed = seen
        .lock()
        .unwrap()
        .iter()
        .filter(|p| p.stage == Stage::Listing)
        .map(|p| p.done)
        .max()
        .unwrap();
    assert_eq!(listed, 101);
}

#[tokio::test]
async fn perf_006_identical_large_files_are_matched_without_transfer() {
    // Hashing now runs on worker threads; results must be the same.
    let r = FakeRemote::new();
    let a = Env::new(&r, "pc-a");
    let big = "z".repeat(3 * 1024 * 1024);
    for i in 0..4 {
        a.write(&format!("big{i}.bin"), &big, r.now_ms() - HOUR);
    }
    a.sync().await;
    let b = Env::new(&r, "pc-b");
    for i in 0..4 {
        b.write(&format!("big{i}.bin"), &big, r.now_ms() - 2 * HOUR);
    }
    let res = b.sync().await;
    assert_eq!(res.identical, 4);
    assert_eq!(res.uploaded + res.downloaded, 0);
}
