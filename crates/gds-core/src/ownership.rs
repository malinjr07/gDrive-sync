//! Recursive ownership transfer between Google (gmail) accounts (v0.2.0).
//!
//! Drive transfers ownership one item at a time: transferring a folder does not
//! transfer what is inside it. Between consumer accounts it takes two steps:
//!
//! 1. The owner marks the recipient as *pending owner* of each item
//!    (`role=writer`, `pendingOwner=true`).
//! 2. The recipient accepts each item (`role=owner`, `transferOwnership=true`).
//!
//! A [`Job`] does either step for one folder, either for the folder alone or for
//! everything inside it. It works in batches (1000 items by default) with a wait
//! between batches, because Drive limits how much one account can share and every
//! ownership request sends an email. Jobs are saved after every few items so they
//! survive restarts, sign-outs and rate limits.

use std::collections::VecDeque;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fsutil::write_private_atomic;
use crate::remote::RemoteError;

/// Prefix the Drive client puts on a `RateLimited` message when Drive said the
/// account's *sharing* limit was reached (`sharingRateLimitExceeded`). That one
/// is not retried within seconds; the job waits much longer.
pub const SHARING_LIMIT: &str = "sharing limit reached";

/// Most items one batch may handle (the user can choose fewer).
pub const MAX_BATCH: u32 = 1000;
/// Wait after Drive reports the sharing limit, before trying again (ms).
pub const SHARING_LIMIT_WAIT_MS: i64 = 60 * 60 * 1000;
/// Wait after a network problem before trying again (ms).
pub const NETWORK_WAIT_MS: i64 = 60 * 1000;
/// Failed items listed per job (the count is always complete).
const MAX_FAILURES_KEPT: usize = 200;
/// Left-out items listed per job (the count is always complete).
pub const MAX_LEFT_OUT_KEPT: usize = 2000;
/// Save the job after this many items.
const SAVE_EVERY: u64 = 50;

/// Which way ownership moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// This account offers ownership to someone else.
    Send,
    /// This account accepts ownership offered to it.
    Accept,
}

/// How much of the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Only the folder itself.
    FolderOnly,
    /// The folder and every subfolder and file inside it.
    Everything,
}

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// Listing the folder tree.
    Scanning,
    /// Sending or accepting requests.
    Running,
    /// Between batches, or waiting out a rate limit, until `next_at_ms`.
    Waiting,
    /// Stopped by the user, or until the user signs in again.
    Paused,
    /// Everything was handled.
    Done,
    /// Stopped for good (see `last_error`).
    Failed,
    /// Cancelled by the user.
    Cancelled,
}

/// One Drive item, as the ownership API sees it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnItem {
    /// Drive ID.
    pub id: String,
    /// Name.
    pub name: String,
    /// Whether it is a folder.
    pub is_folder: bool,
    /// Whether the signed-in user owns it.
    pub owned_by_me: bool,
    /// Whether the signed-in user is its pending owner (`None` if Drive did not
    /// show the permissions).
    pub me_pending: Option<bool>,
    /// The owner's email, when Drive shows it.
    pub owner: Option<String>,
    /// Emails (lower case) already offered ownership of it and not yet accepted,
    /// when Drive shows the permissions (only to people who can share it).
    #[serde(default)]
    pub pending_owners: Vec<String>,
}

/// Why an item was left out of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOutReason {
    /// Send: someone else owns it, so only they can give it away.
    NotYours,
    /// Send: the recipient owns it already (an earlier transfer was accepted).
    AlreadyTheirs,
    /// Accept: it is already yours.
    AlreadyYours,
    /// Accept: it was not offered to you.
    NotOffered,
}

/// One item a job left out, for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOut {
    /// Drive ID.
    pub id: String,
    /// Name.
    pub name: String,
    /// Whether it is a folder.
    #[serde(default)]
    pub is_folder: bool,
    /// The owner's email, when Drive shows it.
    #[serde(default)]
    pub owner: Option<String>,
    /// Why.
    pub reason: LeftOutReason,
}

