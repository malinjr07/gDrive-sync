//! REC-001, REC-004..008, NAME-006 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

mod common;

use std::fs;

use chrono::{Local, NaiveDate, TimeZone};
use gds_core::recovery::{clean_recovery, move_file, recovery_dest};

fn day(y: i32, m: u32, d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

fn synced() -> std::time::SystemTime {
    Local.with_ymd_and_hms(2026, 12, 4, 14, 22, 5).unwrap().into()
}

#[test]
fn rec_001_layout() {
    let root = tempfile::tempdir().unwrap();
    let p = recovery_dest(
        root.path(),
        "ubuntu-pc",
        day(2026, 12, 5),
        synced(),
        "Work",
        "a/b/report.final.pdf",
    );
    let rel = p
        .strip_prefix(root.path())
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    assert_eq!(
        rel,
        "ubuntu-pc-2026-12-05/Work/a/b/report.final (synced 2026-12-04 14-22-05).pdf"
    );
}

#[test]
fn rec_004_no_collisions() {
    let root = tempfile::tempdir().unwrap();
    let p1 = recovery_dest(root.path(), "pc", day(2026, 12, 5), synced(), "W", "x.txt");
    fs::create_dir_all(p1.parent().unwrap()).unwrap();
    fs::write(&p1, "1").unwrap();
    let p2 = recovery_dest(root.path(), "pc", day(2026, 12, 5), synced(), "W", "x.txt");
    assert_ne!(p1, p2);
    assert!(
        p2.to_string_lossy()
            .ends_with("(synced 2026-12-04 14-22-05) (2).txt"),
        "{}",
        p2.display()
    );
}

#[test]
fn rec_005_dotfiles_and_no_extension() {
    let root = tempfile::tempdir().unwrap();
    let a = recovery_dest(root.path(), "pc", day(2026, 12, 5), synced(), "W", ".env");
    assert!(
        a.to_string_lossy().ends_with(".env (synced 2026-12-04 14-22-05)"),
        "{}",
        a.display()
    );
    let b = recovery_dest(root.path(), "pc", day(2026, 12, 5), synced(), "W", "Makefile");
    assert!(
        b.to_string_lossy()
            .ends_with("Makefile (synced 2026-12-04 14-22-05)"),
        "{}",
        b.display()
    );
}

#[test]
fn name_006_origin_and_pair_names_cannot_escape_root() {
    let root = tempfile::tempdir().unwrap();
    for evil in ["../../etc", "..", "C:\\Windows", "/abs/path", "a/../../b"] {
        let p = recovery_dest(root.path(), evil, day(2026, 12, 5), synced(), evil, "f.txt");
        assert!(p.starts_with(root.path()), "{evil}: {}", p.display());
        let rel = p.strip_prefix(root.path()).unwrap();
        assert!(
            rel.components()
                .all(|c| matches!(c, std::path::Component::Normal(_))),
            "{evil}: {}",
            p.display()
        );
    }
}

#[test]
fn rec_006_retention_deletes_only_old_matching_folders() {
    let root = tempfile::tempdir().unwrap();
    for n in [
        "pc-2026-10-01",
        "pc-2026-11-05",
        "pc-2026-11-04",
        "Drive web (Al)-2026-12-05",
        "keep-me",
        "pc-20261001",
    ] {
        fs::create_dir_all(root.path().join(n)).unwrap();
    }
    fs::write(root.path().join("pc-2026-01-01"), "a file, not a folder").unwrap();
    let removed = clean_recovery(root.path(), 30, day(2026, 12, 5)).unwrap();
    // cutoff = 2026-11-05: strictly older folders go
    assert_eq!(removed, 2);
    for kept in [
        "pc-2026-11-05",
        "Drive web (Al)-2026-12-05",
        "keep-me",
        "pc-20261001",
        "pc-2026-01-01",
    ] {
        assert!(root.path().join(kept).exists(), "{kept} should be kept");
    }
}

#[test]
fn rec_007_retention_zero_keeps_everything() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("pc-2000-01-01")).unwrap();
    assert_eq!(clean_recovery(root.path(), 0, day(2026, 12, 5)).unwrap(), 0);
    assert!(root.path().join("pc-2000-01-01").exists());
}

#[test]
fn rec_006_missing_root_is_fine() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        clean_recovery(&root.path().join("nope"), 30, day(2026, 12, 5)).unwrap(),
        0
    );
}

#[test]
fn rec_008_move_keeps_content_and_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src.txt");
    fs::write(&src, "payload").unwrap();
    common::set_mtime(&src, 1_700_000_000_000);
    let dst = dir.path().join("deep/er/dst.txt");
    move_file(&src, &dst).unwrap();
    assert!(!src.exists());
    assert_eq!(fs::read_to_string(&dst).unwrap(), "payload");
    let m = fs::metadata(&dst).unwrap().modified().unwrap();
    assert_eq!(m, common::ms_to_time(1_700_000_000_000));
}
