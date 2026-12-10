//! EXC-020..022 (docs/test-catalogue.md): sync exceptions behind the IPC commands.
#![allow(missing_docs, clippy::unwrap_used)]

use gd_sync_lib::service::{add_exclude, exclude_path_in_pair, remove_exclude};
use gds_core::config::{Config, PairConfig};
use gds_core::exclude::ExcludeKind;
use gds_core::names::Os;

fn cfg() -> Config {
    let dir = tempfile::tempdir().unwrap();
    let mut c = Config::load_or_init(dir.path(), "pc").unwrap();
    c.pairs.push(PairConfig {
        id: "p1".into(),
        account_id: "a1".into(),
        remote_id: "r".into(),
        remote_name: "Work".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: "/home/u/Work".into(),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    });
    c
}

#[test]
fn exc_020_add_and_remove_a_rule() {
    let mut c = cfg();
    assert!(add_exclude(&mut c, "p1", ExcludeKind::Extension, "*.TMP", Os::Linux).unwrap());
    assert!(!add_exclude(&mut c, "p1", ExcludeKind::Extension, ".tmp", Os::Linux).unwrap()); // repeat
    assert_eq!(c.pairs[0].excludes.len(), 1);
    assert_eq!(c.pairs[0].excludes[0].value, "tmp");
    assert!(remove_exclude(&mut c, "p1", ExcludeKind::Extension, "tmp", Os::Linux).unwrap());
    assert!(!remove_exclude(&mut c, "p1", ExcludeKind::Extension, "tmp", Os::Linux).unwrap());
    assert!(c.pairs[0].excludes.is_empty());
}

#[test]
fn exc_021_bad_input_and_unknown_pair_change_nothing() {
    let mut c = cfg();
    assert!(add_exclude(&mut c, "p1", ExcludeKind::Folder, "../x", Os::Linux).is_err());
    assert!(add_exclude(&mut c, "p1", ExcludeKind::Name, "", Os::Linux).is_err());
    assert!(add_exclude(&mut c, "nope", ExcludeKind::Name, "x", Os::Linux).is_err());
    assert!(remove_exclude(&mut c, "nope", ExcludeKind::Name, "x", Os::Linux).is_err());
    assert!(c.pairs[0].excludes.is_empty());
}

#[test]
fn exc_022_a_path_inside_the_local_folder_is_made_relative_and_settings_round_trip() {
    let mut c = cfg();
    add_exclude(&mut c, "p1", ExcludeKind::Folder, "/home/u/Work/Drafts/Old", Os::Linux).unwrap();
    assert_eq!(c.pairs[0].excludes[0].value, "Drafts/Old");
    let json = serde_json::to_string(&c).unwrap();
    let back: Config = serde_json::from_str(&json).unwrap();
    assert_eq!(back.pairs[0].excludes, c.pairs[0].excludes);
    // Settings written by 0.3 have no "excludes" key and still load.
    let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
    v["pairs"][0].as_object_mut().unwrap().remove("excludes");
    let old: Config = serde_json::from_value(v).unwrap();
    assert!(old.pairs[0].excludes.is_empty());
}

#[test]
fn exc_023_a_picked_item_must_be_inside_the_mirrored_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Work");
    std::fs::create_dir_all(root.join("Drafts/old")).unwrap();
    std::fs::write(root.join("Drafts/a.txt"), "a").unwrap();
    std::fs::create_dir_all(dir.path().join("Work2")).unwrap(); // shares the name's start
    std::fs::create_dir_all(dir.path().join("Elsewhere")).unwrap();

    assert_eq!(exclude_path_in_pair(&root, &root.join("Drafts")).unwrap(), "Drafts");
    assert_eq!(exclude_path_in_pair(&root, &root.join("Drafts/old")).unwrap(), "Drafts/old");
    assert_eq!(exclude_path_in_pair(&root, &root.join("Drafts/a.txt")).unwrap(), "Drafts/a.txt");

    let e = exclude_path_in_pair(&root, &dir.path().join("Elsewhere")).unwrap_err();
    assert!(e.contains("outside the mirrored folder"), "{e}");
    assert!(exclude_path_in_pair(&root, &dir.path().join("Work2")).unwrap_err().contains("outside"));
    assert!(exclude_path_in_pair(&root, dir.path()).unwrap_err().contains("outside")); // a parent
    assert!(exclude_path_in_pair(&root, &root).unwrap_err().contains("itself"));
    assert!(exclude_path_in_pair(&root, &root.join("missing")).is_err());
}

#[cfg(unix)]
#[test]
fn exc_024_a_link_inside_the_folder_cannot_point_outside() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Work");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(dir.path().join("Elsewhere")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("Elsewhere"), root.join("link")).unwrap();
    assert!(exclude_path_in_pair(&root, &root.join("link")).unwrap_err().contains("outside"));
}
