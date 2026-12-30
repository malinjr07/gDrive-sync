//! The background loop: checks every enabled pair on a timer or on demand,
//! keeps per-pair status and the activity log.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gds_core::clock::{self, SystemClock};
use gds_core::config::{Config, Missing, MissingSide, PairConfig};

use crate::conflicts::{ConflictRecord, ConflictStore};
use gds_core::engine::{
    Action, Event, Progress, ProgressSink, Stage, SyncError, SyncResult, Syncer, TransferLimits,
};
use gds_core::names::Os;
use gds_core::recovery::clean_recovery;
use gds_core::remote::{Change, Remote, RemoteError};
use gds_core::remote_index::{Indexed, RemoteIndex};
use gds_core::state::PairState;
use gds_drive::client::{DriveClient, TokenProvider};
use serde::{Deserialize, Serialize};

/// Drive's change log: what changed since the last check, item by item.
pub trait ChangeFeed: Send + Sync {
    /// Current position of the feed.
    fn start_token(&self) -> impl Future<Output = Result<String, RemoteError>> + Send;
    /// The changes since `token`, with each item's details, and the new position.
    fn changes_list(
        &self,
        token: &str,
    ) -> impl Future<Output = Result<(Vec<Change>, String), RemoteError>> + Send;
    /// Where a Drive folder sits, top first (e.g. My Drive › Work › Reels).
    fn folder_path(&self, id: &str) -> impl Future<Output = Result<Vec<String>, RemoteError>> + Send;
}

impl<T: TokenProvider + 'static> ChangeFeed for DriveClient<T> {
    async fn start_token(&self) -> Result<String, RemoteError> {
        self.changes_start_token().await
    }
    async fn changes_list(&self, token: &str) -> Result<(Vec<Change>, String), RemoteError> {
        DriveClient::changes_list(self, token).await
    }
    async fn folder_path(&self, id: &str) -> Result<Vec<String>, RemoteError> {
        DriveClient::folder_path(self, id).await
    }
}

/// Shown in the UI for each pair.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairStatus {
    /// `idle`, `syncing`, `error`, `paused` or `waiting`.
    pub state: String,
    /// When the last successful sync finished (Unix ms).
    pub last_sync_ms: Option<i64>,
    /// Why the last run stopped, or a summary of per-file errors.
    pub last_error: Option<String>,
    /// Counts from the last run.
    pub last: SyncResult,
    /// How far the current run has got (only while syncing).
    #[serde(default)]
    pub progress: Option<Progress>,
}

/// One page of the activity list, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityPage {
    /// Events on this page.
    pub events: Vec<Event>,
    /// Events kept in total (for the page count).
    pub total: usize,
}

/// Events kept in memory for the Activity tab (older ones stay in the log file).
pub const MAX_EVENTS: usize = 3000;
/// Least time between two progress-driven UI refreshes.
const PROGRESS_EVERY: Duration = Duration::from_millis(700);
/// How long after a local check finishes the next one starts (SCALE-008).
pub const LOCAL_CHECK_EVERY: Duration = Duration::from_secs(3);
/// How often every Drive folder is listed again in full, in case the saved Drive
/// tree missed something (SCALE-009). Between full listings Drive's change log
/// keeps it current.
pub const FULL_LIST_EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// Least time between two saves of the Drive tree to disk.
const INDEX_SAVE_EVERY: Duration = Duration::from_secs(300);

/// Where an account's Drive tree is saved.
fn index_file(data_dir: &Path, account: Option<&str>) -> PathBuf {
    match account {
        Some(a) => {
            let safe: String = a
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            data_dir.join(format!("drive-tree-{safe}.json"))
        }
        None => data_dir.join("drive-tree.json"),
    }
}

/// When a file was last written, and its size: tells whether it changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp(Option<(std::time::SystemTime, u64)>);

impl FileStamp {
    fn of(path: &Path) -> Self {
        Self(
            fs::metadata(path)
                .ok()
                .map(|m| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len())),
        )
    }
}

/// In-memory activity ring plus an append-only JSON-lines file.
pub struct EventLog {
    events: Mutex<VecDeque<Event>>,
    /// "Skipped" notices already shown, so a full re-check does not repeat them (UI-015).
    seen_warns: Mutex<HashSet<String>>,
    path: PathBuf,
}