/// A folder someone offered to this account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Incoming {
    /// Folder ID.
    pub id: String,
    /// Folder name.
    pub name: String,
    /// Who offered it.
    pub from: Option<String>,
    /// Whether the folder itself is pending (otherwise only things inside it).
    pub folder_pending: bool,
}

/// What the ownership steps need from Drive.
pub trait OwnershipApi: Send + Sync {
    /// One item.
    fn item(&self, id: &str) -> impl Future<Output = Result<OwnItem, RemoteError>> + Send;
    /// Everything directly inside a folder (not trashed, all pages).
    fn children(&self, folder_id: &str) -> impl Future<Output = Result<Vec<OwnItem>, RemoteError>> + Send;
    /// The recipient's permission ID on `file_id`, creating a writer permission
    /// if they have none (with an email only when `notify`).
    fn recipient_permission(
        &self,
        file_id: &str,
        email: &str,
        notify: bool,
    ) -> impl Future<Output = Result<String, RemoteError>> + Send;
    /// Marks the recipient (permission `perm_id`) as pending owner of `file_id`.
    /// `NotFound` means they have no permission on this item yet.
    fn offer(&self, file_id: &str, perm_id: &str) -> impl Future<Output = Result<(), RemoteError>> + Send;
    /// Whether `perm_id` is pending owner of `file_id`.
    fn is_pending(
        &self,
        file_id: &str,
        perm_id: &str,
    ) -> impl Future<Output = Result<bool, RemoteError>> + Send;
    /// The signed-in user's permission ID.
    fn my_permission_id(&self) -> impl Future<Output = Result<String, RemoteError>> + Send;
    /// Accepts ownership of `file_id` (permission `my_perm` becomes owner).
    fn accept(&self, file_id: &str, my_perm: &str) -> impl Future<Output = Result<(), RemoteError>> + Send;
    /// Tags the offered folder so the recipient's GD Sync can find it.
    fn tag_offer(&self, folder_id: &str, email: &str)
        -> impl Future<Output = Result<(), RemoteError>> + Send;
    /// Folders offered to this account.
    fn incoming(&self) -> impl Future<Output = Result<Vec<Incoming>, RemoteError>> + Send;
}

/// An item waiting in a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedItem {
    /// Drive ID.
    pub id: String,
    /// Name (for error messages).
    pub name: String,
}

/// One item that could not be handled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// Item name.
    pub name: String,
    /// Why.
    pub reason: String,
}

/// Batch settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batching {
    /// Items per batch (1..=1000).
    pub size: u32,
    /// Wait between batches (ms).
    pub wait_ms: i64,
}

impl Default for Batching {
    fn default() -> Self {
        Self {
            size: MAX_BATCH,
            wait_ms: 10 * 60 * 1000,
        }
    }
}

