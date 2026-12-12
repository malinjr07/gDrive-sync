//! OWN-001..011: recursive ownership transfer and acceptance (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

use std::cell::Cell;

use gds_core::ownership::{
    run_batch, scan, valid_email, Batching, Direction, Job, JobFiles, OwnershipApi, Scope, Status, MAX_BATCH,
    SHARING_LIMIT_WAIT_MS,
};
use gds_core::remote::RemoteError;
use gds_core::testing::FakeOwnership;

const ALICE: &str = "alice@gmail.com";
const BOB: &str = "bob@gmail.com";
const CAROL: &str = "carol@gmail.com";

/// Alice's "Project" folder: 2 subfolders, 5 files, one file owned by Carol.
fn tree() -> FakeOwnership {
    let d = FakeOwnership::new(ALICE);
    d.add("Project", None, true, ALICE);
    d.add("Docs", Some("Project"), true, ALICE);
    d.add("Media", Some("Project"), true, ALICE);
    d.add("a.txt", Some("Project"), false, ALICE);
    d.add("b.txt", Some("Docs"), false, ALICE);
    d.add("c.txt", Some("Docs"), false, ALICE);
    d.add("v.mp4", Some("Media"), false, ALICE);
    d.add("w.mp4", Some("Media"), false, ALICE);
    d.add("carols.pdf", Some("Media"), false, CAROL);
    d
}

async fn start(api: &FakeOwnership, dir: Direction, scope: Scope, email: &str) -> Job {
    let root = api.item("Project").await.unwrap();
    let mut job = Job::new("j1".into(), dir, scope, &root, email, 0);
    scan(api, &mut job, 0, &mut |_| {}, &|| false).await;
    job
}

/// Runs batches with no waiting until the job stops.
async fn finish(api: &FakeOwnership, job: &mut Job, size: u32) {
    let b = Batching { size, wait_ms: 0 };
    for _ in 0..100 {
        if !job.active() {
            return;
        }
        run_batch(api, job, b, &|| 0, &mut |_| {}, &|| false).await;
    }
}

const ALICES: [&str; 8] = [
    "Project", "Docs", "Media", "a.txt", "b.txt", "c.txt", "v.mp4", "w.mp4",
];

#[tokio::test]
async fn own_001_send_everything_offers_every_owned_item() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    assert_eq!(job.status, Status::Running);
    assert_eq!(
        (job.total, job.queue.len(), job.skipped),
        (9, 8, 1),
        "Carol's file is not Alice's to give"
    );
    finish(&d, &mut job, MAX_BATCH).await;
    assert_eq!(job.status, Status::Done);
    assert_eq!((job.done, job.failed), (8, 0));
    for id in ALICES {
        assert!(d.pending(id, BOB), "{id} offered");
        assert_eq!(d.owner(id), ALICE, "nothing moves until Bob accepts");
    }
    assert!(!d.pending("carols.pdf", BOB));
}

#[tokio::test]
async fn own_002_send_folder_only_offers_just_the_folder() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::FolderOnly, BOB).await;
    assert_eq!(job.queue.len(), 1);
    finish(&d, &mut job, MAX_BATCH).await;
    assert_eq!(job.status, Status::Done);
    assert!(d.pending("Project", BOB));
    assert!(!d.pending("Docs", BOB) && !d.pending("a.txt", BOB));
}

#[tokio::test]
async fn own_003_batches_wait_between_them() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    let b = Batching {
        size: 3,
        wait_ms: 600_000,
    };
    let now = Cell::new(1_000);
    run_batch(&d, &mut job, b, &|| now.get(), &mut |_| {}, &|| false).await;
    assert_eq!(
        (job.status, job.done, job.next_at_ms),
        (Status::Waiting, 3, Some(601_000))
    );
    // Too early: nothing happens.
    now.set(300_000);
    run_batch(&d, &mut job, b, &|| now.get(), &mut |_| {}, &|| false).await;
    assert_eq!(job.done, 3);
    // After the wait, the next batch.
    now.set(601_000);
    run_batch(&d, &mut job, b, &|| now.get(), &mut |_| {}, &|| false).await;
    assert_eq!((job.done, job.batches), (6, 2));
    now.set(1_300_000);
    run_batch(&d, &mut job, b, &|| now.get(), &mut |_| {}, &|| false).await;
    assert_eq!((job.status, job.done, job.batches), (Status::Done, 8, 3));
    // The batch size never goes above 1000.
    let big = Batching {
        size: 50_000,
        wait_ms: 0,
    };
    let mut j2 = start(&tree(), Direction::Send, Scope::Everything, BOB).await;
    run_batch(&tree(), &mut j2, big, &|| 0, &mut |_| {}, &|| false).await;
    assert!(j2.done <= u64::from(MAX_BATCH));
}

