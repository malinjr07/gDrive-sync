//! The two-way sync engine.
//!
//! Each run compares three things for every path: the local item, the Drive
//! item, and the saved state from the last successful sync. That shows which
//! side changed. When both changed, the newest version wins and the other one
//! is moved to the recovery folder. Nothing is deleted outright: a file deleted
//! on Drive is moved to recovery locally, and a file deleted locally goes to
//! the Drive trash.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::fs;
use std::future::Future;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Poll, Waker};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Local, SecondsFormat, Utc};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};

use crate::clock::{self, Clock};
use crate::config::PairConfig;
use crate::exclude::{ExcludeRule, Excludes};
use crate::ignore_file::{IgnorePatterns, IGNORE_FILE, MAX_IGNORE_BYTES};
use crate::names::{
    base_name, is_ignored, join_rel, key_of, parent_rel, valid_name, Os, LINK_SUFFIX, PART_SUFFIX,
};
use crate::recovery::{move_file, recovery_dest};
use crate::remote::{
    Meter, Props, Remote, RemoteError, RemoteFile, MAX_PROPERTY_BYTES, PROP_DEVICE_ID, PROP_DEVICE_NAME,
    PROP_SYNCED_AT,
};
use crate::state::{PairState, StateEntry, StateError};

/// What happened, for the activity log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// A local file was sent to Drive.
    Upload,
    /// A Drive file was written locally.
    Download,
    /// Both sides changed.
    Conflict,
    /// A version was saved to the recovery folder.
    Recover,
    /// A Drive item was moved to the trash.
    Trash,
    /// A Drive folder was created.
    Mkdir,
    /// Something failed for one item.
    Error,
    /// An item was skipped.
    Warn,
    /// Old recovery folders were removed.
    Cleanup,
    /// The user signed in to Google.
    Signin,
    /// A pair was paused because its folder disappeared.
    Missing,
    /// A paused pair's folder is back (found again or located by the user).
    Resumed,
}

/// One line of the activity log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    /// When it happened (Unix ms).
    pub time_ms: i64,
    /// Drive folder name of the pair.
    pub pair: String,
    /// What happened.
    pub action: Action,
    /// Relative path of the item.
    pub path: String,
    /// Device that made the version being applied.
    #[serde(default)]
    pub device: Option<String>,
    /// Extra detail.
    #[serde(default)]
    pub detail: Option<String>,
    /// For [`Action::Conflict`]: where the version that lost was saved (UI-019).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<ConflictInfo>,
}

/// What the user needs to review a conflict: the newer version stays in the
/// mirrored folder; the older one was saved to the recovery folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictInfo {
    /// The pair's ID.
    pub pair_id: String,
    /// The saved older version.
    pub other_copy: PathBuf,
    /// Device that made the older version.
    pub other_from: String,
}

/// Which device last synced how many files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSeen {
    /// Device name.
    pub name: String,
    /// Files whose current Drive version came from it.
    pub files: usize,
    /// Its newest sync time (Unix ms).
    pub last_sync_ms: Option<i64>,
}

/// Counts for one run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncResult {
    /// Files uploaded.
    pub uploaded: usize,
    /// Files downloaded.
    pub downloaded: usize,
    /// Conflicts resolved.
    pub conflicts: usize,
    /// Versions saved to recovery.
    pub recovered: usize,
    /// Drive items trashed.
    pub trashed_remote: usize,
    /// Items that failed (retried next run).
    pub errors: usize,
    /// Items skipped (names, duplicates, type clashes).
    pub skipped: usize,
    /// Files found on both sides with identical content, matched without any transfer.
    #[serde(default)]
    pub identical: usize,
    /// Files in sync after the run.
    pub files: usize,
    /// Devices that last synced files here, newest first.
    pub devices: Vec<DeviceSeen>,
}

/// Why a whole run stopped.
#[derive(Debug)]
pub enum SyncError {
    /// One side suddenly looks empty or missing; nothing was changed.
    SafetyStop(String),
    /// The Drive folder is gone or trashed.
    RemoteMissing,
    /// The local folder is not at its path although it was synced before.
    LocalMissing(PathBuf),
    /// The user no longer has edit access to the Drive folder.
    NoEditAccess,
    /// Drive failed before any change was made.
    Remote(RemoteError),
    /// Local file system error.
    Io(io::Error),
    /// Saved state could not be read or written.
    State(StateError),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SafetyStop(m) => write!(f, "Safety stop: {m}"),
            Self::RemoteMissing => write!(
                f,
                "The Google Drive folder you are mirroring doesn't exist anymore. It was deleted, \
                 moved to the trash, or is no longer shared with you."
            ),
            Self::LocalMissing(p) => write!(
                f,
                "The folder you are mirroring on this computer doesn't exist anymore at {}. It was \
                 moved, renamed or deleted, or its disk is unplugged.",
                p.display()
            ),
            Self::NoEditAccess => write!(f, "You no longer have edit access to this Drive folder."),
            Self::Remote(e) => write!(f, "{e}"),
            Self::Io(e) => write!(f, "Local folder error: {e}"),
            Self::State(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<RemoteError> for SyncError {
    fn from(e: RemoteError) -> Self {
        Self::Remote(e)
    }
}
impl From<io::Error> for SyncError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
impl From<StateError> for SyncError {
    fn from(e: StateError) -> Self {
        Self::State(e)
    }
}

/// Receives activity events.
pub type EventSink = Arc<dyn Fn(Event) + Send + Sync>;

/// Which part of a run is going on, for the status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Walking the local folder.
    Scanning,
    /// Reading the Drive folder tree.
    Listing,
    /// Creating folders on Drive that only exist locally.
    Folders,
    /// Comparing files to decide what to transfer.
    Checking,
    /// Uploading and downloading.
    Transferring,
}

/// How far a run has got (PERF-007).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// Current stage.
    pub stage: Stage,
    /// Items finished in this stage.
    pub done: u64,
    /// Items known in this stage (may grow while listing).
    pub total: u64,
    /// Bytes finished (transfer stage only).
    pub bytes_done: u64,
    /// Bytes to move in total (transfer stage only).
    pub bytes_total: u64,
    /// Transfers running right now (transfer stage only).
    pub active: usize,
    /// The files being transferred right now, with their progress (UI-018).
    #[serde(default)]
    pub files: Vec<FileProgress>,
    /// The next files waiting to start, at most [`MAX_QUEUED_SHOWN`] (UI-020).
    #[serde(default)]
    pub queued: Vec<FileProgress>,
}

/// Waiting files listed in [`Progress::queued`].
pub const MAX_QUEUED_SHOWN: usize = 200;

/// One file being uploaded or downloaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileProgress {
    /// Path inside the mirrored folder.
    pub path: String,
    /// `true` for an upload, `false` for a download.
    pub upload: bool,
    /// Bytes moved so far.
    pub done: u64,
    /// File size.
    pub total: u64,
}

/// How often per-file progress is reported while transfers run.
const PROGRESS_TICK: Duration = Duration::from_millis(400);

impl Progress {
    fn of(stage: Stage, done: u64, total: u64) -> Self {
        Self {
            stage,
            done,
            total,
            bytes_done: 0,
            bytes_total: 0,
            active: 0,
            files: Vec::new(),
            queued: Vec::new(),
        }
    }
}

/// Receives [`Progress`] updates; called often, so it should be cheap.
pub type ProgressSink = Arc<dyn Fn(Progress) + Send + Sync>;

/// Where a run reads the exceptions the user adds or removes while it is going
/// (EXC-041): given the pair ID and the rules the run uses now, returns the
/// pair's current rules when they differ, or `None` when they are the same (or
/// cannot be read right now).
pub type LiveExcludes = Arc<dyn Fn(&str, &[ExcludeRule]) -> Option<Vec<ExcludeRule>> + Send + Sync>;

fn report(sink: Option<&ProgressSink>, p: Progress) {
    if let Some(f) = sink {
        f(p);
    }
}

/// Most extra identical copies moved to the Drive trash in one run.
const MAX_DUP_TRASH: usize = 500;

/// Two Drive files with the same bytes (both have a checksum and it matches).
fn same_content(a: &RemoteFile, b: &RemoteFile) -> bool {
    !a.is_folder() && !b.is_folder() && a.size == b.size && a.md5.is_some() && a.md5 == b.md5
}

/// Uploaded by GD Sync (on any device), so safe for GD Sync to tidy up.
fn made_by_gd_sync(f: &RemoteFile) -> bool {
    f.owned_by_me && f.properties.contains_key(PROP_DEVICE_ID)
}

/// A local write failed because the disk's file system rejects the name
/// (EINVAL on Linux with NTFS/exFAT disks, ERROR_INVALID_NAME on Windows).
fn name_rejected_by_disk(msg: &str) -> bool {
    msg.contains("os error 22") || msg.contains("os error 123")
}

/// Drive folders listed at once while reading the tree.
const LIST_PARALLEL: usize = 10;
/// Drive folders created at once (one depth level at a time).
const MKDIR_PARALLEL: usize = 8;

type BoxFut<'a, O> = Pin<Box<dyn Future<Output = O> + Send + 'a>>;

