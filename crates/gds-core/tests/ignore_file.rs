//! `.gdsignore` patterns, written like `.gitignore` (IGN-001..008).
//! Test IDs refer to docs/test-catalogue.md.
#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::Env;
use gds_core::ignore_file::{IgnorePatterns, IgnoreSet, IGNORE_FILE, TEMPLATE};
use gds_core::names::Os;
use gds_core::testing::{FakeRemote, ROOT};

fn pats(text: &str) -> IgnorePatterns {
    IgnorePatterns::parse(text, Os::Linux)
}

#[test]
fn ign_004_names_match_at_any_depth_and_take_their_contents() {
    let p = pats("node_modules\n.DS_Store\n");
    assert!(p.is_ignored("node_modules", true));
    assert!(p.is_ignored("a/b/node_modules", true));
    assert!(p.is_ignored("a/node_modules/x/y.js", false), "everything inside");
    assert!(p.is_ignored("deep/.DS_Store", false));
    assert!(!p.is_ignored("node_modules_old/x", false));
    assert!(!p.is_ignored("a/b.txt", false));
}

#[test]
fn ign_004_wildcards_classes_and_escapes() {
    let p = pats("*.tmp\n._*\nshot-?.png\nlog[0-9].txt\n[!a]bc\n\\#hash\n\\!bang\nsp\\ \n");
    assert!(p.is_ignored("x.tmp", false) && p.is_ignored("a/b/.tmp", false));
    assert!(p.is_ignored("Work/._report.pdf", false));
    assert!(p.is_ignored("shot-1.png", false) && !p.is_ignored("shot-12.png", false));
    assert!(p.is_ignored("log7.txt", false) && !p.is_ignored("logx.txt", false));
    assert!(p.is_ignored("xbc", false) && !p.is_ignored("abc", false));
    assert!(
        p.is_ignored("#hash", false),
        "an escaped # is a name, not a comment"
    );
    assert!(p.is_ignored("!bang", false));
    assert!(p.is_ignored("sp ", false), "an escaped trailing space is kept");
    assert!(!p.is_ignored("a/b.tmpx", false));
}

#[test]
fn ign_004_slashes_tie_patterns_to_the_top_and_mark_folders() {
    let p = pats("/build\ndocs/drafts\nlogs/\n");
    assert!(p.is_ignored("build", true) && p.is_ignored("build/out.bin", false));
    assert!(!p.is_ignored("src/build", true), "a leading / means the top only");
    assert!(p.is_ignored("docs/drafts/a.md", false));
    assert!(
        !p.is_ignored("old/docs/drafts/a.md", false),
        "an inner / ties it to the top too"
    );
    assert!(p.is_ignored("logs", true) && p.is_ignored("a/logs/x.log", false));
    assert!(!p.is_ignored("logs", false), "a trailing / matches folders only");
}

#[test]
fn ign_004_double_star() {
    let p = pats("**/cache\nassets/**\na/**/z.txt\n");
    assert!(p.is_ignored("cache", true) && p.is_ignored("x/y/cache", true));
    assert!(p.is_ignored("assets/img/a.png", false));
    assert!(
        !p.is_ignored("assets", true),
        "dir/** is what is inside, not the folder itself"
    );
    assert!(p.is_ignored("a/z.txt", false) && p.is_ignored("a/b/c/z.txt", false));
    assert!(!p.is_ignored("b/z.txt", false));
}

#[test]
fn ign_004_negation_and_the_last_match_wins() {
    let p = pats("*.log\n!keep.log\nbuild/\n!build/keep.txt\n");
    assert!(p.is_ignored("a.log", false));
    assert!(!p.is_ignored("keep.log", false) && !p.is_ignored("x/keep.log", false));
    assert!(
        p.is_ignored("build/keep.txt", false),
        "as in Git, nothing inside a left-out folder comes back"
    );
    let p = pats("!a.log\n*.log\n");
    assert!(p.is_ignored("a.log", false), "the later line wins");
}

#[test]
fn ign_004_comments_blank_lines_crlf_and_bom() {
    let p = pats("\u{feff}# a comment\r\n\r\n   \r\n*.bak   \r\n/\r\n!\r\n");
    assert_eq!(p.len(), 1, "only *.bak; trailing spaces trimmed, CRLF handled");
    assert!(p.is_ignored("x.bak", false));
    assert!(pats("").is_empty());
}

