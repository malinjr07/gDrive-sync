//! PERF-001 (docs/test-catalogue.md): an idle check uses the changes feed and does not list Drive.
//! PERF-007: progress refreshes are throttled and cleared. UI-013: activity paging.
#![allow(missing_docs, clippy::unwrap_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gd_sync_lib::runner::{ChangeFeed, Runner};
use gds_core::config::{Config, MissingSide, PairConfig};
use gds_core::engine::{Action, Event};
use gds_core::remote::{Change, Props, Remote, RemoteError, RemoteFile};
use gds_core::testing::{FakeRemote, ROOT};

#[derive(Clone)]
struct WithChanges {
    inner: FakeRemote,
    pending: Arc<AtomicUsize>,
}

impl ChangeFeed for WithChanges {
    async fn start_token(&self) -> Result<String, RemoteError> {
        Ok(self.inner.start_token())
    }
    async fn changes_list(&self, t: &str) -> Result<(Vec<Change>, String), RemoteError> {
        self.pending.store(0, Ordering::SeqCst);
        Ok(self.inner.changes_since(t))
    }
    async fn folder_path(&self, id: &str) -> Result<Vec<String>, RemoteError> {
        // Walk up through the fake Drive; its root plays "My Drive".
        let mut names = Vec::new();
        let mut cur = self.inner.get_file(id).await?;
        loop {
            if cur.id == ROOT {
                names.push("My Drive".to_string());
                break;
            }
            names.push(cur.name.clone());
            let Some(p) = cur.parents.first().cloned() else {
                break;
            };
            cur = self.inner.get_file(&p).await?;
        }
        names.reverse();
        Ok(names)
    }
}

impl Remote for WithChanges {
    async fn get_file(&self, id: &str) -> Result<RemoteFile, RemoteError> {
        self.inner.get_file(id).await
    }
    async fn list_children(&self, id: &str) -> Result<Vec<RemoteFile>, RemoteError> {
        self.inner.list_children(id).await
    }
    async fn download_to(&self, id: &str, dest: &Path) -> Result<(), RemoteError> {
        self.inner.download_to(id, dest).await
    }
    async fn create_folder(&self, p: &str, n: &str, props: &Props) -> Result<RemoteFile, RemoteError> {
        self.inner.create_folder(p, n, props).await
    }
    async fn upload(
        &self,
        p: &str,
        n: &str,
        l: &Path,
        m: i64,
        props: &Props,
    ) -> Result<RemoteFile, RemoteError> {
        self.inner.upload(p, n, l, m, props).await
    }
    async fn update(&self, id: &str, l: &Path, m: i64, props: &Props) -> Result<RemoteFile, RemoteError> {
        self.inner.update(id, l, m, props).await
    }
    async fn trash(&self, id: &str, p: Option<&str>) -> Result<(), RemoteError> {
        self.inner.trash(id, p).await
    }
}

#[tokio::test]
async fn perf_001_idle_cycle_does_not_list_drive() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    cfg.pairs.push(PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: ROOT.into(),
        remote_name: "Shared".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: dir.path().join("mirror"),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    });
    cfg.save(&data).unwrap();
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote.clone());

    runner.cycle(true).await; // first run: full sync
    assert!(dir.path().join("mirror/a.txt").exists());
    let lists = fake.list_calls();
    runner.cycle(false).await; // nothing changed anywhere
    assert_eq!(fake.list_calls(), lists, "idle cycle must not list Drive");

    remote.pending.store(1, Ordering::SeqCst); // something changed on Drive
    fake.web_put(ROOT, "b.txt", b"b", "Alice");
    runner.cycle(false).await;
    assert!(dir.path().join("mirror/b.txt").exists());

    let status = runner.status();
    assert_eq!(status["p1"].state, "idle");
    assert!(!runner.events(50).is_empty());
}