/// One transfer or acceptance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// ID.
    pub id: String,
    /// The Google account this transfer runs as (an account ID of this computer).
    /// Empty only in jobs saved by 0.2, until the upgrade assigns the first account.
    #[serde(default)]
    pub account_id: String,
    /// Send or accept.
    pub direction: Direction,
    /// Folder only or everything.
    pub scope: Scope,
    /// The folder.
    pub root_id: String,
    /// Its name.
    pub root_name: String,
    /// The other account (recipient for Send, previous owner for Accept, if known).
    pub email: String,
    /// When it was started (Unix ms).
    pub created_ms: i64,
    /// Where it is.
    pub status: Status,
    /// Status before a pause, so Resume knows where to go back to.
    #[serde(default)]
    pub paused_from: Option<Status>,
    /// When the next batch may start (Unix ms), while `Waiting`.
    #[serde(default)]
    pub next_at_ms: Option<i64>,
    /// Folders still to list while scanning.
    #[serde(default)]
    pub scan_stack: Vec<String>,
    /// Items still to handle.
    #[serde(default)]
    pub queue: VecDeque<QueuedItem>,
    /// Items found in total.
    #[serde(default)]
    pub total: u64,
    /// Items handled.
    #[serde(default)]
    pub done: u64,
    /// Items left out (owned by someone else, or nothing to accept).
    #[serde(default)]
    pub skipped: u64,
    /// The first left-out items, with the reason (OWN-017).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<LeftOut>,
    /// Send: items you own that were already offered to the recipient, so no
    /// second request was sent (OWN-018).
    #[serde(default)]
    pub already_offered: u64,
    /// Items that failed.
    #[serde(default)]
    pub failed: u64,
    /// The first failures, for the user.
    #[serde(default)]
    pub failures: Vec<Failure>,
    /// Items handled in the current batch.
    #[serde(default)]
    pub in_batch: u32,
    /// Batches started.
    #[serde(default)]
    pub batches: u32,
    /// Recipient's (Send) or own (Accept) permission ID, once known.
    #[serde(default)]
    pub perm_id: Option<String>,
    /// Whether Drive confirmed the first offer took effect (Send).
    #[serde(default)]
    pub verified: bool,
    /// Last problem, for the user.
    #[serde(default)]
    pub last_error: Option<String>,
}

impl Job {
    /// A new job, ready to scan.
    #[must_use]
    pub fn new(
        id: String,
        direction: Direction,
        scope: Scope,
        root: &OwnItem,
        email: &str,
        now_ms: i64,
    ) -> Self {
        Self {
            id,
            account_id: String::new(),
            direction,
            scope,
            root_id: root.id.clone(),
            root_name: root.name.clone(),
            email: email.trim().to_string(),
            created_ms: now_ms,
            status: Status::Scanning,
            paused_from: None,
            next_at_ms: None,
            scan_stack: Vec::new(),
            queue: VecDeque::new(),
            total: 0,
            done: 0,
            skipped: 0,
            left_out: Vec::new(),
            already_offered: 0,
            failed: 0,
            failures: Vec::new(),
            in_batch: 0,
            batches: 0,
            perm_id: None,
            verified: false,
            last_error: None,
        }
    }

    /// The same job, run as `account_id`.
    #[must_use]
    pub fn for_account(mut self, account_id: &str) -> Self {
        self.account_id = account_id.to_string();
        self
    }

    /// A new job for the same folder, person, scope and account, to run again
    /// after this one ended (OWN-018). A send only offers items you still own
    /// that are not already offered to the recipient; an accept only accepts
    /// what is still offered to you.
    ///
    /// # Errors
    /// While this job is still running or paused.
    pub fn again(&self, id: String, now_ms: i64) -> Result<Self, String> {
        if !matches!(self.status, Status::Done | Status::Failed | Status::Cancelled) {
            return Err("This transfer has not finished yet.".into());
        }
        let root = OwnItem {
            id: self.root_id.clone(),
            name: self.root_name.clone(),
            ..OwnItem::default()
        };
        Ok(
            Self::new(id, self.direction, self.scope, &root, &self.email, now_ms)
                .for_account(&self.account_id),
        )
    }

    /// Whether the job still has work to do.
    #[must_use]
    pub fn active(&self) -> bool {
        matches!(self.status, Status::Scanning | Status::Running | Status::Waiting)
    }

    /// Whether it may run now.
    #[must_use]
    pub fn due(&self, now_ms: i64) -> bool {
        match self.status {
            Status::Scanning | Status::Running => true,
            Status::Waiting => self.next_at_ms.is_none_or(|t| now_ms >= t),
            _ => false,
        }
    }

    /// Pauses an active job.
    pub fn pause(&mut self) {
        if self.active() {
            self.paused_from = Some(self.status);
            self.status = Status::Paused;
        }
    }