/// Runs `futs` with at most `limit` in flight and returns their outputs in input order.
/// `on_done` gets the number finished so far after each one.
async fn run_limited<'a, O: Send>(
    futs: Vec<BoxFut<'a, O>>,
    limit: usize,
    mut on_done: impl FnMut(usize) + Send,
) -> Vec<O> {
    let mut out: Vec<Option<O>> = std::iter::repeat_with(|| None).take(futs.len()).collect();
    let mut pending = futs.into_iter().enumerate();
    let mut running: Vec<(usize, BoxFut<'a, O>)> = Vec::new();
    let mut finished = 0;
    loop {
        while running.len() < limit.max(1) {
            let Some(next) = pending.next() else { break };
            running.push(next);
        }
        let next = std::future::poll_fn(|cx| {
            if running.is_empty() {
                return Poll::Ready(None);
            }
            for i in 0..running.len() {
                if let Poll::Ready(v) = running[i].1.as_mut().poll(cx) {
                    let (idx, _) = running.swap_remove(i);
                    return Poll::Ready(Some((idx, v)));
                }
            }
            Poll::Pending
        })
        .await;
        let Some((idx, v)) = next else { break };
        if let Some(slot) = out.get_mut(idx) {
            *slot = Some(v);
        }
        finished += 1;
        on_done(finished);
    }
    out.into_iter().flatten().collect()
}

/// Everything a run needs. Cheap to build for each cycle.
pub struct Syncer<R> {
    /// The Drive client (or a fake).
    pub remote: R,
    /// This install's random ID.
    pub device_id: String,
    /// This device's display name.
    pub device_name: String,
    /// Recovery folder root.
    pub recovery_root: PathBuf,
    /// App data folder (state files live in `<state_dir>/state`).
    pub state_dir: PathBuf,
    /// Skip local files modified more recently than this.
    pub settle: Duration,
    /// File-name rules to apply.
    pub os: Os,
    /// Time source.
    pub clock: Arc<dyn Clock>,
    /// Activity sink.
    pub log: EventSink,
    /// How many transfers run at once.
    pub limits: TransferLimits,
    /// Optional progress receiver for the status line.
    pub progress: Option<ProgressSink>,
    /// Optional source of exceptions changed during a run (EXC-041). Without it a
    /// run keeps the exceptions it started with.
    pub live_excludes: Option<LiveExcludes>,
}

/// Parallel transfer limits.
///
/// A new upload or download starts while **either** fewer than `files` transfers
/// are running **or** the bytes in flight stay within `bytes` — whichever lets more
/// run — but never more than `hard_cap` at once. So big files run 30 at a time,
/// and small files run in larger batches until 100 MB is in flight.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferLimits {
    /// Files that may always run together, whatever their size (default 30).
    pub files: usize,
    /// Bytes that may be in flight when more than `files` transfers run (default 100 MB).
    pub bytes: u64,
    /// Absolute ceiling on parallel transfers, to stay inside Google's rate limits (default 100).
    pub hard_cap: usize,
}

impl Default for TransferLimits {
    fn default() -> Self {
        Self {
            files: 30,
            bytes: 100 * 1024 * 1024,
            hard_cap: 100,
        }
    }
}

impl TransferLimits {
    /// Whether one more transfer of `size` bytes may start now (XFER-001..003).
    #[must_use]
    pub fn admits(&self, running: usize, bytes_in_flight: u64, size: u64) -> bool {
        running < self.hard_cap.max(1)
            && (running < self.files.max(1) || bytes_in_flight.saturating_add(size) <= self.bytes)
    }
}

#[derive(Debug, Clone)]
struct LocalEntry {
    rel: String,
    is_dir: bool,
    size: u64,
    mtime: SystemTime,
    mod_ns: i64,
    mod_ms: i64,
}

#[derive(Debug, Clone)]
struct RemoteEntry {
    rel: String,
    file: RemoteFile,
    parent: String,
}

type Scan = (
    BTreeMap<String, LocalEntry>,
    BTreeMap<String, PathBuf>,
    Vec<(String, String)>,
);

/// Walks the local folder without following symlinks.
/// Returns entries by key, `.gdlink.html` files by key, and warnings.
/// Reads a `.gdsignore` file: at most [`MAX_IGNORE_BYTES`], `None` when it is
/// missing or not text.
fn read_ignore_file(path: &Path) -> Option<String> {
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(MAX_IGNORE_BYTES as u64).read_to_end(&mut buf).ok()?;
    match String::from_utf8(buf) {
        Ok(s) => Some(s),
        // Cut in the middle of a character at the size limit: keep what is whole.
        Err(e) => {
            let valid = e.utf8_error().valid_up_to();
            let mut b = e.into_bytes();
            b.truncate(valid);
            String::from_utf8(b).ok().filter(|s| !s.is_empty())
        }
    }
}

fn scan_local(root: &Path, recovery: &Path, os: Os, ex: &mut Excludes) -> io::Result<Scan> {
    let mut local = BTreeMap::new();
    let mut links = BTreeMap::new();
    let mut warns = Vec::new();
    let mut stack = vec![(root.to_path_buf(), String::new())];
    let mut first = true;
    while let Some((dir, rel)) = stack.pop() {
        let rd = match fs::read_dir(&dir) {
            Ok(rd) => rd,
            Err(e) if first => return Err(e),
            Err(e) => {
                warns.push((rel, format!("cannot read folder: {e}")));
                continue;
            }
        };
        first = false;
        let entries: Vec<fs::DirEntry> = rd.filter_map(Result::ok).collect();
        // Read any `.gdsignore` in this folder before filtering its entries (IGN-001).
        for ent in &entries {
            if ent.file_name().to_str() == Some(IGNORE_FILE) {
                if let Ok(ft) = ent.file_type() {
                    if !ft.is_symlink() && ft.is_file() {
                        if let Some(text) = read_ignore_file(&ent.path()) {
                            ex.add_ignore(&rel, IgnorePatterns::parse(&text, os));
                        }
                    }
                }
                break;
            }
        }
        for ent in entries {
            let Ok(name) = ent.file_name().into_string() else {
                warns.push((
                    rel.clone(),
                    "a file name here is not valid Unicode; skipped".into(),
                ));
                continue;
            };
            let path = ent.path();
            let child = join_rel(&rel, &name);
            let Ok(ft) = ent.file_type() else { continue };
            if ft.is_symlink() {
                continue; // never followed (NAME-008)
            }
            if ft.is_dir() && path == recovery {
                continue; // REC-009
            }
            if ft.is_file() && name.to_lowercase().ends_with(LINK_SUFFIX) {
                // A link to a Google document is left alone when the document is excluded.
                let doc = child.get(..child.len().saturating_sub(LINK_SUFFIX.len())).unwrap_or(&child);
                if !ex.is_excluded(doc, false) {
                    links.insert(key_of(&child, os), path);
                }
                continue;
            }
            if is_ignored(&name) || !(ft.is_dir() || ft.is_file()) {
                continue;
            }
            if ex.is_excluded(&child, ft.is_dir()) {
                continue; // sync exception (EXC-*): invisible to the engine
            }
            let Ok(md) = ent.metadata() else { continue };
            let mtime = md.modified().unwrap_or(UNIX_EPOCH);
            local.insert(
                key_of(&child, os),
                LocalEntry {
                    rel: child.clone(),
                    is_dir: ft.is_dir(),
                    size: if ft.is_dir() { 0 } else { md.len() },
                    mtime,
                    mod_ns: clock::to_ns(mtime),
                    mod_ms: clock::to_ms(mtime),
                },
            );
            if ft.is_dir() {
                stack.push((path, child));
            }
        }
    }
    Ok((local, links, warns))
}