#[tokio::test]
async fn perf_007_progress_drives_ui_refresh_and_clears_after_run() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    cfg.pairs.push(PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: ROOT.into(),
        remote_name: "Shared".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: dir.path().join("mirror"),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    });
    cfg.save(&data).unwrap();
    let fake = FakeRemote::new();
    for i in 0..20 {
        fake.web_put(ROOT, &format!("f{i}.txt"), b"x", "Alice");
    }
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let calls = Arc::new(AtomicUsize::new(0));
    let c = Arc::clone(&calls);
    let runner = Runner::new(data.clone(), remote).on_change(move || {
        c.fetch_add(1, Ordering::SeqCst);
    });
    runner.cycle(true).await;
    assert!(dir.path().join("mirror/f19.txt").exists());
    // Status changes plus one refresh per stage at least, but throttled well
    // below one per file.
    let n = calls.load(Ordering::SeqCst);
    assert!(n >= 4, "expected stage refreshes, got {n}");
    assert!(n < 40, "progress refreshes must be throttled, got {n}");
    assert_eq!(
        runner.status()["p1"].progress,
        None,
        "progress is cleared after the run"
    );
}

#[tokio::test]
async fn ui_013_activity_pages_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let runner = Runner::new(
        data,
        WithChanges {
            inner: FakeRemote::new(),
            pending: Arc::new(AtomicUsize::new(0)),
        },
    );
    for i in 0..120 {
        runner.note(Event {
            time_ms: i,
            pair: String::new(),
            action: Action::Error,
            path: format!("e{i}"),
            device: None,
            detail: None,
            conflict: None,
        });
    }
    let p1 = runner.activity_page(0, 50);
    assert_eq!(p1.total, 120);
    assert_eq!(p1.events.len(), 50);
    assert_eq!(p1.events[0].path, "e119");
    let p3 = runner.activity_page(100, 50);
    assert_eq!(p3.events.len(), 20);
    assert_eq!(p3.events.last().unwrap().path, "e0");
    assert!(runner.activity_page(200, 50).events.is_empty());
}

#[tokio::test]
async fn ui_015_repeated_skip_notices_are_shown_once_even_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let mk = || WithChanges {
        inner: FakeRemote::new(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let warn = |path: &str| Event {
        time_ms: 1,
        pair: "Work".into(),
        action: Action::Warn,
        path: path.into(),
        device: None,
        detail: Some("another item in this Drive folder has the same name; only the newest is synced".into()),
        conflict: None,
    };
    let runner = Runner::new(data.clone(), mk());
    for _ in 0..3 {
        runner.note(warn("a.png"));
        runner.note(warn("b.png"));
    }
    assert_eq!(runner.activity_page(0, 50).total, 2);
    drop(runner);
    let runner = Runner::new(data, mk());
    runner.note(warn("a.png"));
    runner.note(warn("c.png"));
    assert_eq!(runner.activity_page(0, 50).total, 3);
    // Errors are never folded.
    let mut err = warn("a.png");
    err.action = Action::Error;
    runner.note(err.clone());
    runner.note(err);
    assert_eq!(runner.activity_page(0, 50).total, 5);
}

fn one_pair(dir: &std::path::Path) -> std::path::PathBuf {
    let data = dir.join("data");
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    cfg.pairs.push(PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: ROOT.into(),
        remote_name: "Shared".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: dir.join("mirror"),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    });
    cfg.save(&data).unwrap();
    data
}