/// Most remembered "Skipped" notices (keeps memory bounded on huge trees).
const MAX_SEEN_WARNS: usize = 200_000;

fn warn_key(e: &Event) -> Option<String> {
    (e.action == Action::Warn).then(|| {
        format!(
            "{}\u{1}{}\u{1}{}",
            e.pair,
            e.path,
            e.detail.as_deref().unwrap_or("")
        )
    })
}

impl EventLog {
    fn open(path: PathBuf) -> Self {
        let mut events = VecDeque::new();
        if let Ok(text) = fs::read_to_string(&path) {
            for line in text
                .lines()
                .rev()
                .take(MAX_EVENTS)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
            {
                if let Ok(e) = serde_json::from_str::<Event>(line) {
                    events.push_back(e);
                }
            }
        }
        let seen_warns = events.iter().filter_map(warn_key).collect();
        Self {
            events: Mutex::new(events),
            seen_warns: Mutex::new(seen_warns),
            path,
        }
    }

    /// Records one event.
    pub fn push(&self, e: Event) {
        if let Some(k) = warn_key(&e) {
            let fresh = self.seen_warns.lock().is_ok_and(|mut g| {
                if g.len() >= MAX_SEEN_WARNS {
                    g.clear();
                }
                g.insert(k)
            });
            if !fresh {
                return;
            }
        }
        if let Ok(line) = serde_json::to_string(&e) {
            if fs::metadata(&self.path).is_ok_and(|m| m.len() > 5 * 1024 * 1024) {
                let mut old = self.path.clone().into_os_string();
                old.push(".1");
                let _ = fs::rename(&self.path, PathBuf::from(old));
            }
            if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&self.path) {
                let _ = writeln!(f, "{line}");
            }
        }
        if let Ok(mut g) = self.events.lock() {
            g.push_back(e);
            while g.len() > MAX_EVENTS {
                g.pop_front();
            }
        }
    }

    /// Newest first.
    pub fn recent(&self, limit: usize) -> Vec<Event> {
        self.page(0, limit).events
    }

    /// `limit` events after skipping the `offset` newest (UI-013).
    pub fn page(&self, offset: usize, limit: usize) -> ActivityPage {
        self.events
            .lock()
            .map(|g| ActivityPage {
                events: g.iter().rev().skip(offset).take(limit).cloned().collect(),
                total: g.len(),
            })
            .unwrap_or_default()
    }
}

type Callback = Arc<dyn Fn() + Send + Sync>;
type Statuses = Arc<Mutex<HashMap<String, PairStatus>>>;
type Predicate = Box<dyn Fn() -> bool + Send + Sync>;

/// What every account's runner shares: one activity list, one conflict list and one
/// status table, so the UI sees all accounts together.
#[derive(Clone)]
pub struct Shared {
    log: Arc<EventLog>,
    conflicts: Arc<ConflictStore>,
    status: Statuses,
}

