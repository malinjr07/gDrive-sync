//! Runs ownership-transfer jobs in the background (OWN-014).
//!
//! One job runs at a time, oldest first. Jobs are saved under
//! `<data>/ownership/` after every few items, so they pick up where they were
//! after a restart. Pause and Cancel take effect before the next item.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use gds_core::clock;
use gds_core::config::Config;
use gds_core::ownership::{run_batch, scan, Batching, Job, JobFiles, OwnershipApi, Status};

type Callback = Arc<dyn Fn() + Send + Sync>;

/// How often the manager looks for work when nothing wakes it.
const IDLE_CHECK: Duration = Duration::from_secs(5);

fn now_ms() -> i64 {
    clock::to_ms(std::time::SystemTime::now())
}

/// The ownership jobs of this device.
pub struct OwnershipManager<A> {
    api: A,
    files: JobFiles,
    jobs: Mutex<Vec<Job>>,
    cfg: Arc<tokio::sync::Mutex<Config>>,
    on_change: Mutex<Callback>,
    wake: tokio::sync::Notify,
    run_lock: tokio::sync::Mutex<()>,
    /// The account this manager works for; `None` handles every job.
    account: Option<String>,
}

impl<A: OwnershipApi> OwnershipManager<A> {
    /// Loads saved jobs from `data_dir`.
    #[must_use]
    pub fn new(data_dir: &std::path::Path, api: A, cfg: Arc<tokio::sync::Mutex<Config>>) -> Self {
        let files = JobFiles::new(data_dir);
        let jobs = files.load_all();
        Self {
            api,
            files,
            jobs: Mutex::new(jobs),
            cfg,
            on_change: Mutex::new(Arc::new(|| {})),
            wake: tokio::sync::Notify::new(),
            run_lock: tokio::sync::Mutex::new(()),
            account: None,
        }
    }

    /// Makes this manager handle only the transfers of one Google account: it keeps
    /// the saved jobs of that account and gives new jobs to it (ACCT-011).
    #[must_use]
    pub fn for_account(mut self, id: &str) -> Self {
        if let Ok(mut g) = self.jobs.lock() {
            g.retain(|j| j.account_id == id);
        }
        self.account = Some(id.to_string());
        self
    }

    /// The account this manager works for.
    #[must_use]
    pub fn account_id(&self) -> Option<&str> {
        self.account.as_deref()
    }

    /// Whether `id` is one of this manager's jobs.
    #[must_use]
    pub fn has_job(&self, id: &str) -> bool {
        self.jobs.lock().is_ok_and(|g| g.iter().any(|j| j.id == id))
    }

