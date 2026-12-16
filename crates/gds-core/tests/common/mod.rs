//! Shared helpers for gds-core integration tests.
#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::missing_panics_doc
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gds_core::clock::FixedClock;
use gds_core::config::PairConfig;
use gds_core::engine::{Event, SyncError, SyncResult, Syncer, TransferLimits};
use gds_core::names::Os;
use gds_core::testing::{FakeRemote, ROOT};

/// 2026-12-05 12:00:00 UTC: the same calendar day in every time zone from UTC-11 to UTC+11.
pub const CLOCK_START_MS: i64 = 1_796_472_000_000;

pub fn ms_to_time(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap())
}

pub struct Env {
    pub dir: tempfile::TempDir,
    pub remote: FakeRemote,
    pub syncer: Syncer<FakeRemote>,
    pub pair: PairConfig,
    pub events: Arc<Mutex<Vec<Event>>>,
    pub clock: Arc<FixedClock>,
}

impl Env {
    pub fn new(remote: &FakeRemote, device: &str) -> Self {
        Self::with_os(remote, device, Os::current())
    }

    pub fn with_os(remote: &FakeRemote, device: &str, os: Os) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let events: Arc<Mutex<Vec<Event>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let clock = Arc::new(FixedClock::new(ms_to_time(CLOCK_START_MS)));
        let local = dir.path().join("mirror");
        let pair = PairConfig {
            id: "p1".into(),
            account_id: String::new(),
            remote_id: ROOT.into(),
            remote_name: "Shared".into(),
            remote_owner: None,
            remote_path: Vec::new(),
            local_path: local,
            enabled: true,
            missing: None,
            excludes: Vec::new(),
        };
        let syncer = Syncer {
            remote: remote.clone(),
            device_id: format!("{device}-id"),
            device_name: device.to_string(),
            recovery_root: dir.path().join("recovery"),
            state_dir: dir.path().join("data"),
            settle: Duration::ZERO,
            os,
            clock: clock.clone(),
            log: Arc::new(move |e| sink.lock().unwrap().push(e)),
            limits: TransferLimits::default(),
            progress: None,
            live_excludes: None,
        };
        Self {
            dir,
            remote: remote.clone(),
            syncer,
            pair,
            events,
            clock,
        }
    }

    /// Runs a sync and fails the test on any error or per-file error.
    pub async fn sync(&self) -> SyncResult {
        let r = self
            .syncer
            .sync_pair(&self.pair)
            .await
            .unwrap_or_else(|e| panic!("sync failed: {e}"));
        assert_eq!(r.errors, 0, "per-file errors: {:#?}", self.events());
        r
    }

    pub async fn try_sync(&self) -> Result<SyncResult, SyncError> {
        self.syncer.sync_pair(&self.pair).await
    }

    pub fn local(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.pair.local_path.clone(), |p, part| p.join(part))
    }

    /// Writes a local file and sets its modification time.
    pub fn write(&self, rel: &str, text: &str, mtime_ms: i64) {
        self.write_bytes(rel, text.as_bytes(), mtime_ms);
    }

    pub fn write_bytes(&self, rel: &str, bytes: &[u8], mtime_ms: i64) {
        let p = self.local(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, bytes).unwrap();
        set_mtime(&p, mtime_ms);
    }

    pub fn read(&self, rel: &str) -> Option<String> {
        fs::read_to_string(self.local(rel)).ok()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.local(rel).exists()
    }

    pub fn remove(&self, rel: &str) {
        let p = self.local(rel);
        if p.is_dir() {
            fs::remove_dir_all(p).unwrap();
        } else {
            fs::remove_file(p).unwrap();
        }
    }

    /// Every file under the recovery root: relative path (with `/`) -> content.
    pub fn recovery_files(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        walk(&self.syncer.recovery_root, &self.syncer.recovery_root, &mut out);
        out
    }

    pub fn events(&self) -> Vec<Event> {
        self.events.lock().unwrap().clone()
    }

    /// Today's date as the engine will write it in recovery folder names.
    pub fn today(&self) -> String {
        let t: chrono::DateTime<chrono::Local> = ms_to_time(CLOCK_START_MS).into();
        t.format("%Y-%m-%d").to_string()
    }
}

pub fn set_mtime(p: &Path, ms: i64) {
    let f = fs::File::options().write(true).open(p).unwrap();
    f.set_modified(ms_to_time(ms)).unwrap();
}

fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd {
        let e = e.unwrap();
        let p = e.path();
        if p.is_dir() {
            walk(root, &p, out);
        } else {
            let rel = p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            out.insert(rel, fs::read_to_string(&p).unwrap_or_default());
        }
    }
}

/// Builds a RemoteFile-free hour offset helper.
pub const HOUR: i64 = 3_600_000;
pub const MINUTE: i64 = 60_000;
