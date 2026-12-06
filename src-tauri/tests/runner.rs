//! PERF-001 (docs/test-catalogue.md): an idle check uses the changes feed and does not list Drive.
#![allow(missing_docs, clippy::unwrap_used)]

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use gd_sync_lib::runner::{ChangeFeed, Runner};
use gds_core::config::{Config, PairConfig};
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