#[tokio::test]
async fn own_004_sharing_limit_waits_an_hour_and_loses_nothing() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    d.sharing_limit_after(4);
    let b = Batching {
        size: MAX_BATCH,
        wait_ms: 0,
    };
    run_batch(&d, &mut job, b, &|| 10, &mut |_| {}, &|| false).await;
    assert_eq!(job.status, Status::Waiting);
    assert_eq!(job.next_at_ms, Some(10 + SHARING_LIMIT_WAIT_MS));
    assert!(job.last_error.as_deref().unwrap().contains("sharing limit"));
    let left = job.queue.len();
    assert!(
        left > 0 && job.failed == 0,
        "the item that hit the limit is retried, not failed"
    );
    run_batch(
        &d,
        &mut job,
        b,
        &|| 10 + SHARING_LIMIT_WAIT_MS,
        &mut |_| {},
        &|| false,
    )
    .await;
    assert_eq!(job.status, Status::Done);
    for id in ALICES {
        assert!(d.pending(id, BOB), "{id}");
    }
}

#[tokio::test]
async fn own_005_accept_everything_takes_ownership_of_offered_items() {
    let d = tree();
    let mut send = start(&d, Direction::Send, Scope::Everything, BOB).await;
    finish(&d, &mut send, MAX_BATCH).await;

    let bob = d.as_user(BOB);
    let incoming = bob.incoming().await.unwrap();
    assert_eq!(incoming.len(), 1);
    assert_eq!(
        (incoming[0].id.as_str(), incoming[0].from.as_deref()),
        ("Project", Some(ALICE))
    );
    assert!(incoming[0].folder_pending);

    let mut acc = start(&bob, Direction::Accept, Scope::Everything, ALICE).await;
    assert_eq!(acc.skipped, 1, "Carol's file was not offered");
    finish(&bob, &mut acc, 2).await;
    assert_eq!(acc.status, Status::Done);
    assert_eq!((acc.done, acc.failed), (8, 0));
    for id in ALICES {
        assert_eq!(d.owner(id), BOB, "{id}");
    }
    assert_eq!(d.owner("carols.pdf"), CAROL);
}

#[tokio::test]
async fn own_006_accept_folder_only_leaves_the_rest_pending() {
    let d = tree();
    let mut send = start(&d, Direction::Send, Scope::Everything, BOB).await;
    finish(&d, &mut send, MAX_BATCH).await;
    let bob = d.as_user(BOB);
    let mut acc = start(&bob, Direction::Accept, Scope::FolderOnly, ALICE).await;
    finish(&bob, &mut acc, MAX_BATCH).await;
    assert_eq!(d.owner("Project"), BOB);
    assert_eq!(d.owner("a.txt"), ALICE);
    assert!(d.pending("a.txt", BOB), "still offered; can be accepted later");
}

#[tokio::test]
async fn own_007_sign_in_problem_pauses_until_resumed() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    finish(&d, &mut job, 2).await; // completes; start a fresh one to test the pause
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    run_batch(
        &d,
        &mut job,
        Batching { size: 2, wait_ms: 0 },
        &|| 0,
        &mut |_| {},
        &|| false,
    )
    .await;
    d.fail_next(RemoteError::Auth("invalid_grant".into()));
    run_batch(
        &d,
        &mut job,
        Batching { size: 2, wait_ms: 0 },
        &|| 0,
        &mut |_| {},
        &|| false,
    )
    .await;
    assert_eq!(job.status, Status::Paused);
    assert!(job.last_error.as_deref().unwrap().contains("Sign in"));
    assert!(!job.due(i64::MAX));
    job.resume();
    assert_eq!(job.status, Status::Running);
    finish(&d, &mut job, 2).await;
    assert_eq!((job.status, job.done, job.failed), (Status::Done, 8, 0));
}

#[tokio::test]
async fn own_008_drive_ignoring_the_request_stops_the_job() {
    let d = tree();
    d.ignore_pending();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    finish(&d, &mut job, MAX_BATCH).await;
    assert_eq!(job.status, Status::Failed);
    assert_eq!(
        job.done, 1,
        "stops after the first item instead of sending thousands of emails"
    );
    assert!(job.last_error.as_deref().unwrap().contains("did not accept"));
}

