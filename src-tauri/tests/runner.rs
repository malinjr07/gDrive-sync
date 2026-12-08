//! PERF-001 (docs/test-catalogue.md): an idle check uses the changes feed and does not list Drive.
//! PERF-007: progress refreshes are throttled and cleared. UI-013: activity paging.
#![allow(missing_docs, clippy::unwrap_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gd_sync_lib::runner::{ChangeFeed, Runner};
use gds_core::config::{Config, PairConfig};
use gds_core::engine::{Action, Event};
use gds_core::remote::{Props, Remote, RemoteError, RemoteFile};
use gds_core::testing::{FakeRemote, ROOT};

#[derive(Clone)]
struct WithChanges {
    inner: FakeRemote,
    pending: Arc<AtomicUsize>,
}

impl ChangeFeed for WithChanges {
    async fn start_token(&self) -> Result<String, RemoteError> {
        Ok("t0".into())
    }
    async fn changes_since(&self, _t: &str) -> Result<(usize, String), RemoteError> {
        Ok((self.pending.swap(0, Ordering::SeqCst), "t1".into()))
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
        remote_id: ROOT.into(),
        remote_name: "Shared".into(),
        remote_owner: None,
        local_path: dir.path().join("mirror"),
        enabled: true,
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
        remote_id: ROOT.into(),
        remote_name: "Shared".into(),
        remote_owner: None,
        local_path: dir.path().join("mirror"),
        enabled: true,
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