#[test]
fn ign_005_letter_case_follows_the_system() {
    let text = "*.TMP\nBuild/\n";
    for os in [Os::Windows, Os::MacOs] {
        let p = IgnorePatterns::parse(text, os);
        assert!(
            p.is_ignored("a.tmp", false) && p.is_ignored("build/x", false),
            "{os:?}"
        );
    }
    let p = IgnorePatterns::parse(text, Os::Linux);
    assert!(!p.is_ignored("a.tmp", false) && p.is_ignored("a.TMP", false));
}

#[test]
fn ign_006_the_template_covers_the_usual_clutter() {
    let p = pats(TEMPLATE);
    for f in [
        ".DS_Store",
        "a/._x",
        ".AppleDouble",
        ".LSOverride",
        "Thumbs.db",
        "x/desktop.ini",
        ".Trash-1000",
    ] {
        assert!(p.is_ignored(f, false) || p.is_ignored(f, true), "{f}");
    }
    assert!(p.is_ignored("$RECYCLE.BIN", true));
    assert!(!p.is_ignored("Report.pdf", false));
}

#[test]
fn ign_007_huge_files_and_endless_lines_are_bounded() {
    let mut big = String::new();
    for i in 0..5000 {
        big.push_str(&format!("pattern{i}\n"));
    }
    assert!(pats(&big).len() <= 1000);
    // A pathological pattern still finishes quickly.
    let p = pats("a*a*a*a*a*a*a*a*a*b\n**/**/**/**/**/x\n");
    let long = "a".repeat(200);
    assert!(!p.is_ignored(&long, false));
    assert!(!p.is_ignored(&"d/".repeat(40), false));
}

// ---------- in a sync ----------

#[tokio::test]
async fn ign_001_patterns_leave_items_alone_on_both_sides_and_the_file_itself_syncs() {
    let drive = FakeRemote::new();
    let a = Env::new(&drive, "pc");
    a.write(IGNORE_FILE, "*.tmp\ncache/\n.AppleDouble\n", 0);
    a.write("keep.txt", "k", 0);
    a.write("scratch.tmp", "s", 0);
    a.write("proj/cache/blob", "b", 0);
    a.write("proj/.AppleDouble/x", "x", 0);
    drive.web_put(ROOT, "web.tmp", b"w", "Bob");
    a.sync().await;
    assert!(drive.find("keep.txt").is_some());
    assert_eq!(
        drive.text(IGNORE_FILE).as_deref(),
        Some("*.tmp\ncache/\n.AppleDouble\n")
    );
    for p in [
        "scratch.tmp",
        "proj/cache",
        "proj/cache/blob",
        "proj/.AppleDouble",
    ] {
        assert!(drive.find(p).is_none(), "{p} must not be uploaded");
    }
    assert!(!a.exists("web.tmp"), "nor downloaded");
    assert!(drive.find("web.tmp").is_some(), "nor deleted on Drive");
}

#[tokio::test]
async fn ign_002_editing_the_file_applies_at_the_next_sync_and_never_deletes() {
    let drive = FakeRemote::new();
    let a = Env::new(&drive, "pc");
    a.write("a.log", "1", 0);
    a.write("b.txt", "2", 0);
    a.sync().await;
    assert!(drive.find("a.log").is_some());

    // Now leave .log files out: what is already on both sides stays there.
    a.write(IGNORE_FILE, "*.log\n", 10);
    a.sync().await;
    assert!(a.exists("a.log") && drive.find("a.log").is_some());
    a.write("new.log", "n", 20);
    a.sync().await;
    assert!(drive.find("new.log").is_none());

    // Take the line out again: .log files sync again.
    a.write(IGNORE_FILE, "# nothing\n", 30);
    a.sync().await;
    assert!(drive.find("new.log").is_some());
}

#[tokio::test]
async fn ign_003_a_new_computer_reads_the_drive_copy_before_downloading() {
    let drive = FakeRemote::new();
    let a = Env::new(&drive, "pc-a");
    a.write(IGNORE_FILE, "big/\n", 0);
    a.write("doc.txt", "d", 0);
    a.sync().await;
    // Something the patterns leave out reaches Drive another way.
    let big = drive.add_folder(ROOT, "big");
    drive.web_put(&big, "huge.bin", b"0000", "Bob");

    let b = Env::new(&drive, "pc-b");
    b.sync().await;
    assert!(b.exists("doc.txt"));
    assert_eq!(b.read(IGNORE_FILE).as_deref(), Some("big/\n"));
    assert!(!b.exists("big"), "left out on the very first sync");
}