fn file_md5(p: &Path) -> io::Result<String> {
    let mut f = fs::File::open(p)?;
    let mut h = Md5::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

struct HashSlot {
    result: Option<io::Result<String>>,
    waker: Option<Waker>,
}

/// MD5 of a file, computed on its own thread so hashing a large file never stalls
/// the other transfers polled by the same task (PERF-006).
async fn hash_file(p: PathBuf) -> io::Result<String> {
    let slot = Arc::new(Mutex::new(HashSlot {
        result: None,
        waker: None,
    }));
    let worker = Arc::clone(&slot);
    let job = move || {
        let r = file_md5(&p);
        let mut g = worker.lock().unwrap_or_else(PoisonError::into_inner);
        g.result = Some(r);
        if let Some(w) = g.waker.take() {
            w.wake();
        }
    };
    if let Err(e) = std::thread::Builder::new().name("gds-hash".into()).spawn(job) {
        return Err(io::Error::other(e));
    }
    std::future::poll_fn(|cx| {
        let mut g = slot.lock().unwrap_or_else(PoisonError::into_inner);
        match g.result.take() {
            Some(r) => Poll::Ready(r),
            None => {
                g.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    })
    .await
}

fn set_mtime(p: &Path, ms: i64) {
    if let Ok(f) = fs::File::options().write(true).open(p) {
        let _ = f.set_modified(clock::from_ms(ms));
    }
}

fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Name (device or person) that made a Drive version.
fn origin(f: &RemoteFile) -> String {
    if let Some(n) = f.properties.get(PROP_DEVICE_NAME).filter(|n| !n.is_empty()) {
        return n.clone();
    }
    match &f.last_modifying_user {
        Some(u) if !u.is_empty() => format!("Drive web ({u})"),
        _ => "Drive web".to_string(),
    }
}

fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|t| t.timestamp_millis())
}

/// When a Drive version was synced from its origin device.
fn synced_at(f: &RemoteFile) -> SystemTime {
    f.properties
        .get(PROP_SYNCED_AT)
        .and_then(|s| parse_rfc3339_ms(s))
        .map_or_else(|| clock::from_ms(f.modified_ms), clock::from_ms)
}

/// Truncates to at most `max` bytes on a character boundary.
fn truncate_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

impl<R: Remote> Syncer<R> {
    fn today(&self) -> chrono::NaiveDate {
        DateTime::<Local>::from(self.clock.now()).date_naive()
    }

    fn emit(&self, pair: &str, action: Action, path: &str, device: Option<String>, detail: Option<String>) {
        self.emit_full(pair, action, path, device, detail, None);
    }

    fn emit_full(
        &self,
        pair: &str,
        action: Action,
        path: &str,
        device: Option<String>,
        detail: Option<String>,
        conflict: Option<ConflictInfo>,
    ) {
        (self.log)(Event {
            time_ms: clock::to_ms(self.clock.now()),
            pair: pair.to_string(),
            action,
            path: path.to_string(),
            device,
            detail,
            conflict,
        });
    }

    /// Whether local files differ from the saved state (cheap: no hashing, no network).
    /// Used to skip a cycle when nothing changed anywhere.
    pub fn local_changed(&self, pair: &PairConfig) -> bool {
        let Ok(st) = PairState::load(&PairState::path_for(&self.state_dir, &pair.id)) else {
            return true;
        };
        self.local_differs(pair, &st)
    }

    /// Whether the local folder differs from `st`, the pair's state after its last
    /// sync (a walk of the folder, no hashing; SCALE-008).
    pub fn local_differs(&self, pair: &PairConfig, st: &PairState) -> bool {
        if st.last_sync_ms.is_none() {
            return true;
        }
        let mut ex = Excludes::new(&pair.excludes, self.os);
        let Ok((local, _, _)) = scan_local(&pair.local_path, &self.recovery_root, self.os, &mut ex) else {
            return true;
        };
        if local.len() != st.entries.len() {
            return true;
        }
        local.iter().any(|(k, l)| match st.entries.get(k) {
            None => true,
            Some(e) => {
                e.is_dir != l.is_dir || (!l.is_dir && (l.size != e.local_size || l.mod_ns != e.local_mod_ns))
            }
        })
    }

    /// The patterns of the pair's `.gdsignore` on this computer (IGN-002); none
    /// when it has no such file.
    #[must_use]
    pub fn local_patterns(&self, pair: &PairConfig) -> IgnorePatterns {
        IgnorePatterns::parse(
            &read_ignore_file(&pair.local_path.join(IGNORE_FILE)).unwrap_or_default(),
            self.os,
        )
    }

    /// Downloads a `.gdsignore` file by Drive id, for a first sync (or new
    /// subfolder) on a computer that does not have it yet, so nothing it leaves
    /// out is downloaded first (IGN-003).
    async fn download_ignore_text(&self, pair_id: &str, file_id: &str) -> Option<String> {
        fs::create_dir_all(&self.state_dir).ok()?;
        let tmp = self.state_dir.join(format!("{pair_id}.gdsignore.tmp"));
        let got = self.remote.download_to(file_id, &tmp).await;
        let text = got.ok().and_then(|()| read_ignore_file(&tmp));
        let _ = fs::remove_file(&tmp);
        text
    }

    /// Runs one full two-way sync of a pair.
    pub async fn sync_pair(&self, pair: &PairConfig) -> Result<SyncResult, SyncError> {
        let state_path = PairState::path_for(&self.state_dir, &pair.id);
        let mut st = PairState::load(&state_path)?;
        // State from another Drive folder or another local folder (the pair was
        // pointed elsewhere, possibly while a run was still saving) must not be used:
        // its entries would read as deletions (PAIR-012).
        let here = pair.local_path.to_string_lossy().into_owned();
        if (!st.root_id.is_empty() && st.root_id != pair.remote_id)
            || st.local_root.as_deref().is_some_and(|r| r != here)
        {
            st = PairState::default();
        }
        st.root_id.clone_from(&pair.remote_id);
        st.local_root = Some(here);

        let root = match self.remote.get_file(&pair.remote_id).await {
            Ok(f) => f,
            Err(RemoteError::NotFound(_)) => return Err(SyncError::RemoteMissing),
            Err(e) => return Err(e.into()),
        };
        if root.trashed || !root.is_folder() {
            return Err(SyncError::RemoteMissing);
        }
        if !root.can_add_children {
            return Err(SyncError::NoEditAccess);
        }
        match fs::metadata(&pair.local_path) {
            Ok(m) if m.is_dir() => {}
            _ if !st.entries.is_empty() => return Err(SyncError::LocalMissing(pair.local_path.clone())),
            _ => fs::create_dir_all(&pair.local_path)?,
        }

        report(self.progress.as_ref(), Progress::of(Stage::Scanning, 0, 0));
        // `.gdsignore` patterns (root and subfolders) join the exceptions as `scan_local`
        // walks the tree (IGN-001). Remote-only `.gdsignore` files are read during
        // `list_remote` before anything they exclude is downloaded (IGN-003).
        let mut ex = Excludes::new(&pair.excludes, self.os);
        let (local, links, warns) = scan_local(&pair.local_path, &self.recovery_root, self.os, &mut ex)?;
        // Things that were synced before and are excluded now are forgotten, never deleted:
        // both sides stop looking at them (EXC-006).
        if !ex.is_empty() {
            st.entries.retain(|_, e| !ex.is_excluded(&e.rel, e.is_dir));
        }
        let mut run = Run {
            s: self,
            pair,
            rules: pair.excludes.clone(),
            ex,
            st,
            local,
            links,
            remote: BTreeMap::new(),
            native: BTreeMap::new(),
            res: SyncResult::default(),
            dirty: 0,
            forgets: 0,
            devs: BTreeMap::new(),
            remote_kids: HashMap::new(),
            state_path,
            jobs: Vec::new(),
        };
        for (rel, msg) in warns {
            run.warn(&rel, &msg);
        }
        run.list_remote().await?;
        if !run.ex.is_empty() {
            run.st
                .entries
                .retain(|_, e| !run.ex.is_excluded(&e.rel, e.is_dir));
        }
        run.safety_check()?;
        run.reconcile().await;
        run.sync_links();

        run.st.last_sync_ms = Some(clock::to_ms(self.clock.now()));
        run.st.save(&run.state_path)?;
        run.res.files = run.st.file_count();
        let mut devices: Vec<DeviceSeen> = run.devs.into_values().collect();
        devices.sort_by_key(|d| std::cmp::Reverse(d.last_sync_ms));
        run.res.devices = devices;
        Ok(run.res)
    }
}

struct Run<'a, R> {
    s: &'a Syncer<R>,
    pair: &'a PairConfig,
    /// The exceptions in use; they can change during the run (EXC-041).
    rules: Vec<ExcludeRule>,
    ex: Excludes,
    st: PairState,
    local: BTreeMap<String, LocalEntry>,
    links: BTreeMap<String, PathBuf>,
    remote: BTreeMap<String, RemoteEntry>,
    native: BTreeMap<String, RemoteEntry>,
    res: SyncResult,
    dirty: usize,
    /// Entries forgotten ahead of a deletion in this run (see `forget_now`).
    forgets: usize,
    devs: BTreeMap<String, DeviceSeen>,
    remote_kids: HashMap<String, i64>,
    state_path: PathBuf,
    jobs: Vec<Job>,
}

