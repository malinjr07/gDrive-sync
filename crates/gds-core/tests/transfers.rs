//! XFER-001..005: parallel uploads and downloads (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use common::{Env, HOUR};
use gds_core::engine::TransferLimits;
use gds_core::testing::{FakeRemote, ROOT};

const MB: u64 = 1024 * 1024;

#[test]
fn xfer_001_admission_rule() {
    let l = TransferLimits::default();
    assert_eq!((l.files, l.bytes, l.hard_cap), (30, 100 * MB, 100));
    // Fewer than 30 running: always start, whatever the size.
    assert!(l.admits(29, 5_000 * MB, 4_000 * MB));
    // 30 or more running: only while the bytes in flight stay within 100 MB.
    assert!(!l.admits(30, 90 * MB, 20 * MB));
    assert!(l.admits(30, 90 * MB, 10 * MB));
    assert!(l.admits(60, 50 * MB, MB));
    // Never more than the hard cap.
    assert!(!l.admits(100, 0, 1));
    // Zero settings still allow one transfer at a time.
    let z = TransferLimits {
        files: 0,
        bytes: 0,
        hard_cap: 0,
    };
    assert!(z.admits(0, 0, 10));
    assert!(!z.admits(1, 0, 10));
}

async fn run_with(limits: TransferLimits, files: usize, size: usize, uploads: bool) -> (FakeRemote, usize) {
    let r = FakeRemote::new();
    let content = "x".repeat(size);
    for i in 0..files {
        if !uploads {
            r.web_put(ROOT, &format!("f{i:03}.bin"), content.as_bytes(), "Alice");
        }
    }
    let mut e = Env::new(&r, "pc");
    e.syncer.limits = limits;
    if uploads {
        for i in 0..files {
            e.write(&format!("f{i:03}.bin"), &content, r.now_ms() - HOUR);
        }
    }
    r.slow_transfers(5);
    let res = e.sync().await;
    assert_eq!(res.uploaded + res.downloaded, files);
    let max = r.max_parallel_transfers();
    (r, max)
}

#[tokio::test]
async fn xfer_002_big_files_run_files_limit_at_a_time() {
    // 3 files allowed regardless of size; byte budget too small for a 4th.
    let limits = TransferLimits {
        files: 3,
        bytes: 1000,
        hard_cap: 50,
    };
    let (_r, max) = run_with(limits, 12, 600, true).await;
    assert_eq!(max, 3);
}

#[tokio::test]
async fn xfer_003_small_files_fill_the_byte_budget() {
    // Tiny files: more than `files` may run while the bytes stay within budget.
    let limits = TransferLimits {
        files: 3,
        bytes: 1000,
        hard_cap: 50,
    };
    let (_r, max) = run_with(limits, 30, 100, true).await;
    assert_eq!(max, 10, "1000-byte budget / 100-byte files");
}

#[tokio::test]
async fn xfer_004_hard_cap_and_downloads() {
    let limits = TransferLimits {
        files: 3,
        bytes: 1_000_000,
        hard_cap: 7,
    };
    let (_r, max) = run_with(limits, 25, 10, false).await;
    assert_eq!(max, 7);
}

#[tokio::test]
async fn xfer_005_parallel_result_matches_content_and_is_idempotent() {
    let r = FakeRemote::new();
    for i in 0..40 {
        r.web_put(
            ROOT,
            &format!("d{i}.txt"),
            format!("remote {i}").as_bytes(),
            "Alice",
        );
    }
    let e = Env::new(&r, "pc");
    for i in 0..40 {
        e.write(&format!("u{i}.txt"), &format!("local {i}"), r.now_ms() - HOUR);
    }
    r.slow_transfers(3);
    let res = e.sync().await;
    assert_eq!((res.uploaded, res.downloaded), (40, 40));
    assert!(r.max_parallel_transfers() > 1, "transfers overlapped");
    for i in 0..40 {
        assert_eq!(e.read(&format!("d{i}.txt")), Some(format!("remote {i}")));
        assert_eq!(r.text(&format!("u{i}.txt")), Some(format!("local {i}")));
    }
    let again = e.sync().await;
    assert_eq!(again.uploaded + again.downloaded, 0);
}

#[tokio::test]
async fn xfer_006_one_file_bigger_than_the_byte_budget_still_transfers() {
    let limits = TransferLimits {
        files: 1,
        bytes: 10,
        hard_cap: 5,
    };
    let (_r, max) = run_with(limits, 3, 500, true).await;
    assert_eq!(max, 1);
}