#[tokio::test]
async fn ign_008_local_checks_see_the_patterns() {
    let drive = FakeRemote::new();
    let a = Env::new(&drive, "pc");
    a.write(IGNORE_FILE, "*.tmp\n", 0);
    a.write("x.txt", "x", 0);
    a.sync().await;
    assert!(!a.syncer.local_changed(&a.pair));
    a.write("editor.tmp", "t", 5);
    assert!(!a.syncer.local_changed(&a.pair), "a left-out file is no change");
    a.write("y.txt", "y", 6);
    assert!(a.syncer.local_changed(&a.pair));
}

#[test]
fn ign_009_ignore_set_scopes_subfolder_patterns_and_precedence() {
    let mut set = IgnoreSet::new(Os::Linux);
    set.insert("sub", pats("*.tmp\n/build/\n"));
    set.insert("sub/nested", pats("!keep.tmp\n"));

    // Only inside `sub`
    assert!(!set.is_ignored("root.tmp", false));
    assert!(!set.is_ignored("other/x.tmp", false));
    assert!(!set.is_ignored("sub", true));
    assert!(set.is_ignored("sub/a.tmp", false));
    assert!(set.is_ignored("sub/deep/b.tmp", false));

    // Anchored `/build/` inside `sub` matches `sub/build`, not `sub/src/build` or `build`
    assert!(!set.is_ignored("build", true));
    assert!(set.is_ignored("sub/build", true));
    assert!(set.is_ignored("sub/build/out.bin", false));
    assert!(!set.is_ignored("sub/src/build", true));

    // Deeper negation overrides shallower rule
    assert!(!set.is_ignored("sub/nested/keep.tmp", false));
    assert!(set.is_ignored("sub/nested/other.tmp", false));
}

#[tokio::test]
async fn ign_009_subfolder_gdsignore_works_without_root_gdsignore() {
    let drive = FakeRemote::new();
    let a = Env::new(&drive, "pc-a");
    a.write(&format!("sub/{IGNORE_FILE}"), "*.tmp\n/build/\n", 0);
    a.write("sub/keep.txt", "k", 0);
    a.write("sub/scratch.tmp", "s", 0);
    a.write("sub/deep/nested.tmp", "n", 0);
    a.write("sub/build/out.bin", "o", 0);
    a.write("root.tmp", "r", 0);
    a.write("other/other.tmp", "t", 0);
    a.write("other/build/ok.bin", "b", 0);
    a.sync().await;

    // Ignored items inside `sub` are not uploaded.
    for p in [
        "sub/scratch.tmp",
        "sub/deep/nested.tmp",
        "sub/build",
        "sub/build/out.bin",
    ] {
        assert!(drive.find(p).is_none(), "{p} must not be uploaded");
    }
    // Same-named items outside `sub`, non-ignored items inside `sub`, and `sub/.gdsignore` itself sync.
    for p in [
        "root.tmp",
        "other/other.tmp",
        "other/build/ok.bin",
        "sub/keep.txt",
        "sub/.gdsignore",
    ] {
        assert!(drive.find(p).is_some(), "{p} must be uploaded");
    }

    // `local_changed` respects subfolder `.gdsignore`.
    assert!(!a.syncer.local_changed(&a.pair));
    a.write("sub/later.tmp", "l", 5);
    assert!(
        !a.syncer.local_changed(&a.pair),
        "ignored file in subfolder must not count as local change"
    );
    a.write("other/later.tmp", "l", 6);
    assert!(
        a.syncer.local_changed(&a.pair),
        "same extension outside subfolder must count as local change"
    );

    // A second computer reads `sub/.gdsignore` from Drive before downloading `sub/web.tmp`.
    let sub_id = drive.find("sub").unwrap().id;
    drive.web_put(&sub_id, "web.tmp", b"w", "Bob");
    let b = Env::new(&drive, "pc-b");
    b.sync().await;
    assert!(b.exists("sub/keep.txt"));
    assert!(b.exists(&format!("sub/{IGNORE_FILE}")));
    assert!(!b.exists("sub/web.tmp"), "must not be downloaded");
    assert!(drive.find("sub/web.tmp").is_some(), "must not be deleted on Drive");
}