impl<R: Remote> Run<'_, R> {
    /// Whether `rel` is left out by the exceptions as they are now, picking up any
    /// the user added or removed since the run started (EXC-041). Checked before
    /// each folder is created and before each file is compared or transferred,
    /// so nothing newly excluded is created, uploaded, downloaded or deleted.
    fn excluded_now(&mut self, rel: &str, is_dir: bool) -> bool {
        if let Some(live) = &self.s.live_excludes {
            if let Some(rules) = live(&self.pair.id, &self.rules) {
                self.ex = Excludes::with_ignore_set(&rules, self.ex.ignores().clone(), self.s.os);
                self.rules = rules;
            }
        }
        self.ex.is_excluded(rel, is_dir)
    }

    /// The relative path behind a key, from whichever side knows it.
    fn rel_of(&self, k: &str) -> Option<String> {
        self.local
            .get(k)
            .map(|l| l.rel.clone())
            .or_else(|| self.remote.get(k).map(|r| r.rel.clone()))
            .or_else(|| self.st.entries.get(k).map(|e| e.rel.clone()))
    }

    fn key(&self, rel: &str) -> String {
        key_of(rel, self.s.os)
    }

    fn abs(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.pair.local_path.clone(), |p, part| p.join(part))
    }

    fn emit(&self, action: Action, path: &str, device: Option<String>, detail: Option<String>) {
        self.s.emit(&self.pair.remote_name, action, path, device, detail);
    }

    fn warn(&mut self, rel: &str, msg: &str) {
        self.res.skipped += 1;
        self.emit(Action::Warn, rel, None, Some(msg.to_string()));
    }

    fn fail(&mut self, rel: &str, msg: impl fmt::Display) {
        self.res.errors += 1;
        self.emit(Action::Error, rel, None, Some(msg.to_string()));
    }

    fn props(&self) -> Props {
        let max = MAX_PROPERTY_BYTES - PROP_DEVICE_NAME.len();
        let mut p = Props::new();
        p.insert(PROP_DEVICE_ID.into(), self.s.device_id.clone());
        p.insert(
            PROP_DEVICE_NAME.into(),
            truncate_bytes(&self.s.device_name, max).to_string(),
        );
        p.insert(
            PROP_SYNCED_AT.into(),
            DateTime::<Utc>::from(self.s.clock.now()).to_rfc3339_opts(SecondsFormat::Secs, true),
        );
        p
    }

    /// Forgets `k` and writes the state file *before* a deletion is carried out (SYNC-040).
    ///
    /// If the app stops between the two steps, the next run finds the file on one side only and
    /// treats it as new (it is copied or downloaded again). The other order is unsafe: a state
    /// file that still lists a deleted file makes a later run think "known file, missing here"
    /// and trash a copy that was restored on Drive in the meantime.
    /// In a mass deletion the file is written every 10th item, so it stays fast.
    fn forget_now(&mut self, k: &str) -> Option<StateEntry> {
        let old = self.st.entries.remove(k);
        self.forgets += 1;
        if self.forgets <= 50 || self.forgets % 10 == 0 {
            self.dirty = 0;
            let _ = self.st.save(&self.state_path);
        }
        old
    }

    fn save_soon(&mut self) {
        self.dirty += 1;
        if self.dirty >= 25 {
            self.dirty = 0;
            let _ = self.st.save(&self.state_path);
        }
    }

    fn note_device(&mut self, f: &RemoteFile) {
        let Some(name) = f.properties.get(PROP_DEVICE_NAME).filter(|n| !n.is_empty()) else {
            return;
        };
        let at = f.properties.get(PROP_SYNCED_AT).and_then(|s| parse_rfc3339_ms(s));
        let d = self.devs.entry(name.clone()).or_insert_with(|| DeviceSeen {
            name: name.clone(),
            ..DeviceSeen::default()
        });
        d.files += 1;
        if at > d.last_sync_ms {
            d.last_sync_ms = at;
        }
    }

    /// Reads the Drive tree one depth level at a time, listing up to
    /// [`LIST_PARALLEL`] folders at once (PERF-008).
    async fn list_remote(&mut self) -> Result<(), RemoteError> {
        let s = self.s;
        let os = s.os;
        let sink = s.progress.clone();
        let mut level = vec![(self.pair.remote_id.clone(), String::new())];
        let mut dup_trash: Vec<RemoteEntry> = Vec::new();
        let mut listed: u64 = 0;
        let mut known: u64 = 1;
        report(sink.as_ref(), Progress::of(Stage::Listing, 0, known));
        while !level.is_empty() {
            let futs: Vec<BoxFut<'_, Result<Vec<RemoteFile>, RemoteError>>> = level
                .iter()
                .map(|(id, _)| {
                    let id = id.clone();
                    Box::pin(async move { s.remote.list_children(&id).await }) as BoxFut<'_, _>
                })
                .collect();
            let (base, total, sk) = (listed, known, sink.clone());
            let results = run_limited(futs, LIST_PARALLEL, move |n| {
                report(sk.as_ref(), Progress::of(Stage::Listing, base + n as u64, total));
            })
            .await;
            listed += level.len() as u64;
            let mut queue = Vec::new();
            for ((id, rel), kids) in level.into_iter().zip(results) {
                let kids = kids?;
                if !self.ex.has_ignore_for(&rel) {
                    let ign_key = key_of(&join_rel(&rel, IGNORE_FILE), os);
                    if !self.st.entries.contains_key(&ign_key) {
                        if let Some(f) = kids.iter().find(|f| {
                            !f.trashed
                                && f.name == IGNORE_FILE
                                && !f.is_folder()
                                && f.size <= MAX_IGNORE_BYTES as u64
                        }) {
                            if let Some(text) =
                                self.s.download_ignore_text(&self.pair.id, &f.id).await
                            {
                                self.ex.add_ignore(&rel, IgnorePatterns::parse(&text, os));
                            }
                        }
                    }
                }
                let mut chosen: BTreeMap<String, RemoteEntry> = BTreeMap::new();
                for f in kids {
                    if f.trashed || f.is_shortcut() || is_ignored(&f.name) {
                        continue;
                    }
                    let child = join_rel(&rel, &f.name);
                    if self.ex.is_excluded(&child, f.is_folder()) {
                        // Left alone, but it still counts as something inside the folder, so
                        // the folder is never trashed while it holds excluded items.
                        let pk = key_of(&rel, os);
                        *self.remote_kids.entry(pk).or_insert(0) += 1;
                        continue;
                    }
                    if !valid_name(&f.name, os) {
                        self.warn(
                            &child,
                            "this name cannot be used as a file name on this computer; skipped",
                        );
                        continue;
                    }
                    let entry = RemoteEntry {
                        rel: child.clone(),
                        file: f,
                        parent: id.clone(),
                    };
                    if entry.file.is_google_native() {
                        self.native
                            .insert(key_of(&format!("{child}{LINK_SUFFIX}"), os), entry);
                        continue;
                    }
                    let k = key_of(&child, os);
                    if let Some(prev) = chosen.get(&k) {
                        if same_content(&prev.file, &entry.file) {
                            // Byte-identical copies (usually two devices uploading the same
                            // new file at once): sync one, quietly, and tidy up (SYNC-035).
                            let known = self.st.entries.get(&k).map(|e| e.id.as_str());
                            let (keep, extra) = if known == Some(entry.file.id.as_str()) {
                                (entry, prev.clone())
                            } else {
                                (prev.clone(), entry)
                            };
                            if made_by_gd_sync(&extra.file) && dup_trash.len() < MAX_DUP_TRASH {
                                dup_trash.push(extra);
                            }
                            chosen.insert(k, keep);
                            continue;
                        }
                        // Drive allows two items with one name; keep the newest.
                        let newer = entry.file.modified_ms > prev.file.modified_ms
                            && entry.file.is_folder() == prev.file.is_folder();
                        let dropped = if newer {
                            prev.rel.clone()
                        } else {
                            entry.rel.clone()
                        };
                        if newer {
                            chosen.insert(k, entry);
                        }
                        self.warn(
                            &dropped,
                            "another item in this Drive folder has the same name; only the newest is synced",
                        );
                        continue;
                    }
                    chosen.insert(k, entry);
                }
                let parent_key = key_of(&rel, os);
                for (k, e) in chosen {
                    *self.remote_kids.entry(parent_key.clone()).or_insert(0) += 1;
                    if e.file.is_folder() {
                        queue.push((e.file.id.clone(), e.rel.clone()));
                    } else {
                        self.note_device(&e.file);
                    }
                    self.remote.insert(k, e);
                }
            }
            known += queue.len() as u64;
            level = queue;
        }
        self.trash_duplicates(dup_trash).await;
        Ok(())
    }

    /// Moves extra byte-identical copies that GD Sync itself uploaded to the Drive
    /// trash (restorable for 30 days). Other people's files are never touched.
    async fn trash_duplicates(&mut self, extras: Vec<RemoteEntry>) {
        if extras.is_empty() {
            return;
        }
        let s = self.s;
        let futs: Vec<BoxFut<'_, Result<(), RemoteError>>> = extras
            .iter()
            .map(|e| {
                let (id, parent) = (e.file.id.clone(), e.parent.clone());
                Box::pin(async move { s.remote.trash(&id, Some(&parent)).await }) as BoxFut<'_, _>
            })
            .collect();
        let results = run_limited(futs, MKDIR_PARALLEL, |_| {}).await;
        for (e, r) in extras.into_iter().zip(results) {
            if r.is_ok() {
                self.emit(
                    Action::Trash,
                    &e.rel,
                    None,
                    Some("extra identical copy on Drive; one copy is kept".into()),
                );
            }
        }
    }

    /// Creates every folder in `rels` (and any missing ancestor) on Drive, one depth
    /// level at a time with up to [`MKDIR_PARALLEL`] at once, so a new tree of
    /// thousands of folders takes minutes, not hours (PERF-009).
    async fn create_missing_dirs(&mut self, rels: Vec<String>) {
        let mut by_depth: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        for rel in rels {
            let mut cur = String::new();
            for part in rel.split('/') {
                cur = join_rel(&cur, part);
                if !self.remote.contains_key(&self.key(&cur)) {
                    by_depth
                        .entry(cur.matches('/').count())
                        .or_default()
                        .insert(cur.clone());
                }
            }
        }
        let total: u64 = by_depth.values().map(|v| v.len() as u64).sum();
        if total == 0 {
            return;
        }
        let s = self.s;
        let sink = s.progress.clone();
        let props = self.props();
        let props = &props;
        let mut done: u64 = 0;
        report(sink.as_ref(), Progress::of(Stage::Folders, 0, total));
        for (_, rels) in by_depth {
            let mut work: Vec<(String, String)> = Vec::new();
            for rel in rels {
                if self.excluded_now(&rel, true) {
                    continue;
                }
                let prel = parent_rel(&rel).to_string();
                if prel.is_empty() {
                    work.push((rel, self.pair.remote_id.clone()));
                    continue;
                }
                match self.remote.get(&self.key(&prel)) {
                    Some(p) if p.file.is_folder() => {
                        let id = p.file.id.clone();
                        work.push((rel, id));
                    }
                    Some(_) => self.fail(&rel, format!("{prel} is a file on Drive, not a folder")),
                    None => self.fail(
                        &rel,
                        "its parent folder could not be created on Drive; will retry",
                    ),
                }
            }
            let futs: Vec<BoxFut<'_, Result<RemoteFile, RemoteError>>> = work
                .iter()
                .map(|(rel, pid)| {
                    let (name, pid) = (base_name(rel).to_string(), pid.clone());
                    Box::pin(async move { s.remote.create_folder(&pid, &name, props).await }) as BoxFut<'_, _>
                })
                .collect();
            let (base, sk) = (done, sink.clone());
            let results = run_limited(futs, MKDIR_PARALLEL, move |n| {
                report(sk.as_ref(), Progress::of(Stage::Folders, base + n as u64, total));
            })
            .await;
            done += work.len() as u64;
            for ((rel, pid), r) in work.into_iter().zip(results) {
                let f = match r {
                    Ok(f) => f,
                    Err(e) => {
                        self.fail(&rel, e);
                        continue;
                    }
                };
                let k = self.key(&rel);
                let pk = self.key(parent_rel(&rel));
                *self.remote_kids.entry(pk).or_insert(0) += 1;
                self.st.entries.insert(
                    k.clone(),
                    StateEntry {
                        rel: rel.clone(),
                        id: f.id.clone(),
                        is_dir: true,
                        ..StateEntry::default()
                    },
                );
                self.remote.insert(
                    k,
                    RemoteEntry {
                        rel: rel.clone(),
                        file: f,
                        parent: pid,
                    },
                );
                self.emit(Action::Mkdir, &rel, Some(self.s.device_name.clone()), None);
            }
            // Keep what exists so a restart does not lose track of it.
            let _ = self.st.save(&self.state_path);
        }
    }

    /// Stops when one side is suddenly empty but used to have files: usually an
    /// unmounted disk or a wrong folder, not a real mass delete (SAFE-001/002).
    fn safety_check(&self) -> Result<(), SyncError> {
        let known = self.st.file_count();
        if known < 5 {
            return Ok(());
        }
        let local_files = self.local.values().filter(|l| !l.is_dir).count();
        let remote_files = self.remote.values().filter(|r| !r.file.is_folder()).count();
        if local_files == 0 && remote_files > 0 {
            return Err(SyncError::SafetyStop(format!(
                "the local folder is empty but {known} files were synced before. Nothing was changed. \
                 If you emptied it on purpose, remove this folder pair and add it again."
            )));
        }
        if remote_files == 0 && local_files > 0 {
            return Err(SyncError::SafetyStop(format!(
                "the Drive folder is empty but {known} files were synced before. Nothing was changed. \
                 If you emptied it on purpose, remove this folder pair and add it again."
            )));
        }
        Ok(())
    }

    async fn reconcile(&mut self) {
        let mut keys: BTreeSet<String> = BTreeSet::new();
        keys.extend(self.local.keys().cloned());
        keys.extend(self.remote.keys().cloned());
        keys.extend(self.st.entries.keys().cloned());

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for k in keys {
            let (l, re, e) = (self.local.get(&k), self.remote.get(&k), self.st.entries.get(&k));
            if let (Some(l), Some(re)) = (l, re) {
                if l.is_dir != re.file.is_folder() {
                    let rel = l.rel.clone();
                    self.warn(
                        &rel,
                        "this is a file on one side and a folder on the other; skipped",
                    );
                    continue;
                }
            }
            let is_dir = l
                .map(|l| l.is_dir)
                .or(re.map(|r| r.file.is_folder()))
                .or(e.map(|e| e.is_dir))
                .unwrap_or(false);
            if is_dir {
                dirs.push(k);
            } else {
                files.push(k);
            }
        }

        let mut new_dirs = Vec::new(); // folders only on this device
        let mut gone_remote = BTreeSet::new(); // folders deleted on Drive
        let mut gone_local = BTreeSet::new(); // folders deleted locally
        for k in &dirs {
            if self.rel_of(k).is_some_and(|rel| self.excluded_now(&rel, true)) {
                continue;
            }
            let l = self.local.get(k).cloned();
            let re = self.remote.get(k).cloned();
            let has_state = self.st.entries.contains_key(k);
            match (l, re) {
                (Some(l), Some(re)) => {
                    self.st.entries.insert(
                        k.clone(),
                        StateEntry {
                            rel: l.rel,
                            id: re.file.id,
                            is_dir: true,
                            ..StateEntry::default()
                        },
                    );
                }
                (Some(l), None) if !has_state => new_dirs.push(l.rel),
                (None, Some(re)) if !has_state => {
                    if let Err(e) = fs::create_dir_all(self.abs(&re.rel)) {
                        self.fail(&re.rel, e);
                        continue;
                    }
                    self.local.insert(
                        k.clone(),
                        LocalEntry {
                            rel: re.rel.clone(),
                            is_dir: true,
                            size: 0,
                            mtime: UNIX_EPOCH,
                            mod_ns: 0,
                            mod_ms: 0,
                        },
                    );
                    self.st.entries.insert(
                        k.clone(),
                        StateEntry {
                            rel: re.rel,
                            id: re.file.id,
                            is_dir: true,
                            ..StateEntry::default()
                        },
                    );
                }
                (Some(_), None) => {
                    gone_remote.insert(k.clone());
                }
                (None, Some(_)) => {
                    gone_local.insert(k.clone());
                }
                (None, None) => {
                    self.st.entries.remove(k);
                }
            }
        }

        self.create_missing_dirs(new_dirs).await;

        let sink = self.s.progress.clone();
        let total = files.len() as u64;
        for (i, k) in files.iter().enumerate() {
            if i % 50 == 0 {
                report(sink.as_ref(), Progress::of(Stage::Checking, i as u64, total));
            }
            if self.rel_of(k).is_some_and(|rel| self.excluded_now(&rel, false)) {
                continue;
            }
            self.sync_file(k).await;
        }
        self.run_jobs().await;

        // Folders deleted on the other side, deepest first, once empty.
        for k in dirs.iter().rev() {
            if (gone_remote.contains(k) || gone_local.contains(k))
                && self.rel_of(k).is_some_and(|rel| self.excluded_now(&rel, true))
            {
                continue;
            }
            if gone_remote.contains(k) {
                let Some(l) = self.local.get(k).cloned() else {
                    continue;
                };
                let _ = self.forget_now(k);
                if fs::remove_dir(self.abs(&l.rel)).is_ok() {
                    self.local.remove(k);
                } else if let Err(e) = self.ensure_remote_dir(&l.rel).await {
                    // Something new is inside: keep it and put the folder back on Drive.
                    self.fail(&l.rel, e);
                }
            } else if gone_local.contains(k) {
                let Some(re) = self.remote.get(k).cloned() else {
                    continue;
                };
                if self.remote_kids.get(k).copied().unwrap_or(0) > 0 {
                    // Drive still has items in it (something new arrived): bring the folder back.
                    let _ = fs::create_dir_all(self.abs(&re.rel));
                    self.st.entries.insert(
                        k.clone(),
                        StateEntry {
                            rel: re.rel,
                            id: re.file.id,
                            is_dir: true,
                            ..StateEntry::default()
                        },
                    );
                    continue;
                }
                let old = self.forget_now(k);
                match self.s.remote.trash(&re.file.id, Some(&re.parent)).await {
                    Ok(()) => {
                        self.res.trashed_remote += 1;
                        self.emit(
                            Action::Trash,
                            &re.rel,
                            Some(self.s.device_name.clone()),
                            Some("folder deleted on this device".into()),
                        );
                        self.remote.remove(k);
                        let pk = self.key(parent_rel(&re.rel));
                        *self.remote_kids.entry(pk).or_insert(0) -= 1;
                    }
                    Err(e) => {
                        if let Some(old) = old {
                            self.st.entries.insert(k.to_string(), old);
                        }
                        self.fail(&re.rel, e);
                    }
                }
            }
        }
    }

    fn unchanged_since_scan(&self, l: &LocalEntry) -> bool {
        fs::metadata(self.abs(&l.rel))
            .is_ok_and(|m| m.len() == l.size && m.modified().is_ok_and(|t| t == l.mtime))
    }

    async fn sync_file(&mut self, k: &str) {
        let l = self.local.get(k).cloned();
        let re = self.remote.get(k).cloned();
        let e = self.st.entries.get(k).cloned();
        self.save_soon();

        if let Some(l) = &l {
            let recent = self
                .s
                .clock
                .now()
                .duration_since(l.mtime)
                .is_ok_and(|d| d < self.s.settle);
            let differs = e
                .as_ref()
                .is_none_or(|e| l.size != e.local_size || l.mod_ns != e.local_mod_ns);
            if recent && differs {
                return; // still being written; the next run picks it up (SYNC-023)
            }
        }

        let mut local_changed = false;
        if let Some(l) = &l {
            local_changed = e
                .as_ref()
                .is_none_or(|e| l.size != e.local_size || l.mod_ns != e.local_mod_ns);
            let known = e
                .as_ref()
                .filter(|e| local_changed && l.size == e.size)
                .and_then(|e| e.md5.clone());
            if let Some(m) = known {
                if let Ok(sum) = hash_file(self.abs(&l.rel)).await {
                    if m == sum {
                        // Only the timestamp moved (SYNC-005).
                        local_changed = false;
                        if let Some(ent) = self.st.entries.get_mut(k) {
                            ent.local_mod_ns = l.mod_ns;
                            ent.local_size = l.size;
                        }
                    }
                }
            }
        }
        let remote_changed = match (&re, &e) {
            (Some(re), Some(e)) => {
                re.file.id != e.id
                    || re.file.md5 != e.md5
                    || (re.file.md5.is_none() && re.file.modified_ms != e.remote_mod_ms)
            }
            (Some(_), None) => true,
            _ => false,
        };

        match (l, re) {
            (Some(l), Some(re)) => {
                if e.is_none() || (local_changed && remote_changed) {
                    if let Some(rm) = &re.file.md5 {
                        if l.size == re.file.size && hash_file(self.abs(&l.rel)).await.is_ok_and(|s| &s == rm)
                        {
                            // Same bytes on both sides (SYNC-006, SYNC-032): nothing to transfer,
                            // whatever the timestamps say. Just remember they match.
                            self.record(k, &l.rel, &re.file);
                            self.res.identical += 1;
                            return;
                        }
                    }
                    self.conflict(k, &l, &re);
                } else if local_changed {
                    self.plan_upload(k, &l, Some(&re)).await;
                } else if remote_changed {
                    self.jobs.push(Job::Download {
                        k: k.to_string(),
                        re: re.clone(),
                        expect: Some(l.clone()),
                    });
                }
            }
            (Some(l), None) => {
                if e.is_none() || local_changed {
                    self.st.entries.remove(k); // the Drive copy is gone; upload as new (SYNC-012)
                    self.plan_upload(k, &l, None).await;
                    return;
                }
                // Deleted on Drive and unchanged here: keep a copy in recovery (SYNC-010).
                let me = self.s.device_name.clone();
                let old = self.forget_now(k);
                match self.recover_local(&l, &me, l.mtime, "deleted on Drive") {
                    Ok(_) => {
                        self.local.remove(k);
                    }
                    Err(err) => {
                        if let Some(old) = old {
                            self.st.entries.insert(k.to_string(), old);
                        }
                        self.fail(&l.rel, err);
                    }
                }
            }
            (None, Some(re)) => {
                if e.is_none() || remote_changed {
                    self.st.entries.remove(k);
                    self.jobs.push(Job::Download {
                        k: k.to_string(),
                        re: re.clone(),
                        expect: None,
                    }); // SYNC-011
                    return;
                }
                // Deleted here and unchanged on Drive: Drive trash (SYNC-009).
                let old = self.forget_now(k);
                match self.s.remote.trash(&re.file.id, Some(&re.parent)).await {
                    Ok(()) => {
                        self.res.trashed_remote += 1;
                        self.emit(
                            Action::Trash,
                            &re.rel,
                            Some(self.s.device_name.clone()),
                            Some("deleted on this device".into()),
                        );
                        self.remote.remove(k);
                        let pk = self.key(parent_rel(&re.rel));
                        *self.remote_kids.entry(pk).or_insert(0) -= 1;
                    }
                    Err(err) => {
                        if let Some(old) = old {
                            self.st.entries.insert(k.to_string(), old);
                        }
                        self.fail(&re.rel, err);
                    }
                }
            }
            (None, None) => {
                self.st.entries.remove(k);
            }
        }
    }

    /// Both sides changed: the newest version wins; the other goes to recovery.
    /// Local wins: queue "save the Drive copy to recovery, then upload".
    /// Drive wins: move the local copy to recovery now, then queue the download.
    fn conflict(&mut self, k: &str, l: &LocalEntry, re: &RemoteEntry) {
        self.res.conflicts += 1;
        if l.mod_ms > re.file.modified_ms {
            self.jobs.push(Job::KeepLocal {
                k: k.to_string(),
                l: l.clone(),
                re: re.clone(),
            });
            return;
        }
        if !self.unchanged_since_scan(l) {
            return;
        }
        let from = origin(&re.file);
        let me = self.s.device_name.clone();
        let saved = match self.recover_local(l, &me, l.mtime, &format!("older than the copy from {from}")) {
            Ok(p) => p,
            Err(err) => {
                self.fail(&l.rel, err);
                return;
            }
        };
        self.s.emit_full(
            &self.pair.remote_name,
            Action::Conflict,
            &l.rel,
            Some(from.clone()),
            Some(format!("both sides changed; kept the newer version from {from}")),
            Some(ConflictInfo {
                pair_id: self.pair.id.clone(),
                other_copy: saved,
                other_from: me,
            }),
        );
        self.local.remove(k);
        self.jobs.push(Job::Download {
            k: k.to_string(),
            re: re.clone(),
            expect: None,
        });
    }

    fn recover_local(
        &mut self,
        l: &LocalEntry,
        from: &str,
        synced: SystemTime,
        why: &str,
    ) -> io::Result<PathBuf> {
        let dst = recovery_dest(
            &self.s.recovery_root,
            from,
            self.s.today(),
            synced,
            &self.pair.remote_name,
            &l.rel,
        );
        move_file(&self.abs(&l.rel), &dst)?;
        self.res.recovered += 1;
        self.emit(
            Action::Recover,
            &l.rel,
            Some(from.to_string()),
            Some(format!("{why}; saved to {}", dst.display())),
        );
        Ok(dst)
    }

    /// Queues an upload. New files get their Drive parent folder created first
    /// (folder creation stays sequential so two uploads never create the same folder).
    async fn plan_upload(&mut self, k: &str, l: &LocalEntry, re: Option<&RemoteEntry>) {
        let (update_id, parent) = match re {
            Some(re) => (Some(re.file.id.clone()), re.parent.clone()),
            None => match self.ensure_remote_dir(parent_rel(&l.rel)).await {
                Ok(p) => (None, p),
                Err(err) => {
                    self.fail(&l.rel, err);
                    return;
                }
            },
        };
        self.jobs.push(Job::Upload {
            k: k.to_string(),
            l: l.clone(),
            update_id,
            parent,
        });
    }

    /// Runs the queued transfers in parallel within [`TransferLimits`] and applies
    /// each result as it finishes.
    async fn run_jobs(&mut self) {
        let mut queue: VecDeque<Job> = std::mem::take(&mut self.jobs).into();
        if queue.is_empty() {
            return;
        }
        let cx = Ctx {
            s: self.s,
            pair: self.pair,
            props: self.props(),
            today: self.s.today(),
        };
        let cx = &cx;
        let limits = self.s.limits;
        let mut running: Running<'_> = Vec::new();
        // What each running transfer is, for the per-file list: (slot, file, meter).
        let mut active: Vec<(u64, FileProgress, Meter)> = Vec::new();
        let mut next_slot: u64 = 0;
        let mut active_bytes: u64 = 0;
        let mut finished_bytes: u64 = 0;
        let sink = self.s.progress.clone();
        let mut prog = Progress {
            stage: Stage::Transferring,
            done: 0,
            total: queue.len() as u64,
            bytes_done: 0,
            bytes_total: queue.iter().map(Job::size).sum(),
            active: 0,
            files: Vec::new(),
            queued: Vec::new(),
        };
        loop {
            while let Some((size, (path, _, _))) = queue.front().map(|j| (j.size(), j.label())) {
                // Excluded since it was queued: drop it, untouched on both sides.
                if self.excluded_now(&path, false) {
                    queue.pop_front();
                    prog.total = prog.total.saturating_sub(1);
                    prog.bytes_total = prog.bytes_total.saturating_sub(size);
                    continue;
                }
                if !limits.admits(running.len(), active_bytes, size) {
                    break;
                }
                let Some(job) = queue.pop_front() else { break };
                active_bytes = active_bytes.saturating_add(size);
                let slot = next_slot;
                next_slot += 1;
                let meter = Meter::new();
                let (path, upload, total) = job.label();
                active.push((
                    slot,
                    FileProgress {
                        path,
                        upload,
                        done: 0,
                        total,
                    },
                    meter.clone(),
                ));
                running.push(Box::pin(
                    async move { (slot, size, execute(cx, job, meter).await) },
                ));
            }
            prog.active = running.len();
            prog.files = active
                .iter()
                .map(|(_, f, m)| FileProgress {
                    done: m.get().min(f.total),
                    ..f.clone()
                })
                .collect();
            prog.queued = queue
                .iter()
                .take(MAX_QUEUED_SHOWN)
                .map(|j| {
                    let (path, upload, total) = j.label();
                    FileProgress {
                        path,
                        upload,
                        done: 0,
                        total,
                    }
                })
                .collect();
            let in_flight: u64 = prog.files.iter().map(|f| f.done).sum();
            prog.bytes_done = finished_bytes.saturating_add(in_flight).min(prog.bytes_total);
            report(sink.as_ref(), prog.clone());
            let last_tick = std::time::Instant::now();
            let next = std::future::poll_fn(|ctx| {
                if running.is_empty() {
                    return Poll::Ready(Step::Empty);
                }
                for i in 0..running.len() {
                    if let Poll::Ready(v) = running[i].as_mut().poll(ctx) {
                        drop(running.swap_remove(i));
                        return Poll::Ready(Step::Done(Box::new(v)));
                    }
                }
                // Transfers wake this task as bytes move, so this keeps the
                // per-file progress fresh without a timer.
                if last_tick.elapsed() >= PROGRESS_TICK {
                    return Poll::Ready(Step::Tick);
                }
                Poll::Pending
            })
            .await;
            let (slot, size, outcome) = match next {
                Step::Empty => break,
                Step::Tick => continue,
                Step::Done(v) => *v,
            };
            active.retain(|(s, _, _)| *s != slot);
            active_bytes = active_bytes.saturating_sub(size);
            finished_bytes = finished_bytes.saturating_add(size);
            prog.done += 1;
            self.apply(outcome);
            self.save_soon();
        }
        prog.files.clear();
        prog.queued.clear();
    }

    fn apply(&mut self, out: Outcome) {
        match out {
            Outcome::Skipped => {}
            Outcome::Failed { rel, msg } if name_rejected_by_disk(&msg) => {
                self.warn(&rel, "this disk does not allow this file name; skipped");
            }
            Outcome::Failed { rel, msg } => self.fail(&rel, msg),
            Outcome::Recovered(inner) => {
                self.res.recovered += 1;
                self.apply(*inner);
            }
            Outcome::Downloaded {
                k,
                rel,
                file,
                size,
                mtime,
            } => {
                self.local.insert(
                    k.clone(),
                    LocalEntry {
                        rel: rel.clone(),
                        is_dir: false,
                        size,
                        mtime,
                        mod_ns: clock::to_ns(mtime),
                        mod_ms: clock::to_ms(mtime),
                    },
                );
                self.record(&k, &rel, &file);
                self.res.downloaded += 1;
                self.emit(Action::Download, &rel, Some(origin(&file)), None);
            }
            Outcome::Uploaded {
                k,
                l,
                file: f,
                parent,
                is_new,
                sum,
            } => {
                if is_new {
                    let pk = self.key(parent_rel(&l.rel));
                    *self.remote_kids.entry(pk).or_insert(0) += 1;
                }
                self.remote.insert(
                    k.clone(),
                    RemoteEntry {
                        rel: l.rel.clone(),
                        file: f.clone(),
                        parent,
                    },
                );
                if f.md5.as_deref().is_some_and(|m| m != sum) {
                    // Drive got different bytes (file changed while uploading, or damage).
                    // Record it so the next run sees a local change and uploads again (SYNC-030).
                    self.st.entries.insert(
                        k,
                        StateEntry {
                            rel: l.rel.clone(),
                            id: f.id.clone(),
                            is_dir: false,
                            md5: f.md5.clone(),
                            size: f.size,
                            remote_mod_ms: f.modified_ms,
                            local_mod_ns: i64::MIN,
                            local_size: l.size,
                        },
                    );
                    self.fail(&l.rel, "Drive received different content than this file (it may have changed during upload); will retry");
                    return;
                }
                self.record(&k, &l.rel, &f);
                self.note_device(&f);
                self.res.uploaded += 1;
                self.emit(Action::Upload, &l.rel, Some(self.s.device_name.clone()), None);
            }
        }
    }

    /// Saves the in-sync state of a file.
    fn record(&mut self, k: &str, rel: &str, f: &RemoteFile) {
        let mut e = StateEntry {
            rel: rel.to_string(),
            id: f.id.clone(),
            is_dir: false,
            md5: f.md5.clone(),
            size: f.size,
            remote_mod_ms: f.modified_ms,
            local_mod_ns: 0,
            local_size: 0,
        };
        if let Ok(md) = fs::metadata(self.abs(rel)) {
            e.local_mod_ns = clock::to_ns(md.modified().unwrap_or(UNIX_EPOCH));
            e.local_size = md.len();
        }
        self.st.entries.insert(k.to_string(), e);
    }

    /// Returns the Drive folder ID for `rel`, creating missing folders top-down.
    async fn ensure_remote_dir(&mut self, rel: &str) -> Result<String, RemoteError> {
        let mut parent_id = self.pair.remote_id.clone();
        if rel.is_empty() {
            return Ok(parent_id);
        }
        let s = self.s;
        let mut cur = String::new();
        for part in rel.split('/') {
            let parent_rel_s = cur.clone();
            cur = join_rel(&cur, part);
            let k = self.key(&cur);
            if let Some(re) = self.remote.get(&k) {
                if !re.file.is_folder() {
                    return Err(RemoteError::Other(format!(
                        "{cur} is a file on Drive, not a folder"
                    )));
                }
                parent_id = re.file.id.clone();
                let id = parent_id.clone();
                self.st.entries.insert(
                    k,
                    StateEntry {
                        rel: cur.clone(),
                        id,
                        is_dir: true,
                        ..StateEntry::default()
                    },
                );
                continue;
            }
            let props = self.props();
            let f = s.remote.create_folder(&parent_id, part, &props).await?;
            let pk = self.key(&parent_rel_s);
            *self.remote_kids.entry(pk).or_insert(0) += 1;
            self.remote.insert(
                k.clone(),
                RemoteEntry {
                    rel: cur.clone(),
                    file: f.clone(),
                    parent: parent_id.clone(),
                },
            );
            self.st.entries.insert(
                k,
                StateEntry {
                    rel: cur.clone(),
                    id: f.id.clone(),
                    is_dir: true,
                    ..StateEntry::default()
                },
            );
            self.emit(Action::Mkdir, &cur, Some(self.s.device_name.clone()), None);
            parent_id = f.id;
        }
        Ok(parent_id)
    }

    /// Writes a small HTML link file for each Google Doc/Sheet/Slide and removes
    /// link files whose document is gone (SYNC-018/019).
    fn sync_links(&mut self) {
        let natives: Vec<(String, RemoteEntry)> =
            self.native.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        for (k, re) in natives {
            if self.links.remove(&k).is_some() {
                continue;
            }
            let link_name = format!("{}{LINK_SUFFIX}", base_name(&re.rel));
            if !valid_name(&link_name, self.s.os) {
                continue;
            }
            let target = self.abs(&re.rel);
            if !target.parent().is_some_and(Path::is_dir) {
                continue;
            }
            let url = re
                .file
                .web_view_link
                .clone()
                .unwrap_or_else(|| format!("https://drive.google.com/open?id={}", re.file.id));
            let (n, u) = (html_escape(&re.file.name), html_escape(&url));
            let body = format!(
                "<!doctype html>\n<meta charset=\"utf-8\">\n<title>{n}</title>\n\
                 <meta http-equiv=\"refresh\" content=\"0; url={u}\">\n<a href=\"{u}\">Open {n} in Google Drive</a>\n"
            );
            let mut p = target.into_os_string();
            p.push(LINK_SUFFIX);
            let _ = fs::write(PathBuf::from(p), body);
        }
        for p in std::mem::take(&mut self.links).into_values() {
            let _ = fs::remove_file(p);
        }
    }
}

