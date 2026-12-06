//! SAFE-006..008 (docs/test-catalogue.md).
#![allow(missing_docs, clippy::unwrap_used)]

use std::fs;

use gds_core::state::{PairState, StateEntry, StateError};

fn sample() -> PairState {
    let mut s = PairState {
        root_id: "root".into(),
        ..PairState::default()
    };
    s.entries.insert(
        "a.txt".into(),
        StateEntry {
            rel: "a.txt".into(),
            id: "id1".into(),
            is_dir: false,
            md5: Some("abc".into()),
            size: 3,
            remote_mod_ms: 10,
            local_mod_ns: 20,
            local_size: 3,
        },
    );
    s.last_sync_ms = Some(99);
    s
}

#[test]
fn safe_006_round_trip_and_atomic_write() {
    let dir = tempfile::tempdir().unwrap();
    let p = PairState::path_for(dir.path(), "p1");
    sample().save(&p).unwrap();
    assert_eq!(PairState::load(&p).unwrap(), sample());
    // A leftover temp file from a crash never replaces the real state.
    fs::write(p.with_extension("json.tmp"), "garbage").unwrap();
    assert_eq!(PairState::load(&p).unwrap(), sample());
    // No temp file left behind after a successful save.
    sample().save(&p).unwrap();
    let leftovers: Vec<_> = fs::read_dir(p.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.len() <= 1, "only the planted garbage file may remain");
}

#[test]
fn missing_state_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let s = PairState::load(&PairState::path_for(dir.path(), "nope")).unwrap();
    assert!(s.entries.is_empty());
    assert!(s.last_sync_ms.is_none());
}

#[test]
fn safe_007_corrupt_state_is_an_error_not_a_panic() {
    let dir = tempfile::tempdir().unwrap();
    let p = PairState::path_for(dir.path(), "p1");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    for bad in ["", "{", "{\"entries\": 5}", "\u{0}\u{1}", "[1,2,3]"] {
        fs::write(&p, bad).unwrap();
        assert!(
            matches!(PairState::load(&p), Err(StateError::Corrupt(_))),
            "{bad:?}"
        );
    }
}

#[test]
fn safe_008_unknown_fields_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let p = PairState::path_for(dir.path(), "p1");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(
        &p,
        r#"{"root_id":"r","future_field":1,"entries":{"a":{"rel":"a","id":"1","new_thing":true}},"last_sync_ms":5}"#,
    )
    .unwrap();
    let s = PairState::load(&p).unwrap();
    assert_eq!(s.entries["a"].id, "1");
}

#[cfg(unix)]
#[test]
fn sec_020_state_file_is_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let p = PairState::path_for(dir.path(), "p1");
    sample().save(&p).unwrap();
    assert_eq!(fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
}