impl Shared {
    /// Opens the activity log and the conflict list in `data_dir`.
    #[must_use]
    pub fn open(data_dir: &Path, pairs: &[PairConfig]) -> Self {
        Self {
            log: Arc::new(EventLog::open(data_dir.join("activity.log"))),
            conflicts: Arc::new(ConflictStore::open(data_dir, pairs)),
            status: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Conflicts waiting for the user.
    #[must_use]
    pub fn conflicts(&self) -> Arc<ConflictStore> {
        Arc::clone(&self.conflicts)
    }

    /// Status of every pair of every account.
    #[must_use]
    pub fn status(&self) -> HashMap<String, PairStatus> {
        self.status.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// One page of activity, newest first.
    #[must_use]
    pub fn activity_page(&self, offset: usize, limit: usize) -> ActivityPage {
        self.log.page(offset, limit)
    }

    /// Records an app-level event.
    pub fn note(&self, e: Event) {
        self.log.push(e);
    }
}

/// Runs sync cycles for all pairs.
pub struct Runner<R> {
    data_dir: PathBuf,
    remote: R,
    cfg: Arc<tokio::sync::Mutex<Config>>,
    status: Statuses,
    log: Arc<EventLog>,
    conflicts: Arc<ConflictStore>,
    /// The saved Drive tree of the mirrored folders and its change-log position.
    index: Arc<Mutex<RemoteIndex>>,
    index_path: Mutex<PathBuf>,
    /// When Drive's change log was last read and last saved.
    last_poll: Mutex<Option<Instant>>,
    last_index_save: Mutex<Option<Instant>>,
    /// Each pair's sync state as last read, with the file stamp it was read at, so
    /// a local check every few seconds does not re-read it (SCALE-008).
    baselines: Mutex<HashMap<String, (FileStamp, Arc<PairState>)>>,
    last_clean: Mutex<Option<Instant>>,
    busy: tokio::sync::Mutex<()>,
    wake: tokio::sync::Notify,
    force: AtomicBool,
    signed_in: Predicate,
    on_change: Callback,
    /// The account whose folders this runner syncs; `None` syncs every folder.
    account: Option<String>,
}

/// Which side a run's error says is gone, if any.
fn missing_side(e: &SyncError) -> Option<MissingSide> {
    match e {
        SyncError::LocalMissing(_) => Some(MissingSide::Local),
        SyncError::RemoteMissing => Some(MissingSide::Drive),
        SyncError::NoEditAccess => Some(MissingSide::DriveAccess),
        _ => None,
    }
}

/// The machine's name, for the default device name.
#[must_use]
pub fn host_name() -> String {
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(v) = std::env::var(var) {
            if !v.trim().is_empty() {
                return v.trim().to_string();
            }
        }
    }
    fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "this-computer".into())
}

impl<R: Remote + ChangeFeed + Clone + 'static> Runner<R> {
    /// Loads (or creates) the config in `data_dir`.
    ///
    /// # Panics
    /// If the config file exists but is damaged (tests only; the app uses [`Runner::with_config`]).
    #[must_use]
    #[allow(clippy::expect_used)]
    pub fn new(data_dir: PathBuf, remote: R) -> Self {
        let cfg = Config::load_or_init(&data_dir, &host_name()).expect("config loads");
        Self::with_config(data_dir, remote, Arc::new(tokio::sync::Mutex::new(cfg)))
    }

    /// Uses a config shared with the IPC commands.
    #[must_use]
    pub fn with_config(data_dir: PathBuf, remote: R, cfg: Arc<tokio::sync::Mutex<Config>>) -> Self {
        let pairs = cfg.try_lock().map(|c| c.pairs.clone()).unwrap_or_default();
        let shared = Shared::open(&data_dir, &pairs);
        Self::with_shared(data_dir, remote, cfg, shared)
    }

    /// Like [`Runner::with_config`], sharing the activity, conflicts and status with
    /// the runners of the other accounts.
    #[must_use]
    pub fn with_shared(
        data_dir: PathBuf,
        remote: R,
        cfg: Arc<tokio::sync::Mutex<Config>>,
        shared: Shared,
    ) -> Self {
        Self::with_shared_for(data_dir, remote, cfg, shared, None)
    }

    /// Like [`Runner::with_shared`], scoped to one account from the start so only
    /// that account's saved Drive tree is loaded from disk (ACCT-010).
    #[must_use]
    pub fn with_shared_for(
        data_dir: PathBuf,
        remote: R,
        cfg: Arc<tokio::sync::Mutex<Config>>,
        shared: Shared,
        account: Option<&str>,
    ) -> Self {
        let tree = index_file(&data_dir, account);
        Self {
            conflicts: shared.conflicts,
            index: Arc::new(Mutex::new(RemoteIndex::load(&tree))),
            index_path: Mutex::new(tree),
            data_dir,
            remote,
            cfg,
            status: shared.status,
            log: shared.log,
            last_poll: Mutex::new(None),
            last_index_save: Mutex::new(None),
            baselines: Mutex::new(HashMap::new()),
            last_clean: Mutex::new(None),
            busy: tokio::sync::Mutex::new(()),
            wake: tokio::sync::Notify::new(),
            force: AtomicBool::new(false),
            signed_in: Box::new(|| true),
            on_change: Arc::new(|| {}),
            account: account.map(str::to_string),
        }
    }