/// Transfers in progress.
type Running<'a> = Vec<Pin<Box<dyn Future<Output = (u64, u64, Outcome)> + Send + 'a>>>;

/// What the transfer loop woke up for.
enum Step {
    /// A transfer finished: (slot, size, outcome).
    Done(Box<(u64, u64, Outcome)>),
    /// Time to report per-file progress.
    Tick,
    /// Nothing is running.
    Empty,
}

/// A queued transfer.
#[derive(Debug)]
enum Job {
    Upload {
        k: String,
        l: LocalEntry,
        update_id: Option<String>,
        parent: String,
    },
    Download {
        k: String,
        re: RemoteEntry,
        expect: Option<LocalEntry>,
    },
    /// Conflict where the local copy is newer: save the Drive copy to recovery, then upload.
    KeepLocal {
        k: String,
        l: LocalEntry,
        re: RemoteEntry,
    },
}

impl Job {
    fn size(&self) -> u64 {
        match self {
            Self::Upload { l, .. } => l.size,
            Self::Download { re, .. } => re.file.size,
            Self::KeepLocal { l, re, .. } => l.size.saturating_add(re.file.size),
        }
    }

    /// (path, is upload, bytes shown) for the per-file list.
    fn label(&self) -> (String, bool, u64) {
        match self {
            Self::Upload { l, .. } => (l.rel.clone(), true, l.size),
            Self::Download { re, expect, .. } => (
                expect.as_ref().map_or_else(|| re.rel.clone(), |l| l.rel.clone()),
                false,
                re.file.size,
            ),
            // The Drive version is saved to the recovery folder first; the bar
            // follows the upload of this computer's version.
            Self::KeepLocal { l, .. } => (l.rel.clone(), true, l.size),
        }
    }
}