    /// Resumes a paused job straight away.
    pub fn resume(&mut self) {
        if self.status == Status::Paused {
            self.status = match self.paused_from.take() {
                Some(Status::Scanning) => Status::Scanning,
                _ => Status::Running,
            };
            self.next_at_ms = None;
            self.last_error = None;
        }
    }

    /// Cancels the job; items already handled stay handled.
    pub fn cancel(&mut self) {
        if !matches!(self.status, Status::Done | Status::Failed) {
            self.status = Status::Cancelled;
            self.queue.clear();
            self.scan_stack.clear();
        }
    }

    fn fail_item(&mut self, name: &str, e: &RemoteError) {
        self.failed += 1;
        if self.failures.len() < MAX_FAILURES_KEPT {
            self.failures.push(Failure {
                name: name.to_string(),
                reason: e.to_string(),
            });
        }
    }

    /// Stops for a problem that needs time (rate limit, network) or the user
    /// (sign-in). Returns `true` when the job should stop working for now.
    fn hold(&mut self, e: &RemoteError, now_ms: i64, wait_ms: i64) -> bool {
        match e {
            RemoteError::RateLimited(m) => {
                let sharing = m.starts_with(SHARING_LIMIT);
                let wait = if sharing {
                    wait_ms.max(SHARING_LIMIT_WAIT_MS)
                } else {
                    NETWORK_WAIT_MS
                };
                self.status = Status::Waiting;
                self.next_at_ms = Some(now_ms + wait);
                self.in_batch = 0;
                self.last_error = Some(if sharing {
                    "Google's sharing limit for this account was reached; continuing in an hour.".into()
                } else {
                    format!("{e}; trying again shortly.")
                });
                true
            }
            RemoteError::Network(_) => {
                self.status = Status::Waiting;
                self.next_at_ms = Some(now_ms + NETWORK_WAIT_MS);
                self.last_error = Some(format!("{e}; trying again in a minute."));
                true
            }
            RemoteError::Auth(_) => {
                self.paused_from = Some(if self.status == Status::Scanning {
                    Status::Scanning
                } else {
                    Status::Running
                });
                self.status = Status::Paused;
                self.last_error = Some(
                    "Sign in to Google again to continue (apps in Google's Testing mode are signed \
                     out every 7 days)."
                        .into(),
                );
                true
            }
            _ => false,
        }
    }
}

/// Lists the folder tree into the job's queue. Returns when scanning is finished
/// or the job had to stop. `save` is called now and then; when `stop` says so
/// (the user paused or cancelled), it returns at once.
pub async fn scan<A: OwnershipApi>(
    api: &A,
    job: &mut Job,
    now_ms: i64,
    save: &mut impl FnMut(&Job),
    stop: &impl Fn() -> bool,
) {
    if job.status != Status::Scanning {
        return;
    }
    if job.total == 0 && job.scan_stack.is_empty() {
        let root = match api.item(&job.root_id).await {
            Ok(r) => r,
            Err(e) => {
                if !job.hold(&e, now_ms, 0) {
                    job.status = Status::Failed;
                    job.last_error = Some(format!("Could not open the folder: {e}"));
                }
                save(job);
                return;
            }
        };
        if !root.is_folder {
            job.scope = Scope::FolderOnly;
        }
        consider(job, &root);
        if job.scope == Scope::Everything {
            job.scan_stack.push(root.id.clone());
        }
    }
    let mut listed = 0u64;
    while let Some(folder) = job.scan_stack.last().cloned() {
        if stop() {
            save(job);
            return;
        }
        match api.children(&folder).await {
            Ok(kids) => {
                job.scan_stack.pop();
                for k in &kids {
                    consider(job, k);
                    if k.is_folder {
                        job.scan_stack.push(k.id.clone());
                    }
                }
            }
            Err(e) => {
                if !job.hold(&e, now_ms, 0) {
                    // A folder we cannot list: note it and go on.
                    job.scan_stack.pop();
                    job.fail_item(&folder, &e);
                }
                if !job.active() || job.status == Status::Waiting {
                    save(job);
                    return;
                }
            }
        }
        listed += 1;
        if listed % 20 == 0 {
            save(job);
        }
    }
    job.status = if job.queue.is_empty() {
        Status::Done
    } else {
        Status::Running
    };
    save(job);
}

