//! NAME-001..005 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use gds_core::names::{is_ignored, join_rel, key_of, parent_rel, safe_component, valid_name, Os};

#[test]
fn name_001_windows_rules() {
    for bad in [
        "a:b",
        "a<b",
        "a>b",
        "a\"b",
        "a\\b",
        "a|b",
        "a?b",
        "a*b",
        "tab\there",
        "trail.",
        "trail ",
        "CON",
        "con.txt",
        "Nul",
        "COM1.log",
        "lpt9",
        "aux.tar.gz",
    ] {
        assert!(
            !valid_name(bad, Os::Windows),
            "{bad:?} must be invalid on Windows"
        );
    }
    for good in [
        "report.txt",
        "CONSOLE.txt",
        "com10",
        ".hidden",
        "naïve café.md",
        "বাংলা",
    ] {
        assert!(valid_name(good, Os::Windows), "{good:?} must be valid on Windows");
    }
}

#[test]
fn name_002_linux_rules() {
    for good in ["a:b", "a<b>?*|\"", "trail.", "CON", "back\\slash"] {
        assert!(valid_name(good, Os::Linux), "{good:?}");
    }
    assert!(!valid_name("a/b", Os::Linux));
    assert!(!valid_name("nul\0byte", Os::Linux));
}

#[test]
fn name_003_dot_names_rejected_everywhere() {
    for os in [Os::Windows, Os::Linux, Os::MacOs] {
        assert!(!valid_name(".", os));
        assert!(!valid_name("..", os));
        assert!(!valid_name("", os));
    }
}

#[test]
fn name_004_length_limit() {
    assert!(valid_name(&"a".repeat(255), Os::Linux));
    assert!(!valid_name(&"a".repeat(256), Os::Linux));
    // 255 bytes, not characters: 86 three-byte characters = 258 bytes
    assert!(!valid_name(&"ক".repeat(86), Os::Linux));
}

#[test]
fn name_005_case_folding_by_os() {
    assert_eq!(
        key_of("Docs/Report.TXT", Os::Windows),
        key_of("docs/report.txt", Os::Windows)
    );
    assert_ne!(
        key_of("Docs/Report.TXT", Os::Linux),
        key_of("docs/report.txt", Os::Linux)
    );
}

#[test]
fn ignored_names() {
    for n in [
        "desktop.ini",
        "Thumbs.db",
        ".DS_Store",
        "~$x.docx",
        ".~lock.a.ods#",
        "f.gdsync-part",
        "D.gdlink.html",
    ] {
        assert!(is_ignored(n), "{n}");
    }
    for n in ["notes.txt", "~backup.txt", "lock.txt"] {
        assert!(!is_ignored(n), "{n}");
    }
}

#[test]
fn rel_path_helpers() {
    assert_eq!(join_rel("", "a"), "a");
    assert_eq!(join_rel("a/b", "c"), "a/b/c");
    assert_eq!(parent_rel("a/b/c"), "a/b");
    assert_eq!(parent_rel("a"), "");
}

#[test]
fn name_006_safe_component_cannot_escape() {
    for (input, bad) in [
        ("../../x", ".."),
        ("C:\\Windows", "\\"),
        ("a/b", "/"),
        ("x:y", ":"),
    ] {
        let out = safe_component(input);
        assert!(
            !out.contains(bad) || bad == ".." && !out.starts_with(".."),
            "{input:?} -> {out:?}"
        );
        assert!(!out.contains('/') && !out.contains('\\'));
    }
    assert_eq!(safe_component("  "), "unknown-device");
    assert_eq!(safe_component("..."), "unknown-device");
    assert_eq!(safe_component("ubuntu-pc"), "ubuntu-pc");
}

#[test]
fn name_011_control_characters_rejected_everywhere() {
    // macOS writes a custom-folder-icon file literally named "Icon\r"; NTFS and exFAT
    // disks (used from Linux too) refuse such names with EINVAL.
    for os in [Os::Windows, Os::Linux, Os::MacOs] {
        for bad in ["Icon\r", "._Icon\r", "tab\there", "bell\u{7}", "del\u{7f}"] {
            assert!(!valid_name(bad, os), "{bad:?} on {os:?}");
        }
    }
}

#[test]
fn name_012_mac_metadata_is_ignored() {
    for junk in [
        "._Icon",
        "._photo.jpg",
        "Icon\r",
        ".Spotlight-V100",
        ".fseventsd",
        ".Trashes",
        ".TemporaryItems",
    ] {
        assert!(is_ignored(junk), "{junk:?}");
    }
    for keep in ["Icon", "Icons", "._", ".gitignore", "_Icon"] {
        assert!(!is_ignored(keep), "{keep:?}");
    }
}