    /// Makes this runner sync only the folders of one Google account (ACCT-010).
    #[must_use]
    pub fn account(mut self, id: &str) -> Self {
        self.account = Some(id.to_string());
        let path = index_file(&self.data_dir, Some(id));
        if let Ok(mut g) = self.index.lock() {
            *g = RemoteIndex::load(&path);
        }
        if let Ok(mut g) = self.index_path.lock() {
            *g = path;
        }
        self
    }

    /// Whether this runner is the one that syncs `p`.
    fn owns(&self, p: &PairConfig) -> bool {
        self.account.as_deref().is_none_or(|a| a == p.account_id)
    }

    /// Sets how to tell whether the user is signed in.
    #[must_use]
    pub fn signed_in(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.signed_in = Box::new(f);
        self
    }

    /// Called whenever status or activity changes (the app tells the UI to refresh).
    #[must_use]
    pub fn on_change(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_change = Arc::new(f);
        self
    }

    /// The shared config.
    #[must_use]
    pub fn config(&self) -> Arc<tokio::sync::Mutex<Config>> {
        Arc::clone(&self.cfg)
    }

    /// Status of every pair.
    #[must_use]
    pub fn status(&self) -> HashMap<String, PairStatus> {
        self.status.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Recent activity, newest first.
    #[must_use]
    pub fn events(&self, limit: usize) -> Vec<Event> {
        self.log.recent(limit)
    }

    /// Conflicts waiting for the user (UI-019).
    #[must_use]
    pub fn conflicts(&self) -> Arc<ConflictStore> {
        Arc::clone(&self.conflicts)
    }

    /// One page of activity, newest first.
    #[must_use]
    pub fn activity_page(&self, offset: usize, limit: usize) -> ActivityPage {
        self.log.page(offset, limit)
    }

    /// Progress receiver for one pair: stores the latest report in its status and
    /// tells the UI at most every [`PROGRESS_EVERY`], or at once when the stage changes.
    fn progress_sink(&self, id: &str) -> ProgressSink {
        let status = Arc::clone(&self.status);
        let notify = Arc::clone(&self.on_change);
        let id = id.to_string();
        let last: Mutex<(Option<Instant>, Option<Stage>)> = Mutex::new((None, None));
        Arc::new(move |p: Progress| {
            let stage = p.stage;
            if let Ok(mut g) = status.lock() {
                if let Some(s) = g.get_mut(&id) {
                    s.progress = Some(p);
                }
            }
            let due = last.lock().is_ok_and(|mut l| {
                let due = l.1 != Some(stage) || l.0.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY);
                if due {
                    *l = (Some(Instant::now()), Some(stage));
                }
                due
            });
            if due {
                notify();
            }
        })
    }

    /// Records an app-level event (sign-in, errors outside a sync run).
    pub fn note(&self, e: Event) {
        self.log.push(e);
        (self.on_change)();
    }

    /// Asks for an immediate full sync of every pair.
    pub fn sync_now(&self) {
        self.force.store(true, Ordering::SeqCst);
        self.wake.notify_one();
    }

    fn set_status(&self, id: &str, f: impl FnOnce(&mut PairStatus)) {
        if let Ok(mut g) = self.status.lock() {
            let s = g.entry(id.to_string()).or_insert_with(|| PairStatus {
                state: "idle".into(),
                ..PairStatus::default()
            });
            f(s);
        }
        (self.on_change)();
    }