/// Queues an item if this job can act on it; counts it as skipped otherwise,
/// remembering why (OWN-017). A send skips items already offered to the
/// recipient (OWN-018).
fn consider(job: &mut Job, it: &OwnItem) {
    job.total += 1;
    let left = match job.direction {
        Direction::Send if !it.owned_by_me => {
            let theirs = it
                .owner
                .as_deref()
                .is_some_and(|o| o.eq_ignore_ascii_case(job.email.trim()));
            Some(if theirs {
                LeftOutReason::AlreadyTheirs
            } else {
                LeftOutReason::NotYours
            })
        }
        Direction::Send => {
            if it
                .pending_owners
                .iter()
                .any(|e| e.eq_ignore_ascii_case(job.email.trim()))
            {
                job.already_offered += 1;
                return;
            }
            None
        }
        Direction::Accept if it.owned_by_me => Some(LeftOutReason::AlreadyYours),
        Direction::Accept if it.me_pending == Some(false) => Some(LeftOutReason::NotOffered),
        Direction::Accept => None,
    };
    match left {
        None => job.queue.push_back(QueuedItem {
            id: it.id.clone(),
            name: it.name.clone(),
        }),
        Some(reason) => {
            job.skipped += 1;
            if job.left_out.len() < MAX_LEFT_OUT_KEPT {
                job.left_out.push(LeftOut {
                    id: it.id.clone(),
                    name: it.name.clone(),
                    is_folder: it.is_folder,
                    owner: it.owner.clone(),
                    reason,
                });
            }
        }
    }
}

/// Handles up to one batch. When the batch is full and items remain, the job
/// waits `batching.wait_ms`; when nothing remains it is done.
pub async fn run_batch<A: OwnershipApi>(
    api: &A,
    job: &mut Job,
    batching: Batching,
    now: &impl Fn() -> i64,
    save: &mut impl FnMut(&Job),
    stop: &impl Fn() -> bool,
) {
    if job.status == Status::Waiting {
        if job.next_at_ms.is_some_and(|t| now() < t) {
            return;
        }
        job.status = Status::Running;
        job.next_at_ms = None;
        job.last_error = None;
    }
    if job.status != Status::Running {
        return;
    }
    let size = batching.size.clamp(1, MAX_BATCH);
    if job.in_batch == 0 {
        job.batches += 1;
    }
    if job.perm_id.is_none() {
        let got = match job.direction {
            // One email to the recipient: the folder is shared with them.
            Direction::Send => api.recipient_permission(&job.root_id, &job.email, true).await,
            Direction::Accept => api.my_permission_id().await,
        };
        match got {
            Ok(p) => {
                job.perm_id = Some(p);
                if job.direction == Direction::Send {
                    let _ = api.tag_offer(&job.root_id, &job.email).await;
                }
            }
            Err(e) => {
                if !job.hold(&e, now(), batching.wait_ms) {
                    job.status = Status::Failed;
                    job.last_error = Some(format!("Could not share the folder with {}: {e}", job.email));
                }
                save(job);
                return;
            }
        }
    }
    let perm = job.perm_id.clone().unwrap_or_default();
    let mut since_save = 0u64;
    while job.in_batch < size {
        if stop() {
            save(job);
            return;
        }
        let Some(item) = job.queue.front().cloned() else {
            break;
        };
        let result = match job.direction {
            Direction::Send => offer_one(api, &item, &job.email, &perm).await,
            Direction::Accept => api.accept(&item.id, &perm).await,
        };
        match result {
            Ok(()) => {
                job.queue.pop_front();
                job.done += 1;
                job.in_batch += 1;
                if job.direction == Direction::Send && !job.verified {
                    // Drive can ignore pendingOwner without an error; check once.
                    match api.is_pending(&item.id, &perm).await {
                        Ok(true) => job.verified = true,
                        Ok(false) => {
                            job.status = Status::Failed;
                            job.last_error = Some(
                                "Google did not accept the ownership request. Ownership can only move \
                                 between personal Google accounts (or within one Workspace), and only \
                                 for items in My Drive."
                                    .into(),
                            );
                            save(job);
                            return;
                        }
                        Err(e) => {
                            if job.hold(&e, now(), batching.wait_ms) {
                                save(job);
                                return;
                            }
                        }
                    }
                }
            }
            Err(e) => {
                if job.hold(&e, now(), batching.wait_ms) {
                    save(job);
                    return;
                }
                job.queue.pop_front();
                job.in_batch += 1;
                job.fail_item(&item.name, &e);
            }
        }
        since_save += 1;
        if since_save >= SAVE_EVERY {
            since_save = 0;
            save(job);
        }
    }
    if job.queue.is_empty() {
        job.status = Status::Done;
        job.next_at_ms = None;
    } else {
        job.status = Status::Waiting;
        job.next_at_ms = Some(now() + batching.wait_ms.max(0));
        job.in_batch = 0;
    }
    save(job);
}