/// The result of one transfer, applied to the run state in [`Run::apply`].
#[derive(Debug)]
enum Outcome {
    Uploaded {
        k: String,
        l: LocalEntry,
        file: RemoteFile,
        parent: String,
        is_new: bool,
        sum: String,
    },
    Downloaded {
        k: String,
        rel: String,
        file: RemoteFile,
        size: u64,
        mtime: SystemTime,
    },
    Recovered(Box<Outcome>),
    Failed {
        rel: String,
        msg: String,
    },
    Skipped,
}

/// What a transfer needs; shared read-only by all transfers of a run.
struct Ctx<'a, R> {
    s: &'a Syncer<R>,
    pair: &'a PairConfig,
    props: Props,
    today: chrono::NaiveDate,
}

impl<R> Ctx<'_, R> {
    fn abs(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .fold(self.pair.local_path.clone(), |p, part| p.join(part))
    }
}

fn unchanged(abs: &Path, l: &LocalEntry) -> bool {
    fs::metadata(abs).is_ok_and(|m| m.len() == l.size && m.modified().is_ok_and(|t| t == l.mtime))
}

/// Downloads to `<dest>.gdsync-part`, checks the MD5, then renames into place.
/// When a cached checksum disagrees with the downloaded bytes, re-reads Drive's
/// live metadata before giving up. If `allow_fresh` is `true` and the downloaded
/// bytes match the live checksum, returns `Ok(Some(fresh))` so the caller saves
/// the up-to-date metadata without re-downloading.
async fn fetch<R: Remote>(
    cx: &Ctx<'_, R>,
    re: &RemoteEntry,
    dest: &Path,
    meter: &Meter,
    allow_fresh: bool,
) -> Result<Option<RemoteFile>, String> {
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let mut tmp_name = dest.as_os_str().to_owned();
    tmp_name.push(PART_SUFFIX);
    let tmp = PathBuf::from(tmp_name);
    if let Err(e) = cx.s.remote.download_metered(&re.file.id, &tmp, meter).await {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    let mut fresh_file: Option<RemoteFile> = None;
    if let Some(want) = &re.file.md5 {
        match hash_file(tmp.clone()).await {
            Ok(got) if &got == want => {}
            Ok(got) => {
                // Our cached metadata may be stale; ask Drive for the live checksum.
                match cx.s.remote.get_file(&re.file.id).await {
                    Ok(fresh) if fresh.trashed => {
                        let _ = fs::remove_file(&tmp);
                        return Err(
                            "this file was moved to the trash on Google Drive; will refresh".into(),
                        );
                    }
                    Ok(fresh) if fresh.md5.as_deref() != Some(want.as_str()) => {
                        if allow_fresh && fresh.md5.as_deref() == Some(got.as_str()) {
                            fresh_file = Some(fresh);
                        } else {
                            let _ = fs::remove_file(&tmp);
                            return Err(
                                "this file changed on Google Drive since the last check; will refresh and retry"
                                    .into(),
                            );
                        }
                    }
                    _ => {
                        let _ = fs::remove_file(&tmp);
                        return Err("downloaded file is damaged (checksum mismatch); will retry".into());
                    }
                }
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        }
    }
    if let Err(e) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    let mtime_ms = fresh_file.as_ref().map_or(re.file.modified_ms, |f| f.modified_ms);
    set_mtime(dest, mtime_ms);
    Ok(fresh_file)
}

async fn exec_upload<R: Remote>(
    cx: &Ctx<'_, R>,
    k: String,
    l: LocalEntry,
    update_id: Option<String>,
    parent: String,
    meter: &Meter,
) -> Outcome {
    let abs = cx.abs(&l.rel);
    let sum = match hash_file(abs.clone()).await {
        Ok(s) => s,
        Err(e) => {
            return Outcome::Failed {
                rel: l.rel,
                msg: e.to_string(),
            }
        }
    };
    let result = match &update_id {
        Some(id) => {
            cx.s.remote
                .update_metered(id, &abs, l.mod_ms, &cx.props, meter)
                .await
        }
        None => {
            cx.s.remote
                .upload_metered(&parent, base_name(&l.rel), &abs, l.mod_ms, &cx.props, meter)
                .await
        }
    };
    match result {
        Ok(file) => Outcome::Uploaded {
            k,
            l,
            file,
            parent,
            is_new: update_id.is_none(),
            sum,
        },
        Err(e) => Outcome::Failed {
            rel: l.rel,
            msg: e.to_string(),
        },
    }
}

/// Writes the Drive version into the mirror. `expect` is the local file seen in
/// the scan; if it changed since, the download waits for the next run (SEC-021).
async fn exec_download<R: Remote>(
    cx: &Ctx<'_, R>,
    k: String,
    re: RemoteEntry,
    expect: Option<LocalEntry>,
    meter: &Meter,
) -> Outcome {
    let rel = expect.as_ref().map_or_else(|| re.rel.clone(), |l| l.rel.clone());
    let abs = cx.abs(&rel);
    match &expect {
        Some(l) if !unchanged(&abs, l) => return Outcome::Skipped,
        None if abs.symlink_metadata().is_ok() => return Outcome::Skipped,
        _ => {}
    }
    let file = match fetch(cx, &re, &abs, meter, true).await {
        Ok(Some(fresh)) => fresh,
        Ok(None) => re.file,
        Err(msg) => return Outcome::Failed { rel, msg },
    };
    match fs::metadata(&abs) {
        Ok(md) => Outcome::Downloaded {
            k,
            rel,
            file,
            size: md.len(),
            mtime: md.modified().unwrap_or(UNIX_EPOCH),
        },
        Err(_) => Outcome::Failed {
            rel,
            msg: "file vanished after download".into(),
        },
    }
}

async fn execute<R: Remote>(cx: &Ctx<'_, R>, job: Job, meter: Meter) -> Outcome {
    match job {
        Job::Upload {
            k,
            l,
            update_id,
            parent,
        } => exec_upload(cx, k, l, update_id, parent, &meter).await,
        Job::Download { k, re, expect } => exec_download(cx, k, re, expect, &meter).await,
        Job::KeepLocal { k, l, re } => {
            let from = origin(&re.file);
            let dst = recovery_dest(
                &cx.s.recovery_root,
                &from,
                cx.today,
                synced_at(&re.file),
                &cx.pair.remote_name,
                &re.rel,
            );
            if let Err(msg) = fetch(cx, &re, &dst, &Meter::new(), false).await {
                return Outcome::Failed { rel: l.rel, msg };
            }
            let name = &cx.pair.remote_name;
            cx.s.emit(
                name,
                Action::Recover,
                &re.rel,
                Some(from.clone()),
                Some(format!(
                    "older than this device's copy; saved to {}",
                    dst.display()
                )),
            );
            cx.s.emit_full(
                name,
                Action::Conflict,
                &l.rel,
                Some(cx.s.device_name.clone()),
                Some("both sides changed; kept this device's newer version".into()),
                Some(ConflictInfo {
                    pair_id: cx.pair.id.clone(),
                    other_copy: dst.clone(),
                    other_from: from.clone(),
                }),
            );
            let out = exec_upload(cx, k, l, Some(re.file.id.clone()), re.parent.clone(), &meter).await;
            Outcome::Recovered(Box::new(out))
        }
    }
}

#[allow(dead_code)]
fn _assert_send<R: Remote + 'static>(s: &'static Syncer<R>, p: &'static PairConfig) {
    fn is_send<T: Send>(_: &T) {}
    is_send(&s.sync_pair(p));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_on_char_boundary() {
        assert_eq!(truncate_bytes("abc", 10), "abc");
        assert_eq!(truncate_bytes("ক্ক", 4), "ক");
    }

    #[test]
    fn escape() {
        assert_eq!(
            html_escape("<a href=\"x\">&'"),
            "&lt;a href=&quot;x&quot;&gt;&amp;&#39;"
        );
    }

    #[test]
    fn origin_names() {
        let mut f = RemoteFile::default();
        assert_eq!(origin(&f), "Drive web");
        f.last_modifying_user = Some("Al".into());
        assert_eq!(origin(&f), "Drive web (Al)");
        f.properties.insert(PROP_DEVICE_NAME.into(), "pc".into());
        assert_eq!(origin(&f), "pc");
    }

    #[test]
    fn os_name_check_uses_names_module() {
        assert!(!valid_name("..", Os::Linux));
    }
}