    /// Called after every saved change (to refresh the UI).
    pub fn set_on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut g) = self.on_change.lock() {
            *g = Arc::new(f);
        }
    }

    fn changed(&self) {
        let f = self.on_change.lock().map(|g| Arc::clone(&g)).ok();
        if let Some(f) = f {
            f();
        }
    }

    /// The Drive side.
    pub fn api(&self) -> &A {
        &self.api
    }

    /// All jobs, newest first.
    #[must_use]
    pub fn jobs(&self) -> Vec<Job> {
        self.jobs
            .lock()
            .map(|g| g.iter().rev().cloned().collect())
            .unwrap_or_default()
    }

    /// Adds a job and starts working on it.
    pub fn add(&self, mut job: Job) {
        if let Some(a) = &self.account {
            job.account_id.clone_from(a);
        }
        let _ = self.files.save(&job);
        if let Ok(mut g) = self.jobs.lock() {
            g.push(job);
        }
        self.changed();
        self.wake.notify_one();
    }

    /// Changes one job (pause, resume, cancel) and saves it.
    pub fn update(&self, id: &str, f: impl FnOnce(&mut Job)) -> Result<(), String> {
        let saved = {
            let mut g = self.jobs.lock().map_err(|_| "busy")?;
            let j = g.iter_mut().find(|j| j.id == id).ok_or("No such transfer.")?;
            f(j);
            j.clone()
        };
        let _ = self.files.save(&saved);
        self.changed();
        self.wake.notify_one();
        Ok(())
    }

    /// Removes a finished, failed or cancelled job from the list.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut g = self.jobs.lock().map_err(|_| "busy")?;
        if g.iter().any(|j| j.id == id && j.active()) {
            return Err("Pause or cancel the transfer first.".into());
        }
        g.retain(|j| j.id != id);
        drop(g);
        self.files.remove(id);
        self.changed();
        Ok(())
    }

    /// After a new sign-in: carries on with jobs that stopped for it.
    pub fn resume_after_sign_in(&self) {
        let ids: Vec<String> = self
            .jobs
            .lock()
            .map(|g| {
                g.iter()
                    .filter(|j| {
                        j.status == Status::Paused
                            && j.last_error.as_deref().is_some_and(|e| e.starts_with("Sign in"))
                    })
                    .map(|j| j.id.clone())
                    .collect()
            })
            .unwrap_or_default();
        for id in ids {
            let _ = self.update(&id, Job::resume);
        }
    }

    /// Whether the user paused or cancelled `id` (checked before every item).
    fn stopped(&self, id: &str) -> bool {
        self.jobs.lock().map_or(true, |g| {
            g.iter()
                .find(|j| j.id == id)
                .is_none_or(|j| matches!(j.status, Status::Paused | Status::Cancelled))
        })
    }

    /// Stores progress from the running copy, keeping a pause or cancel the user
    /// made in the meantime.
    fn store(&self, run: &Job) {
        let saved = {
            let Ok(mut g) = self.jobs.lock() else { return };
            let Some(j) = g.iter_mut().find(|j| j.id == run.id) else {
                return;
            };
            let user_stop = matches!(j.status, Status::Paused | Status::Cancelled);
            let (status, paused_from) = (j.status, j.paused_from);
            *j = run.clone();
            if user_stop && run.active() {
                j.status = status;
                j.paused_from = paused_from.or(Some(run.status));
                if status == Status::Cancelled {
                    j.queue.clear();
                    j.scan_stack.clear();
                }
            }
            j.clone()
        };
        let _ = self.files.save(&saved);
        self.changed();
    }

    /// Works on the first job that is due, for one scan or one batch. Returns
    /// whether there was anything to do.
    pub async fn tick(&self) -> bool {
        let _one = self.run_lock.lock().await;
        let now = now_ms();
        let Some(mut job) = self
            .jobs
            .lock()
            .ok()
            .and_then(|g| g.iter().find(|j| j.due(now)).cloned())
        else {
            return false;
        };
        let batching = {
            let c = self.cfg.lock().await;
            Batching {
                size: c.ownership_batch,
                wait_ms: i64::from(c.ownership_wait_min) * 60_000,
            }
        };
        let id = job.id.clone();
        let stop = || self.stopped(&id);
        let mut save = |j: &Job| self.store(j);
        if job.status == Status::Scanning {
            scan(&self.api, &mut job, now, &mut save, &stop).await;
        } else {
            run_batch(&self.api, &mut job, batching, &now_ms, &mut save, &stop).await;
        }
        self.store(&job);
        true
    }

    /// Runs jobs while the app runs. `signed_in` is checked before each step.
    pub async fn run_forever(self: Arc<Self>, signed_in: impl Fn() -> bool + Send + Sync) {
        loop {
            if signed_in() {
                while self.tick().await {
                    if !signed_in() {
                        break;
                    }
                    tokio::task::yield_now().await;
                    // A waiting job is not due yet; stop spinning once nothing is.
                    if !self.any_due() {
                        break;
                    }
                }
            }
            let _ = tokio::time::timeout(IDLE_CHECK, self.wake.notified()).await;
        }
    }

    fn any_due(&self) -> bool {
        let now = now_ms();
        self.jobs.lock().is_ok_and(|g| g.iter().any(|j| j.due(now)))
    }
}