#[tokio::test]
async fn own_009_jobs_are_saved_and_resume_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let files = JobFiles::new(dir.path());
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    run_batch(
        &d,
        &mut job,
        Batching {
            size: 3,
            wait_ms: 60_000,
        },
        &|| 5,
        &mut |j| {
            files.save(j).unwrap();
        },
        &|| false,
    )
    .await;
    // "Restart": load from disk and carry on.
    let mut loaded = files.load_all();
    assert_eq!(loaded.len(), 1);
    let mut job = loaded.remove(0);
    assert_eq!((job.status, job.done, job.queue.len()), (Status::Waiting, 3, 5));
    let edits = d.edits();
    finish_at(&d, &mut job, 60_005).await;
    assert_eq!(job.status, Status::Done);
    assert!(d.edits() - edits <= 5 * 2, "done items are not redone");
    files.remove(&job.id);
    assert!(files.load_all().is_empty());
}

async fn finish_at(api: &FakeOwnership, job: &mut Job, now: i64) {
    for _ in 0..10 {
        run_batch(
            api,
            job,
            Batching {
                size: MAX_BATCH,
                wait_ms: 0,
            },
            &|| now,
            &mut |_| {},
            &|| false,
        )
        .await;
    }
}

#[tokio::test]
async fn own_010_failed_items_are_reported_and_the_rest_continue() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    // Someone else took b.txt in the meantime.
    let _ = d.as_user(ALICE);
    run_batch(
        &d,
        &mut job,
        Batching { size: 1, wait_ms: 0 },
        &|| 0,
        &mut |_| {},
        &|| false,
    )
    .await; // first item, verified
    d.fail_next(RemoteError::Forbidden("You don't own this file".into()));
    finish(&d, &mut job, MAX_BATCH).await;
    assert_eq!(job.status, Status::Done);
    assert_eq!((job.done, job.failed), (7, 1));
    assert_eq!(job.failures.len(), 1);
    assert!(job.failures[0].reason.contains("don't own"));
}

#[tokio::test]
async fn own_011_cancel_and_email_checks() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    job.cancel();
    assert_eq!(job.status, Status::Cancelled);
    assert!(job.queue.is_empty() && !job.active());
    run_batch(&d, &mut job, Batching::default(), &|| 0, &mut |_| {}, &|| false).await;
    assert_eq!(d.edits(), 0, "nothing sent after cancel");

    for ok in ["bob@gmail.com", "a.b+c@example.co.uk"] {
        assert!(valid_email(ok), "{ok}");
    }
    for bad in [
        "",
        "bob",
        "bob@",
        "@gmail.com",
        "bob@gmail",
        "a b@gmail.com",
        "a@b.com, c@d.com",
        "x@.com",
    ] {
        assert!(!valid_email(bad), "{bad}");
    }
}

#[tokio::test]
async fn own_013_stop_request_halts_mid_batch() {
    let d = tree();
    let mut job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    let calls = Cell::new(0);
    // The user pauses after 3 items.
    run_batch(&d, &mut job, Batching::default(), &|| 0, &mut |_| {}, &|| {
        calls.set(calls.get() + 1);
        calls.get() > 3
    })
    .await;
    assert_eq!(job.done, 3, "no requests after the stop");
    assert_eq!(job.status, Status::Running, "the caller decides the new status");
}

#[tokio::test]
async fn own_017_left_out_items_are_listed_with_owner_and_reason() {
    use gds_core::ownership::LeftOutReason;
    let d = tree();
    let mut send = start(&d, Direction::Send, Scope::Everything, BOB).await;
    assert_eq!(send.skipped, 1);
    assert_eq!(send.left_out.len(), 1);
    let it = &send.left_out[0];
    assert_eq!((it.id.as_str(), it.name.as_str()), ("carols.pdf", "carols.pdf"));
    assert_eq!(it.owner.as_deref(), Some(CAROL));
    assert_eq!(it.reason, LeftOutReason::NotYours);
    assert!(!it.is_folder);
    finish(&d, &mut send, MAX_BATCH).await;

    // Bob accepts: Carol's file was never offered to him.
    let bob = d.as_user(BOB);
    let mut acc = start(&bob, Direction::Accept, Scope::Everything, ALICE).await;
    assert_eq!(acc.left_out.len(), 1);
    assert_eq!(acc.left_out[0].reason, LeftOutReason::NotOffered);
    finish(&bob, &mut acc, MAX_BATCH).await;

    // Alice looks again: everything she gave is Bob's now.
    let again = start(&d, Direction::Send, Scope::Everything, BOB).await;
    assert_eq!((again.skipped, again.queue.len()), (9, 0));
    let theirs = again
        .left_out
        .iter()
        .filter(|l| l.reason == LeftOutReason::AlreadyTheirs)
        .count();
    assert_eq!(theirs, 8, "already given to Bob");
    assert!(again
        .left_out
        .iter()
        .any(|l| l.id == "carols.pdf" && l.reason == LeftOutReason::NotYours));
    assert!(again.left_out.iter().any(|l| l.id == "Docs" && l.is_folder));

    // Accepting what is already yours.
    let mine = start(&bob, Direction::Accept, Scope::FolderOnly, ALICE).await;
    assert_eq!(mine.left_out[0].reason, LeftOutReason::AlreadyYours);
}