/// PAIR-009: a deleted Drive folder pauses the pair until it comes back or the
/// user acts; the pause survives a restart; nothing local is touched.
#[tokio::test]
async fn pair_009_deleted_drive_folder_pauses_until_back() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote.clone());
    runner.cycle(true).await;
    assert!(dir.path().join("mirror/a.txt").exists());

    fake.trash_root();
    runner.cycle(true).await;
    assert_eq!(runner.status()["p1"].state, "missing");
    let saved = Config::load_or_init(&data, "pc").unwrap();
    let m = saved.pairs[0]
        .missing
        .clone()
        .expect("saved, so it survives a restart");
    assert_eq!(m.side, MissingSide::Drive);
    assert!(m.message.contains("doesn't exist anymore"), "{}", m.message);
    assert!(dir.path().join("mirror/a.txt").exists(), "local files untouched");

    // While paused nothing is listed or synced.
    let lists = fake.list_calls();
    let runner = Runner::new(data.clone(), remote.clone()); // restart
    runner.cycle(true).await;
    assert_eq!(runner.status()["p1"].state, "missing");
    assert_eq!(fake.list_calls(), lists);

    // Restored from the trash: resumes by itself.
    fake.untrash_root();
    runner.cycle(true).await;
    assert_eq!(runner.status()["p1"].state, "idle");
    assert!(Config::load_or_init(&data, "pc").unwrap().pairs[0]
        .missing
        .is_none());
    assert!(runner.events(50).iter().any(|e| e.action == Action::Missing));
    assert!(runner.events(50).iter().any(|e| e.action == Action::Resumed));
}

/// PAIR-009: a missing local folder pauses the pair and nothing on Drive changes;
/// when the disk is plugged in again it resumes.
#[tokio::test]
async fn pair_009_missing_local_folder_pauses_until_back() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote);
    runner.cycle(true).await;
    let mirror = dir.path().join("mirror");
    std::fs::rename(&mirror, dir.path().join("elsewhere")).unwrap();

    runner.cycle(true).await;
    assert_eq!(runner.status()["p1"].state, "missing");
    let cfg = Config::load_or_init(&data, "pc").unwrap();
    assert_eq!(cfg.pairs[0].missing.as_ref().unwrap().side, MissingSide::Local);
    assert!(!mirror.exists(), "not re-created");
    assert!(fake.find("a.txt").is_some(), "nothing deleted on Drive");

    std::fs::rename(dir.path().join("elsewhere"), &mirror).unwrap();
    runner.cycle(true).await;
    assert_eq!(runner.status()["p1"].state, "idle");
}

/// PAIR-013: each pair shows where it sits on Drive, and follows a move.
#[tokio::test]
async fn pair_013_drive_path_is_shown_and_follows_moves() {
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path().join("data");
    let fake = FakeRemote::new();
    let work = fake.add_folder(ROOT, "Work");
    let reels = fake.add_folder(&work, "Reels");
    let archive = fake.add_folder(ROOT, "Archive");
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    cfg.pairs.push(PairConfig {
        id: "p1".into(),
        account_id: String::new(),
        remote_id: reels.clone(),
        remote_name: "Reels".into(),
        remote_owner: None,
        remote_path: Vec::new(),
        local_path: dir.path().join("mirror"),
        enabled: true,
        missing: None,
        excludes: Vec::new(),
    });
    cfg.save(&data).unwrap();
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote.clone());
    runner.cycle(true).await;
    let saved = Config::load_or_init(&data, "pc").unwrap();
    assert_eq!(saved.pairs[0].remote_path, ["My Drive", "Work", "Reels"]);

    // Moved and renamed on Drive: still mirrored (by ID), path and name follow.
    fake.move_item(&reels, &archive, "Reels 2025");
    remote.pending.store(1, Ordering::SeqCst);
    runner.cycle(false).await;
    let saved = Config::load_or_init(&data, "pc").unwrap();
    assert_eq!(saved.pairs[0].remote_path, ["My Drive", "Archive", "Reels 2025"]);
    assert_eq!(saved.pairs[0].remote_name, "Reels 2025");
    assert_eq!(runner.status()["p1"].state, "idle");
}

/// UI-020: the toolbar's pause stops all syncing until it is turned off.
#[tokio::test]
async fn ui_020_global_pause_stops_every_folder() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    cfg.paused = true;
    cfg.save(&data).unwrap();
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote);
    runner.cycle(true).await;
    assert_eq!(runner.status()["p1"].state, "paused");
    assert!(!dir.path().join("mirror/a.txt").exists());
}

