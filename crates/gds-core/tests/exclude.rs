//! Sync exception tests (v0.4.0). Test IDs refer to docs/test-catalogue.md.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{Env, HOUR, MINUTE};
use gds_core::exclude::{add_rule, ExcludeKind, ExcludeRule, Excludes, MAX_RULES};
use gds_core::names::Os;
use gds_core::testing::{FakeRemote, ROOT};

fn rule(kind: ExcludeKind, v: &str) -> ExcludeRule {
    ExcludeRule::parse(kind, v, None).unwrap()
}

fn ex(rules: &[ExcludeRule]) -> Excludes {
    Excludes::new(rules, Os::Linux)
}

// ---------- rules and matching ----------

#[test]
fn exc_001_parse_cleans_and_checks_values() {
    assert_eq!(rule(ExcludeKind::Extension, " *.TMP ").value, "tmp");
    assert_eq!(rule(ExcludeKind::Extension, ".psd").value, "psd");
    assert_eq!(rule(ExcludeKind::Folder, "\\Work\\Drafts\\").value, "Work/Drafts");
    assert_eq!(rule(ExcludeKind::File, "./a/b.txt").value, "a/b.txt");
    assert_eq!(rule(ExcludeKind::Name, " node_modules ").value, "node_modules");
    for (k, bad) in [
        (ExcludeKind::Extension, ""),
        (ExcludeKind::Extension, "a/b"),
        (ExcludeKind::Extension, "tar.gz"),
        (ExcludeKind::Folder, "../x"),
        (ExcludeKind::Folder, "a//b"),
        (ExcludeKind::Folder, "C:/x"),
        (ExcludeKind::File, "   "),
        (ExcludeKind::Name, "a/b"),
        (ExcludeKind::Name, ".."),
    ] {
        assert!(ExcludeRule::parse(k, bad, None).is_err(), "{k:?} {bad:?}");
    }
    assert!(ExcludeRule::parse(ExcludeKind::Name, &"x".repeat(301), None).is_err());
}

#[test]
fn exc_002_absolute_paths_inside_the_pair_become_relative() {
    let r = ExcludeRule::parse(ExcludeKind::Folder, "/home/u/Work/Drafts/", Some("/home/u/Work")).unwrap();
    assert_eq!(r.value, "Drafts");
    let r = ExcludeRule::parse(ExcludeKind::File, "C:\\Users\\u\\Work\\a.txt", Some("C:\\Users\\u\\Work")).unwrap();
    assert_eq!(r.value, "a.txt");
}

#[test]
fn exc_003_matching() {
    let e = ex(&[
        rule(ExcludeKind::Folder, "Work/Drafts"),
        rule(ExcludeKind::File, "notes/private.txt"),
        rule(ExcludeKind::Extension, "tmp"),
        rule(ExcludeKind::Name, "node_modules"),
    ]);
    assert!(e.is_excluded("Work/Drafts", true));
    assert!(e.is_excluded("Work/Drafts/a/b.txt", false)); // inside an excluded folder
    assert!(e.is_excluded("Work/Drafts/deep", true));
    assert!(!e.is_excluded("Work/Drafts2/a.txt", false)); // not a prefix match
    assert!(!e.is_excluded("Work", true));
    assert!(!e.is_excluded("Drafts/a.txt", false)); // path rules start at the root
    assert!(e.is_excluded("notes/private.txt", false));
    assert!(!e.is_excluded("notes/private.txt.bak", false));
    assert!(e.is_excluded("x/y/z.TMP", false)); // extension, any depth, any case
    assert!(!e.is_excluded("x/y.tmp", true)); // a folder called y.tmp is not a .tmp file
    assert!(!e.is_excluded(".tmp", false)); // no stem, so no extension
    assert!(e.is_excluded("a/node_modules", true));
    assert!(e.is_excluded("a/node_modules/x/y.js", false));
    assert!(e.is_excluded("node_modules", false)); // a file with that name too
    assert!(!ex(&[]).is_excluded("anything", false));
}

#[test]
fn exc_004_case_follows_the_computer() {
    let rules = [rule(ExcludeKind::Folder, "Work/Drafts"), rule(ExcludeKind::File, "A.txt")];
    assert!(!Excludes::new(&rules, Os::Linux).is_excluded("work/drafts/x", false));
    assert!(!Excludes::new(&rules, Os::Linux).is_excluded("a.txt", false));
    assert!(Excludes::new(&rules, Os::Windows).is_excluded("work/drafts/x", false));
    assert!(Excludes::new(&rules, Os::MacOs).is_excluded("a.txt", false));
}

#[test]
fn exc_005_add_rule_skips_duplicates_and_caps_the_list() {
    let mut v = Vec::new();
    assert!(add_rule(&mut v, rule(ExcludeKind::Extension, "tmp"), Os::Linux).unwrap());
    assert!(!add_rule(&mut v, rule(ExcludeKind::Extension, "TMP"), Os::Linux).unwrap());
    assert!(add_rule(&mut v, rule(ExcludeKind::Name, "tmp"), Os::Linux).unwrap()); // another kind
    for i in 0..MAX_RULES {
        let _ = add_rule(&mut v, rule(ExcludeKind::Name, &format!("n{i}")), Os::Linux);
    }
    assert_eq!(v.len(), MAX_RULES);
    assert!(add_rule(&mut v, rule(ExcludeKind::Name, "one-more"), Os::Linux).is_err());
}

// ---------- the engine ----------