#[tokio::test]
async fn own_017_the_list_is_capped_but_the_count_is_complete() {
    use gds_core::ownership::MAX_LEFT_OUT_KEPT;
    let d = tree();
    for i in 0..MAX_LEFT_OUT_KEPT + 5 {
        d.add(&format!("c{i}"), Some("Project"), false, CAROL);
    }
    let job = start(&d, Direction::Send, Scope::Everything, BOB).await;
    assert_eq!(job.skipped, (MAX_LEFT_OUT_KEPT + 6) as u64);
    assert_eq!(job.left_out.len(), MAX_LEFT_OUT_KEPT);
    assert_eq!(job.queue.len(), 8);
}

#[tokio::test]
async fn own_018_send_again_only_sends_what_is_not_offered_yet() {
    let d = tree();
    let mut first = start(&d, Direction::Send, Scope::Everything, BOB).await;
    first.account_id = "acc1".into();
    assert!(first.again("j2".into(), 5).is_err(), "not while it is running");
    finish(&d, &mut first, MAX_BATCH).await;
    assert_eq!(first.status, Status::Done);

    // A file added afterwards, and one Alice now owns that she did not before.
    d.add("new.txt", Some("Docs"), false, ALICE);
    let edits = d.edits();

    let mut job = first.again("j2".into(), 5).unwrap();
    assert_eq!(
        (job.id.as_str(), job.account_id.as_str(), job.email.as_str()),
        ("j2", "acc1", BOB)
    );
    assert_eq!(
        (job.direction, job.scope, job.status),
        (Direction::Send, Scope::Everything, Status::Scanning)
    );
    assert_eq!(
        (job.root_id.as_str(), job.created_ms, job.done, job.skipped),
        ("Project", 5, 0, 0)
    );
    scan(&d, &mut job, 5, &mut |_| {}, &|| false).await;
    assert_eq!(
        job.already_offered, 8,
        "the 8 items Bob was offered are not asked again"
    );
    assert_eq!(job.skipped, 1, "Carol's file");
    assert_eq!(job.queue.len(), 1);
    finish(&d, &mut job, MAX_BATCH).await;
    assert_eq!((job.status, job.done, job.failed), (Status::Done, 1, 0));
    assert!(d.pending("new.txt", BOB));
    assert!(d.edits() - edits <= 3, "one new request, not nine");

    // Nothing new: nothing is sent.
    let mut none = job.again("j3".into(), 6).unwrap();
    scan(&d, &mut none, 6, &mut |_| {}, &|| false).await;
    assert_eq!(
        (none.status, none.already_offered, none.queue.len()),
        (Status::Done, 9, 0)
    );
}

#[tokio::test]
async fn own_018_accept_again_takes_what_is_still_offered() {
    let d = tree();
    let mut send = start(&d, Direction::Send, Scope::Everything, BOB).await;
    finish(&d, &mut send, MAX_BATCH).await;
    let bob = d.as_user(BOB);
    let mut acc = start(&bob, Direction::Accept, Scope::Everything, ALICE).await;
    run_batch(
        &bob,
        &mut acc,
        Batching { size: 2, wait_ms: 0 },
        &|| 0,
        &mut |_| {},
        &|| false,
    )
    .await;
    acc.cancel();
    assert_eq!(acc.done, 2);

    let mut again = acc.again("j2".into(), 1).unwrap();
    assert_eq!(again.direction, Direction::Accept);
    scan(&bob, &mut again, 1, &mut |_| {}, &|| false).await;
    assert_eq!(again.queue.len(), 6, "the 6 still offered");
    assert_eq!(again.skipped, 3, "2 already Bob's, Carol's not offered");
    finish(&bob, &mut again, MAX_BATCH).await;
    for id in ALICES {
        assert_eq!(d.owner(id), BOB, "{id}");
    }
}