#[tokio::test]
async fn scale_008_local_checks_do_not_call_drive() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data, remote);
    runner.cycle(false).await;
    let mirror = dir.path().join("mirror");
    assert!(mirror.join("a.txt").exists());
    let (lists, ops) = (fake.list_calls(), fake.op_count());

    // Nothing new locally: a local pass makes no Drive call at all.
    runner.local_pass().await;
    assert_eq!((fake.list_calls(), fake.op_count()), (lists, ops));

    // A change on Drive waits for the next Drive check.
    fake.web_put(ROOT, "web.txt", b"w", "Alice");
    runner.local_pass().await;
    assert!(!mirror.join("web.txt").exists());

    // A new local file is uploaded at the next local pass, without listing Drive.
    // (Written a minute ago: files still being written are left for the next pass.)
    std::fs::write(mirror.join("local.txt"), "l").unwrap();
    std::fs::File::options()
        .write(true)
        .open(mirror.join("local.txt"))
        .unwrap()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
        .unwrap();
    runner.local_pass().await;
    assert_eq!(fake.text("local.txt").as_deref(), Some("l"));
    assert_eq!(fake.list_calls(), lists);

    // The Drive check brings the web change, still without listing.
    runner.cycle(false).await;
    assert!(mirror.join("web.txt").exists());
    assert_eq!(fake.list_calls(), lists);
    assert!(
        mirror.join("local.txt").exists(),
        "its own upload is not taken for a deletion"
    );
}

#[tokio::test]
async fn scale_009_the_drive_tree_is_kept_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    let sub = fake.add_folder(ROOT, "Sub");
    fake.web_put(&sub, "a.txt", b"a", "Alice");
    let remote = || WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let first = Runner::new(data.clone(), remote());
    first.cycle(true).await; // a forced pass also saves the tree
    assert!(dir.path().join("mirror/Sub/a.txt").exists());
    assert!(data.join("drive-tree.json").exists());
    let lists = fake.list_calls();
    drop(first);

    // A change made while the app was closed is picked up from the change log.
    fake.web_put(&sub, "b.txt", b"b", "Alice");
    let second = Runner::new(data, remote());
    second.cycle(false).await;
    assert!(dir.path().join("mirror/Sub/b.txt").exists());
    assert_eq!(
        fake.list_calls(),
        lists,
        "no folder listed again after the restart"
    );
}

#[tokio::test]
async fn empty_pairs_do_not_advance_token_and_readded_pair_lists_fresh() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote.clone());
    runner.cycle(false).await;
    assert!(dir.path().join("mirror/a.txt").exists());
    let lists_after_first = fake.list_calls();

    // Remove the pair while a change happens on Drive.
    let mut cfg = Config::load_or_init(&data, "pc").unwrap();
    let removed = cfg.pairs.pop().unwrap();
    cfg.save(&data).unwrap();
    let runner_cfg = runner.config();
    *runner_cfg.lock().await = cfg.clone();
    fake.web_put(ROOT, "while_removed.txt", b"w", "Alice");

    // Polling with no pairs must not drop the change or skip past it.
    runner.cycle(false).await;

    // Re-add the pair: it must list fresh and download while_removed.txt.
    cfg.pairs.push(removed);
    cfg.save(&data).unwrap();
    *runner_cfg.lock().await = cfg;
    runner.cycle(false).await;
    assert!(
        fake.list_calls() > lists_after_first,
        "re-added pair must re-list fresh from Drive"
    );
    assert!(dir.path().join("mirror/while_removed.txt").exists());
}