#[tokio::test]
async fn exc_010_excluded_items_are_not_uploaded_or_downloaded() {
    let r = FakeRemote::new();
    let drafts = r.add_folder(ROOT, "Drafts");
    r.web_put(&drafts, "y.txt", b"remote draft", "Alice");
    r.web_put(ROOT, "cloud.tmp", b"remote tmp", "Alice");
    r.web_put(ROOT, "cloud.txt", b"remote txt", "Alice");
    let mut e = Env::new(&r, "pc");
    e.pair.excludes = vec![
        rule(ExcludeKind::Folder, "Drafts"),
        rule(ExcludeKind::Extension, "tmp"),
        rule(ExcludeKind::File, "secret.txt"),
        rule(ExcludeKind::Name, "node_modules"),
    ];
    e.write("local.tmp", "l", r.now_ms() - HOUR);
    e.write("local.txt", "l", r.now_ms() - HOUR);
    e.write("secret.txt", "s", r.now_ms() - HOUR);
    e.write("Drafts/x.txt", "x", r.now_ms() - HOUR);
    e.write("a/node_modules/pkg/index.js", "j", r.now_ms() - HOUR);
    e.write("a/keep.txt", "k", r.now_ms() - HOUR);

    let res = e.sync().await;
    // Uploaded: local.txt and a/keep.txt. Downloaded: cloud.txt.
    assert_eq!((res.uploaded, res.downloaded), (2, 1));
    assert_eq!(e.read("cloud.txt").as_deref(), Some("remote txt"));
    assert!(!e.exists("cloud.tmp"));
    assert!(!e.exists("Drafts/y.txt"));
    assert!(r.find("local.tmp").is_none());
    assert!(r.find("secret.txt").is_none());
    assert!(r.find("Drafts/x.txt").is_none());
    assert!(r.find("a/node_modules").is_none());
    assert_eq!(r.text("local.txt").as_deref(), Some("l"));
    // Nothing excluded was touched on either side.
    assert!(e.exists("local.tmp") && e.exists("secret.txt") && e.exists("Drafts/x.txt"));
    assert_eq!(r.text("cloud.tmp").as_deref(), Some("remote tmp"));
    assert_eq!(r.text("Drafts/y.txt").as_deref(), Some("remote draft"));
    // A second run changes nothing.
    let again = e.sync().await;
    assert_eq!(again.uploaded + again.downloaded + again.trashed_remote + again.conflicts, 0);
}

#[tokio::test]
async fn exc_011_edits_to_excluded_files_stay_put() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    e.pair.excludes = vec![rule(ExcludeKind::Extension, "psd")];
    e.write("a.psd", "v1", r.now_ms() - HOUR);
    e.sync().await;
    e.write("a.psd", "v2", r.now_ms() + MINUTE);
    let res = e.sync().await;
    assert_eq!(res.uploaded, 0);
    assert!(r.find("a.psd").is_none());
}

#[tokio::test]
async fn exc_012_excluding_something_already_synced_deletes_nothing() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    for i in 0..6 {
        e.write(&format!("big/f{i}.txt"), "x", r.now_ms() - HOUR);
    }
    e.write("keep.txt", "k", r.now_ms() - HOUR);
    e.sync().await;
    assert!(r.find("big/f0.txt").is_some());

    e.pair.excludes = vec![rule(ExcludeKind::Folder, "big")];
    let res = e.sync().await; // no safety stop, nothing trashed
    assert_eq!(res.trashed_remote + res.recovered, 0);
    assert!(e.exists("big/f0.txt"));
    assert_eq!(r.text("big/f0.txt").as_deref(), Some("x"));

    // Changes inside no longer travel, in either direction.
    e.write("big/f0.txt", "local change", r.now_ms() + MINUTE);
    let res = e.sync().await;
    assert_eq!(res.uploaded + res.downloaded, 0);
    assert_eq!(r.text("big/f0.txt").as_deref(), Some("x"));
}

#[tokio::test]
async fn exc_013_removing_a_rule_syncs_the_items_again() {
    let r = FakeRemote::new();
    r.web_put(ROOT, "cloud.tmp", b"remote tmp", "Alice");
    let mut e = Env::new(&r, "pc");
    e.pair.excludes = vec![rule(ExcludeKind::Extension, "tmp")];
    e.write("local.tmp", "l", r.now_ms() - HOUR);
    e.sync().await;
    assert!(!e.exists("cloud.tmp") && r.find("local.tmp").is_none());

    e.pair.excludes.clear();
    let res = e.sync().await;
    assert_eq!((res.uploaded, res.downloaded), (1, 1));
    assert_eq!(e.read("cloud.tmp").as_deref(), Some("remote tmp"));
    assert_eq!(r.text("local.tmp").as_deref(), Some("l"));
}

#[tokio::test]
async fn exc_014_a_folder_holding_only_excluded_cloud_items_is_not_trashed() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    e.write("keep/a.txt", "a", r.now_ms() - HOUR);
    e.sync().await;
    let keep = r.find("keep").unwrap().id;
    r.web_put(&keep, "x.tmp", b"cloud only", "Alice");
    e.pair.excludes = vec![rule(ExcludeKind::Extension, "tmp")];
    e.remove("keep");
    e.sync().await;
    assert!(r.find("keep").is_some());
    assert_eq!(r.text("keep/x.tmp").as_deref(), Some("cloud only"));
}

#[tokio::test]
async fn exc_015_local_change_detection_ignores_excluded_files() {
    let r = FakeRemote::new();
    let mut e = Env::new(&r, "pc");
    e.pair.excludes = vec![rule(ExcludeKind::Extension, "log")];
    e.write("a.txt", "a", r.now_ms() - HOUR);
    e.sync().await;
    assert!(!e.syncer.local_changed(&e.pair));
    e.write("noise.log", "n", r.now_ms() + MINUTE);
    assert!(!e.syncer.local_changed(&e.pair)); // excluded: not a change
    e.write("b.txt", "b", r.now_ms() + MINUTE);
    assert!(e.syncer.local_changed(&e.pair));
}