    /// Loops forever: checks this computer's folders [`LOCAL_CHECK_EVERY`] after the
    /// last check finished, and Drive's change log every `interval_secs` (SCALE-008).
    /// "Sync now" and other wake-ups check both at once.
    pub async fn run_forever(self: Arc<Self>) {
        self.force.store(true, Ordering::SeqCst);
        loop {
            let force = self.force.swap(false, Ordering::SeqCst);
            let secs = self.cfg.lock().await.interval_secs.max(10);
            let drive_due = force
                || self
                    .last_poll
                    .lock()
                    .ok()
                    .and_then(|g| *g)
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(u64::from(secs)));
            self.check(force, drive_due).await;
            tokio::select! {
                () = tokio::time::sleep(LOCAL_CHECK_EVERY) => {}
                () = self.wake.notified() => {}
            }
        }
    }

    /// One pass over all pairs that also reads Drive's change log. With `force`,
    /// every enabled pair is synced.
    pub async fn cycle(&self, force: bool) {
        self.check(force, true).await;
    }

    /// One pass over this computer's folders only, as the background loop does
    /// between Drive checks: no call to Drive unless something changed locally.
    pub async fn local_pass(&self) {
        self.check(false, false).await;
    }

    /// Reads Drive's change log into the saved Drive tree. Returns the mirrored
    /// folders with something new on Drive, or `None` when every folder has to be
    /// looked at (first run, a full listing is due, drift was detected, or the log
    /// could not be used).
    async fn poll_drive(&self, roots: &HashSet<&str>) -> Option<BTreeSet<String>> {
        // With no mirrored folders, do not advance the change-log position (doing so
        // would skip additions/updates for folders added right afterwards).
        if roots.is_empty() {
            if let Ok(mut g) = self.last_poll.lock() {
                *g = Some(Instant::now());
            }
            if let Ok(mut g) = self.index.lock() {
                let _ = g.ensure_roots(roots);
            }
            return Some(BTreeSet::new());
        }
        let now_ms = clock::to_ms(std::time::SystemTime::now());
        let max_age_ms = i64::try_from(FULL_LIST_EVERY.as_millis()).unwrap_or(i64::MAX);
        let (token, full_due) = match self.index.lock() {
            Ok(g) => (g.token.clone(), g.needs_full_list(now_ms, max_age_ms)),
            Err(_) => (None, true),
        };
        let Some(token) = token.filter(|_| !full_due) else {
            // Start from the current position *before* listing, so nothing that
            // changes while the folders are listed is missed.
            let t = self.remote.start_token().await.ok();
            if t.is_some() {
                if let Ok(mut g) = self.last_poll.lock() {
                    *g = Some(Instant::now());
                }
            }
            tracing::info!(
                roots = roots.len(),
                has_token = t.is_some(),
                "starting full Drive folder listing"
            );
            if let Ok(mut g) = self.index.lock() {
                g.clear();
                g.token = t;
                g.mark_full_list(roots, now_ms);
            }
            return None;
        };
        match self.remote.changes_list(&token).await {
            Ok((changes, next)) => {
                if let Ok(mut g) = self.last_poll.lock() {
                    *g = Some(Instant::now());
                }
                let mut g = self.index.lock().ok()?;
                let added = g.ensure_roots(roots);
                let applied = g.apply(&changes, roots);
                let mut woke = applied.roots;
                woke.extend(added.clone());
                g.token = Some(next.clone());
                tracing::debug!(
                    changes = changes.len(),
                    woke = woke.len(),
                    added_roots = added.len(),
                    unchanged = applied.unchanged,
                    elsewhere = applied.elsewhere,
                    next_token = %next,
                    "applied Drive change log"
                );
                Some(woke)
            }
            // Offline right after boot: leave `last_poll` alone so the next local tick retries promptly.
            Err(e @ RemoteError::Network(_)) => {
                tracing::warn!("Drive change log check failed (network; will retry promptly): {e}");
                Some(BTreeSet::new())
            }
            // Drive busy or signed out: try again at the next poll interval.
            Err(e @ (RemoteError::RateLimited(_) | RemoteError::Auth(_))) => {
                if let Ok(mut g) = self.last_poll.lock() {
                    *g = Some(Instant::now());
                }
                tracing::warn!("Drive change log check failed (will retry): {e}");
                Some(BTreeSet::new())
            }
            // The position is no longer usable: start over with a full listing.
            Err(e) => {
                tracing::warn!("Drive change log position reset; starting full listing: {e}");
                let t = self.remote.start_token().await.ok();
                if t.is_some() {
                    if let Ok(mut g) = self.last_poll.lock() {
                        *g = Some(Instant::now());
                    }
                }
                if let Ok(mut g) = self.index.lock() {
                    g.clear();
                    g.token = t;
                    g.mark_full_list(roots, now_ms);
                }
                None
            }
        }
    }

    /// Whether `p` changed on this computer since its last sync. The pair's saved
    /// state is read again only when its file changed.
    fn local_changed(&self, syncer: &Syncer<Indexed<R>>, p: &PairConfig) -> bool {
        let path = PairState::path_for(&self.data_dir, &p.id);
        let stamp = FileStamp::of(&path);
        let cached = self.baselines.lock().ok().and_then(|g| {
            g.get(&p.id)
                .filter(|(s, _)| *s == stamp)
                .map(|(_, st)| Arc::clone(st))
        });
        let st = match cached {
            Some(st) => st,
            None => {
                let Ok(st) = PairState::load(&path) else {
                    return true;
                };
                let st = Arc::new(st);
                if let Ok(mut g) = self.baselines.lock() {
                    g.insert(p.id.clone(), (stamp, Arc::clone(&st)));
                }
                st
            }
        };
        syncer.local_differs(p, &st)
    }

    /// Saves the Drive tree when it changed, at most every few minutes.
    fn save_index(&self, now: bool) {
        let due = now
            || self
                .last_index_save
                .lock()
                .ok()
                .and_then(|g| *g)
                .is_none_or(|t| t.elapsed() >= INDEX_SAVE_EVERY);
        if !due {
            return;
        }
        let path = self.index_path.lock().map(|g| g.clone()).unwrap_or_default();
        if let Ok(mut g) = self.index.lock() {
            if g.is_dirty() {
                if let Err(e) = g.save(&path) {
                    tracing::warn!("could not save the Drive folder tree: {e}");
                }
            }
        }
        if let Ok(mut g) = self.last_index_save.lock() {
            *g = Some(Instant::now());
        }
    }

    /// One pass over all pairs. Local folders are always checked; Drive's change
    /// log only when `drive_due`. A pair syncs when something changed on its side
    /// of things, and every sync takes Drive's folders from the saved tree.
    async fn check(&self, force: bool, drive_due: bool) {
        let _busy = self.busy.lock().await;
        let cfg = self.cfg.lock().await.clone();
        let pairs: Vec<PairConfig> = cfg.pairs.iter().filter(|p| self.owns(p)).cloned().collect();
        if !(self.signed_in)() {
            let msg = self.signed_out_message(&cfg);
            for p in &pairs {
                self.set_status(&p.id, |s| {
                    s.state = "waiting".into();
                    s.last_error = Some(msg.clone());
                    s.progress = None;
                });
            }
            return;
        }
        if cfg.paused {
            for p in &pairs {
                self.set_status(&p.id, |s| {
                    s.state = "paused".into();
                    s.progress = None;
                });
            }
            return;
        }
        self.clean_recovery_hourly(&cfg);

        // On startup / manual sync, mark eligible pairs as syncing right away so the
        // UI doesn't stay on "Up to date" while OAuth refresh and Drive's change log run.
        if force {
            for p in &pairs {
                if p.enabled && p.missing.is_none() {
                    self.set_status(&p.id, |s| s.state = "syncing".into());
                }
            }
        }

        // Which pairs have something new on Drive: `None` means all of them.
        let mut woke: Option<BTreeSet<String>> = Some(BTreeSet::new());
        let mut save_now = force;
        if drive_due {
            let roots: HashSet<&str> = pairs.iter().map(|p| p.remote_id.as_str()).collect();
            woke = self.poll_drive(&roots).await;
            if woke.is_none() {
                save_now = true;
            }
        }
        if force {
            woke = None;
        }
        let remote_dirty = |p: &PairConfig| woke.as_ref().is_none_or(|w| w.contains(&p.remote_id));

        let sink = Arc::clone(&self.log);
        let conflicts = Arc::clone(&self.conflicts);
        let mut syncer = Syncer {
            remote: Indexed::new(self.remote.clone(), Arc::clone(&self.index)),
            device_id: cfg.device_id.clone(),
            device_name: cfg.device_name.clone(),
            recovery_root: cfg.recovery_path.clone(),
            state_dir: self.data_dir.clone(),
            settle: Duration::from_secs(3),
            os: Os::current(),
            clock: Arc::new(SystemClock),
            log: Arc::new(move |e| {
                if let Some(r) = ConflictRecord::from_event(&e) {
                    conflicts.add(r);
                }
                sink.push(e);
            }),
            limits: TransferLimits {
                files: cfg.parallel_files.max(1) as usize,
                bytes: u64::from(cfg.parallel_mb.max(1)) * 1024 * 1024,
                hard_cap: 100,
            },
            progress: None,
            // Exceptions added while a run is going apply at once (EXC-041). If the
            // settings are busy being saved, the run checks again at the next item.
            live_excludes: Some({
                let cfg = Arc::clone(&self.cfg);
                Arc::new(move |id: &str, current: &[gds_core::exclude::ExcludeRule]| {
                    let c = cfg.try_lock().ok()?;
                    let now = &c.pairs.iter().find(|p| p.id == id)?.excludes;
                    (now.as_slice() != current).then(|| now.clone())
                })
            }),
        };

        for p in &pairs {
            if !p.enabled {
                self.set_status(&p.id, |s| s.state = "paused".into());
                continue;
            }
            if let Some(m) = &p.missing {
                if self.still_missing(p, m.side).await {
                    self.set_status(&p.id, |s| {
                        s.state = "missing".into();
                        s.last_error = Some(m.message.clone());
                        s.progress = None;
                    });
                    continue;
                }
                // The folder is back where it was (disk plugged in again, restored
                // from the Drive trash, access given back): carry on.
                self.set_missing(&p.id, None).await;
                self.note_pair(p, Action::Resumed, "The folder is back; mirroring resumed.");
                self.set_status(&p.id, |s| {
                    s.state = "waiting".into();
                    s.last_error = None;
                });
            }
            let st = self.status().get(&p.id).cloned().unwrap_or_default();
            // A folder that ended in an error is retried with the Drive checks, not
            // every few seconds.
            let needed = remote_dirty(p)
                || st.last_sync_ms.is_none()
                || if st.state != "idle" {
                    drive_due
                } else {
                    self.local_changed(&syncer, p)
                };
            if !needed {
                continue;
            }
            self.set_status(&p.id, |s| s.state = "syncing".into());
            syncer.progress = Some(self.progress_sink(&p.id));
            let result = syncer.sync_pair(p).await;
            self.set_status(&p.id, |s| s.progress = None);
            if let Ok(mut g) = self.index.lock() {
                if g.drift {
                    tracing::warn!(
                        pair = %p.remote_name,
                        "cached Drive tree disagreed with live file metadata; scheduling full Drive listing"
                    );
                    g.schedule_full_list();
                    save_now = true;
                }
            }
            if result.is_ok() && (remote_dirty(p) || p.remote_path.is_empty()) {
                self.refresh_path(p).await;
            }
            match result {
                Ok(res) => {
                    let errors = res.errors;
                    self.set_status(&p.id, |s| {
                        s.last = res;
                        s.last_sync_ms = Some(clock::to_ms(std::time::SystemTime::now()));
                        if errors > 0 {
                            s.state = "error".into();
                            s.last_error = Some(format!(
                                "{errors} file(s) could not be synced; see Activity. They will be retried."
                            ));
                        } else {
                            s.state = "idle".into();
                            s.last_error = None;
                        }
                    });
                }
                Err(e) if missing_side(&e).is_some() => {
                    let side = missing_side(&e).unwrap_or(MissingSide::Local);
                    let msg = e.to_string();
                    self.set_missing(
                        &p.id,
                        Some(Missing {
                            side,
                            since_ms: clock::to_ms(std::time::SystemTime::now()),
                            message: msg.clone(),
                        }),
                    )
                    .await;
                    self.note_pair(p, Action::Missing, &msg);
                    self.set_status(&p.id, |s| {
                        s.state = "missing".into();
                        s.last_error = Some(msg);
                    });
                }
                Err(e) => {
                    let msg = e.to_string();
                    if st.last_error.as_deref() != Some(msg.as_str()) {
                        self.log.push(Event {
                            time_ms: clock::to_ms(std::time::SystemTime::now()),
                            pair: p.remote_name.clone(),
                            action: Action::Error,
                            path: String::new(),
                            device: None,
                            detail: Some(msg.clone()),
                            conflict: None,
                        });
                    }
                    self.set_status(&p.id, |s| {
                        s.state = "error".into();
                        s.last_error = Some(msg);
                    });
                }
            }
        }
        self.save_index(save_now);
    }

    /// What a waiting folder says while its account is signed out.
    fn signed_out_message(&self, cfg: &Config) -> String {
        let acct = self.account.as_deref().and_then(|id| cfg.account(id));
        match acct {
            Some(a) if a.disconnected && !a.email.is_empty() => {
                format!("{} is disconnected. Add the account again to carry on.", a.email)
            }
            Some(a) if !a.email.is_empty() => {
                format!("Sign in to {} again to carry on syncing.", a.email)
            }
            _ => "Sign in to Google to start syncing.".into(),
        }
    }

    /// Whether a paused pair's folder is still gone (PAIR-009). Network trouble
    /// counts as "still gone", so a pair never resumes on a guess.
    async fn still_missing(&self, p: &PairConfig, side: MissingSide) -> bool {
        match side {
            MissingSide::Local => !p.local_path.is_dir(),
            MissingSide::Drive | MissingSide::DriveAccess => !matches!(
                self.remote.get_file(&p.remote_id).await,
                Ok(f) if f.is_folder() && !f.trashed && f.can_add_children
            ),
        }
    }

    /// Updates the Drive path (and name) shown for a pair, e.g. after the folder was
    /// moved or renamed on Drive (PAIR-013). Failures just keep the old path.
    async fn refresh_path(&self, p: &PairConfig) {
        let Ok(path) = self.remote.folder_path(&p.remote_id).await else {
            return;
        };
        if path.is_empty() || path == p.remote_path {
            return;
        }
        let mut cfg = self.cfg.lock().await;
        let mut draft = cfg.clone();
        let Some(q) = draft
            .pairs
            .iter_mut()
            .find(|q| q.id == p.id && q.remote_id == p.remote_id)
        else {
            return;
        };
        if let Some(name) = path.last() {
            q.remote_name.clone_from(name);
        }
        q.remote_path = path;
        if draft.save(&self.data_dir).is_ok() {
            *cfg = draft;
        }
    }

    /// Records (or clears) a missing folder in the saved config, so the pause
    /// survives a restart.
    async fn set_missing(&self, id: &str, m: Option<Missing>) {
        let mut cfg = self.cfg.lock().await;
        let mut draft = cfg.clone();
        if let Some(p) = draft.pairs.iter_mut().find(|p| p.id == id) {
            if p.missing == m {
                return;
            }
            p.missing = m;
        }
        if draft.save(&self.data_dir).is_ok() {
            *cfg = draft;
        }
    }

    fn note_pair(&self, p: &PairConfig, action: Action, msg: &str) {
        self.log.push(Event {
            time_ms: clock::to_ms(std::time::SystemTime::now()),
            pair: p.remote_name.clone(),
            action,
            path: String::new(),
            device: None,
            detail: Some(msg.to_string()),
            conflict: None,
        });
    }

    fn clean_recovery_hourly(&self, cfg: &Config) {
        let due = self
            .last_clean
            .lock()
            .map(|g| g.is_none_or(|t| t.elapsed() > Duration::from_secs(3600)))
            .unwrap_or(false);
        if !due {
            return;
        }
        if let Ok(mut g) = self.last_clean.lock() {
            *g = Some(Instant::now());
        }
        let recovery_path = cfg.recovery_path.clone();
        let retention_days = cfg.retention_days;
        let log = Arc::clone(&self.log);
        tokio::task::spawn_blocking(move || {
            let today = chrono::Local::now().date_naive();
            if let Ok(n) = clean_recovery(&recovery_path, retention_days, today) {
                if n > 0 {
                    log.push(Event {
                        time_ms: clock::to_ms(std::time::SystemTime::now()),
                        pair: String::new(),
                        action: Action::Cleanup,
                        path: recovery_path.display().to_string(),
                        device: None,
                        detail: Some(format!(
                            "removed {n} recovery folder(s) older than {retention_days} days"
                        )),
                        conflict: None,
                    });
                }
            }
        });
    }
}