#[tokio::test]
async fn legacy_drive_tree_without_full_list_timestamp_triggers_full_list() {
    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "a.txt", b"a", "Alice");
    let remote = WithChanges {
        inner: fake.clone(),
        pending: Arc::new(AtomicUsize::new(0)),
    };
    let runner = Runner::new(data.clone(), remote);
    runner.cycle(false).await;
    assert!(dir.path().join("mirror/a.txt").exists());

    let tree_path = data.join("drive-tree.json");
    let mut raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&tree_path).unwrap()).unwrap();
    raw.as_object_mut().unwrap().remove("last_full_list_ms");
    raw.as_object_mut().unwrap().remove("tracked_roots");
    std::fs::write(&tree_path, serde_json::to_vec(&raw).unwrap()).unwrap();
    let lists_before = fake.list_calls();
    let restarted = Runner::new(
        data,
        WithChanges {
            inner: fake.clone(),
            pending: Arc::new(AtomicUsize::new(0)),
        },
    );
    restarted.cycle(false).await;
    assert!(
        fake.list_calls() > lists_before,
        "legacy drive-tree without last_full_list_ms must trigger a full listing"
    );
}

#[tokio::test]
async fn error_pair_waits_for_drive_check_instead_of_local_pass() {
    #[derive(Clone)]
    struct FlakyDownload {
        inner: FakeRemote,
        fail: Arc<std::sync::atomic::AtomicBool>,
        downloads: Arc<AtomicUsize>,
    }
    impl ChangeFeed for FlakyDownload {
        async fn start_token(&self) -> Result<String, RemoteError> {
            Ok(self.inner.start_token())
        }
        async fn changes_list(&self, t: &str) -> Result<(Vec<Change>, String), RemoteError> {
            Ok(self.inner.changes_since(t))
        }
        async fn folder_path(&self, _id: &str) -> Result<Vec<String>, RemoteError> {
            Ok(vec!["My Drive".into(), "Shared".into()])
        }
    }
    impl Remote for FlakyDownload {
        async fn get_file(&self, id: &str) -> Result<RemoteFile, RemoteError> {
            self.inner.get_file(id).await
        }
        async fn list_children(&self, id: &str) -> Result<Vec<RemoteFile>, RemoteError> {
            self.inner.list_children(id).await
        }
        async fn download_to(&self, id: &str, dest: &Path) -> Result<(), RemoteError> {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            if self.fail.load(Ordering::SeqCst) {
                return Err(RemoteError::Network("temporary failure".into()));
            }
            self.inner.download_to(id, dest).await
        }
        async fn create_folder(&self, p: &str, n: &str, props: &Props) -> Result<RemoteFile, RemoteError> {
            self.inner.create_folder(p, n, props).await
        }
        async fn upload(
            &self,
            p: &str,
            n: &str,
            l: &Path,
            m: i64,
            props: &Props,
        ) -> Result<RemoteFile, RemoteError> {
            self.inner.upload(p, n, l, m, props).await
        }
        async fn update(
            &self,
            id: &str,
            l: &Path,
            m: i64,
            props: &Props,
        ) -> Result<RemoteFile, RemoteError> {
            self.inner.update(id, l, m, props).await
        }
        async fn trash(&self, id: &str, p: Option<&str>) -> Result<(), RemoteError> {
            self.inner.trash(id, p).await
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let data = one_pair(dir.path());
    let fake = FakeRemote::new();
    fake.web_put(ROOT, "bad.txt", b"hello", "Alice");
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let downloads = Arc::new(AtomicUsize::new(0));
    let runner = Runner::new(
        data,
        FlakyDownload {
            inner: fake,
            fail: Arc::clone(&fail),
            downloads: Arc::clone(&downloads),
        },
    );
    runner.cycle(false).await;
    assert_eq!(runner.status()["p1"].state, "error");
    let after_first = downloads.load(Ordering::SeqCst);
    assert!(after_first >= 1);

    // Local pass must NOT retry an errored pair every 3 seconds.
    runner.local_pass().await;
    assert_eq!(downloads.load(Ordering::SeqCst), after_first);

    // Next Drive check retries and succeeds.
    fail.store(false, Ordering::SeqCst);
    runner.cycle(false).await;
    assert_eq!(runner.status()["p1"].state, "idle");
    assert!(dir.path().join("mirror/bad.txt").exists());
}