/// Offers one item: marks the recipient pending owner, giving them a writer
/// permission first if they have none on this item (Drive ignores `pendingOwner`
/// on the call that first grants access).
async fn offer_one<A: OwnershipApi>(
    api: &A,
    item: &QueuedItem,
    email: &str,
    perm: &str,
) -> Result<(), RemoteError> {
    match api.offer(&item.id, perm).await {
        Err(RemoteError::NotFound(_)) => {
            let p = api.recipient_permission(&item.id, email, false).await?;
            api.offer(&item.id, &p).await
        }
        other => other,
    }
}

/// Jobs saved on disk, one file each.
pub struct JobFiles {
    dir: PathBuf,
}

impl JobFiles {
    /// Jobs under `data_dir/ownership`.
    #[must_use]
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("ownership"),
        }
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    /// Saves a job.
    pub fn save(&self, job: &Job) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let bytes = serde_json::to_vec(job).map_err(std::io::Error::other)?;
        write_private_atomic(&self.path(&job.id), &bytes)
    }

    /// All saved jobs, oldest first.
    #[must_use]
    pub fn load_all(&self) -> Vec<Job> {
        let mut jobs: Vec<Job> = fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| fs::read(e.path()).ok())
            .filter_map(|b| serde_json::from_slice(&b).ok())
            .collect();
        jobs.sort_by_key(|j| j.created_ms);
        jobs
    }

    /// Deletes a job's file.
    pub fn remove(&self, id: &str) {
        let _ = fs::remove_file(self.path(id));
    }

    /// Upgrade from 0.2: gives every saved job that has no account to `account_id`.
    /// Returns how many jobs were changed.
    pub fn assign_unowned(&self, account_id: &str) -> usize {
        let mut n = 0;
        for mut job in self.load_all().into_iter().filter(|j| j.account_id.is_empty()) {
            job.account_id = account_id.to_string();
            if self.save(&job).is_ok() {
                n += 1;
            }
        }
        n
    }
}

/// Checks an email address the user typed (a light check; Drive has the last word).
#[must_use]
pub fn valid_email(s: &str) -> bool {
    let s = s.trim();
    let Some((user, domain)) = s.split_once('@') else {
        return false;
    };
    !user.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && s.len() <= 254
        && !s
            .chars()
            .any(|c| c.is_whitespace() || c == ',' || c == ';' || c == '<' || c == '>')
        && !domain.contains('@')
}
