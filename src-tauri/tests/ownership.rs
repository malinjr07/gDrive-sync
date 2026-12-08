//! OWN-014: the background ownership manager (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gd_sync_lib::ownership::OwnershipManager;
use gds_core::config::Config;
use gds_core::ownership::{Direction, Job, OwnershipApi, Scope, Status};
use gds_core::remote::RemoteError;
use gds_core::testing::FakeOwnership;

const ALICE: &str = "alice@gmail.com";
const BOB: &str = "bob@gmail.com";

fn drive() -> FakeOwnership {
    let d = FakeOwnership::new(ALICE);
    d.add("Project", None, true, ALICE);
    for i in 0..5 {
        d.add(&format!("f{i}"), Some("Project"), false, ALICE);
    }
    d
}

async fn manager(dir: &std::path::Path, d: &FakeOwnership) -> OwnershipManager<FakeOwnership> {
    let cfg = Config::load_or_init(dir, "pc").unwrap();
    OwnershipManager::new(dir, d.clone(), Arc::new(tokio::sync::Mutex::new(cfg)))
}

async fn send_job(d: &FakeOwnership, id: &str) -> Job {
    let root = d.item("Project").await.unwrap();
    Job::new(id.into(), Direction::Send, Scope::Everything, &root, BOB, 1)
}

async fn run_until_idle(m: &OwnershipManager<FakeOwnership>) {
    for _ in 0..20 {
        if !m.tick().await {
            return;
        }
    }
}

#[tokio::test]
async fn own_014_runs_a_job_to_the_end_and_keeps_it_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let m = manager(dir.path(), &d).await;
    let changes = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&changes);
    m.set_on_change(move || {
        c.fetch_add(1, Ordering::SeqCst);
    });
    m.add(send_job(&d, "j1").await);
    run_until_idle(&m).await;
    let j = &m.jobs()[0];
    assert_eq!((j.status, j.done), (Status::Done, 6));
    assert!(d.pending("f4", BOB));
    assert!(changes.load(Ordering::SeqCst) >= 2, "the UI hears about progress");

    // A restart finds it; finished jobs can be removed.
    let m2 = manager(dir.path(), &d).await;
    assert_eq!(m2.jobs().len(), 1);
    m2.remove("j1").unwrap();
    assert!(manager(dir.path(), &d).await.jobs().is_empty());
}

#[tokio::test]
async fn own_014_pause_resume_and_cancel() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let m = manager(dir.path(), &d).await;
    m.add(send_job(&d, "j1").await);
    m.update("j1", Job::pause).unwrap();
    assert!(!m.tick().await, "a paused job does not run");
    assert_eq!(d.edits(), 0);
    assert!(m.remove("j1").is_ok(), "paused jobs can be removed");

    m.add(send_job(&d, "j2").await);
    assert!(m.tick().await); // scan
    m.update("j2", Job::cancel).unwrap();
    assert!(!m.tick().await);
    assert_eq!(d.edits(), 0, "nothing sent after cancel");
    assert_eq!(m.jobs()[0].status, Status::Cancelled);
    assert!(m.update("nope", Job::pause).is_err());
}

#[tokio::test]
async fn own_014_signing_in_again_resumes_jobs_that_needed_it() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let m = manager(dir.path(), &d).await;
    m.add(send_job(&d, "j1").await);
    assert!(m.tick().await); // scan
    d.fail_next(RemoteError::Auth("invalid_grant".into()));
    m.tick().await;
    assert_eq!(m.jobs()[0].status, Status::Paused);
    assert!(!m.tick().await, "waits for the user");
    let m = manager(dir.path(), &d).await; // the pause was saved
    assert_eq!(m.jobs()[0].status, Status::Paused);
    m.resume_after_sign_in();
    run_until_idle(&m).await;
    assert_eq!((m.jobs()[0].status, m.jobs()[0].done), (Status::Done, 6));
}

#[tokio::test]
async fn own_014_active_jobs_cannot_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let d = drive();
    let m = manager(dir.path(), &d).await;
    m.add(send_job(&d, "j1").await);
    assert!(m.remove("j1").is_err());
}
