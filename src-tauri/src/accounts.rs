//! The Google accounts on this computer. Each account has its own sign-in, Drive
//! client, sync runner and ownership manager, and they all run at the same time:
//! one account being signed out only stops its own folders and transfers (ACCT-010).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, RwLock};

use gds_core::clock;
use gds_core::config::Config;
use gds_core::engine::{Action, Event};
use gds_core::ownership::JobFiles;
use gds_drive::accounts::{fetch_photo, identity_of};
use gds_drive::client::{DriveClient, DriveUser};
use gds_drive::oauth::{ClientCreds, PendingLogin, Token};
use gds_drive::quota::{QuotaGate, ALL_ACCOUNTS_UNITS_PER_MIN};
use gds_drive::token_store::{account_store, MemoryStore, TokenStore};
use gds_drive::Auth;

use crate::conflicts::ConflictStore;
use crate::ownership::OwnershipManager;
use crate::runner::{ActivityPage, PairStatus, Runner, Shared};

/// The Drive client every account uses.
pub type Drive = DriveClient<Auth>;

type Callback = Arc<dyn Fn() + Send + Sync>;
type StoreMaker = Arc<dyn Fn(&str) -> Arc<dyn TokenStore> + Send + Sync>;
type Task = tauri::async_runtime::JoinHandle<()>;

/// Everything that belongs to one account.
pub struct AccountRuntime {
    /// The account's ID on this computer.
    pub id: String,
    /// Its sign-in.
    pub auth: Arc<Auth>,
    /// Its Drive client.
    pub drive: Drive,
    /// Its folder syncing.
    pub runner: Arc<Runner<Drive>>,
    /// Its ownership transfers.
    pub ownership: Arc<OwnershipManager<Drive>>,
    tasks: Mutex<Vec<Task>>,
}

impl AccountRuntime {
    fn stop(&self) {
        if let Ok(mut g) = self.tasks.lock() {
            for t in g.drain(..) {
                t.abort();
            }
        }
    }
}

/// All accounts of this computer.
pub struct AccountHub {
    data_dir: PathBuf,
    cfg: Arc<tokio::sync::Mutex<Config>>,
    creds: RwLock<ClientCreds>,
    /// Counts the requests of all accounts together (ACCT-020).
    quota: Arc<QuotaGate>,
    shared: Shared,
    on_change: Callback,
    make_store: StoreMaker,
    runtimes: Mutex<HashMap<String, Arc<AccountRuntime>>>,
    /// Profile pictures already fetched: account ID, address, picture.
    photos: Mutex<HashMap<String, (String, Option<String>)>>,
}

impl AccountHub {
    /// A hub whose sign-ins live in the OS keychain (or private files).
    #[must_use]
    pub fn new(
        data_dir: PathBuf,
        cfg: Arc<tokio::sync::Mutex<Config>>,
        creds: ClientCreds,
        on_change: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let dir = data_dir.clone();
        Self::with_store_maker(
            data_dir,
            cfg,
            creds,
            on_change,
            Arc::new(move |id: &str| account_store(&dir, id)),
        )
    }

    /// Like [`AccountHub::new`] with another way to store sign-ins (tests).
    #[must_use]
    pub fn with_store_maker(
        data_dir: PathBuf,
        cfg: Arc<tokio::sync::Mutex<Config>>,
        creds: ClientCreds,
        on_change: impl Fn() + Send + Sync + 'static,
        make_store: StoreMaker,
    ) -> Self {
        let pairs = cfg.try_lock().map(|c| c.pairs.clone()).unwrap_or_default();
        let shared = Shared::open(&data_dir, &pairs);
        Self {
            data_dir,
            cfg,
            creds: RwLock::new(creds),
            quota: Arc::new(QuotaGate::per_minute(ALL_ACCOUNTS_UNITS_PER_MIN)),
            shared,
            on_change: Arc::new(on_change),
            make_store,
            runtimes: Mutex::new(HashMap::new()),
            photos: Mutex::new(HashMap::new()),
        }
    }

    fn changed(&self) {
        (self.on_change)();
    }

    /// Creates the runtime of account `id` (not started).
    pub fn build(&self, id: &str) -> Result<Arc<AccountRuntime>, String> {
        let creds = self.creds.read().map_err(|_| "busy".to_string())?.clone();
        let auth = Arc::new(Auth::new(creds, (self.make_store)(id)));
        let drive = DriveClient::new(Arc::clone(&auth))
            .map_err(|e| e.to_string())?
            .with_shared_quota(Arc::clone(&self.quota));
        let signed = Arc::clone(&auth);
        let cb = Arc::clone(&self.on_change);
        let runner = Arc::new(
            Runner::with_shared_for(
                self.data_dir.clone(),
                drive.clone(),
                Arc::clone(&self.cfg),
                self.shared.clone(),
                Some(id),
            )
            .signed_in(move || signed.signed_in())
            .on_change(move || cb()),
        );
        let owners = Arc::new(
            OwnershipManager::new(&self.data_dir, drive.clone(), Arc::clone(&self.cfg)).for_account(id),
        );
        let cb = Arc::clone(&self.on_change);
        owners.set_on_change(move || cb());
        let rt = Arc::new(AccountRuntime {
            id: id.to_string(),
            auth,
            drive,
            runner,
            ownership: owners,
            tasks: Mutex::new(Vec::new()),
        });
        self.runtimes
            .lock()
            .map_err(|_| "busy".to_string())?
            .insert(id.to_string(), Arc::clone(&rt));
        Ok(rt)
    }

    /// Starts the background loops of one account.
    pub fn start(&self, rt: &Arc<AccountRuntime>) {
        let runner = Arc::clone(&rt.runner);
        let first = tauri::async_runtime::spawn(runner.run_forever());
        let owners = Arc::clone(&rt.ownership);
        let auth = Arc::clone(&rt.auth);
        let second = tauri::async_runtime::spawn(owners.run_forever(move || auth.signed_in()));
        if let Ok(mut g) = rt.tasks.lock() {
            g.push(first);
            g.push(second);
        }
    }

    /// Builds and starts every account in the settings.
    pub fn start_all(&self, cfg: &Config) {
        for a in &cfg.accounts {
            match self.build(&a.id) {
                Ok(rt) => self.start(&rt),
                Err(e) => tracing::error!("could not set up account {}: {e}", a.id),
            }
        }
    }

    /// One account's runtime.
    pub fn get(&self, id: &str) -> Result<Arc<AccountRuntime>, String> {
        self.runtimes
            .lock()
            .map_err(|_| "busy".to_string())?
            .get(id)
            .cloned()
            .ok_or_else(|| "That Google account is not on this computer.".to_string())
    }

    /// All accounts' runtimes.
    #[must_use]
    pub fn all(&self) -> Vec<Arc<AccountRuntime>> {
        self.runtimes
            .lock()
            .map(|g| g.values().cloned().collect())
            .unwrap_or_default()
    }

    /// Whether account `id` has a stored sign-in.
    #[must_use]
    pub fn is_signed_in(&self, id: &str) -> bool {
        self.get(id).is_ok_and(|rt| rt.auth.signed_in())
    }

    /// Whether any account is signed in.
    #[must_use]
    pub fn any_signed_in(&self) -> bool {
        self.all().iter().any(|rt| rt.auth.signed_in())
    }

    fn creds(&self) -> Result<ClientCreds, String> {
        Ok(self.creds.read().map_err(|_| "busy".to_string())?.clone())
    }

    /// Starts a browser sign-in that belongs to no account yet: nothing is stored
    /// until [`AccountHub::add_signed_in`] knows who signed in.
    pub async fn begin_login(&self) -> Result<PendingLogin, String> {
        let tmp = Auth::new(self.creds()?, Arc::new(MemoryStore::default()));
        tmp.begin_login().await.map_err(|e| e.to_string())
    }

    /// Asks Google who a fresh token belongs to.
    pub async fn who_is(&self, token: &Token) -> Result<DriveUser, String> {
        let tmp = Arc::new(Auth::new(self.creds()?, Arc::new(MemoryStore::default())));
        tmp.store_new_token(token.clone()).map_err(|e| e.to_string())?;
        let drive = DriveClient::new(tmp).map_err(|e| e.to_string())?;
        drive.about().await.map_err(|e| e.to_string())
    }

    /// Brings an account's recorded name, email and Google ID up to date.
    pub async fn refresh_identity(&self, id: &str, user: &DriveUser) {
        let who = identity_of(user);
        let mut cfg = self.cfg.lock().await;
        let mut draft = cfg.clone();
        let Some(a) = draft.accounts.iter_mut().find(|a| a.id == id) else {
            return;
        };
        let before = a.clone();
        if !who.email.is_empty() {
            a.email.clone_from(&who.email);
        }
        if !who.name.is_empty() {
            a.name.clone_from(&who.name);
        }
        if who.google_id.is_some() {
            a.google_id.clone_from(&who.google_id);
        }
        if *a != before && draft.save(&self.data_dir).is_ok() {
            *cfg = draft;
            drop(cfg);
            self.changed();
        }
    }

    /// For accounts upgraded from 0.2 (email not recorded yet): asks Google who they are.
    pub async fn refresh_missing_identities(&self) {
        let missing: Vec<String> = self
            .cfg
            .lock()
            .await
            .accounts
            .iter()
            .filter(|a| a.email.is_empty() && !a.disconnected)
            .map(|a| a.id.clone())
            .collect();
        for id in missing {
            let Ok(rt) = self.get(&id) else { continue };
            if !rt.auth.signed_in() {
                continue;
            }
            if let Ok(me) = rt.drive.about().await {
                self.refresh_identity(&id, &me).await;
            }
        }
    }

    /// Records a finished sign-in. A new account is added and started; an account
    /// that is already here (same Google ID, else same email) only gets its sign-in
    /// updated, so it never appears twice and its folders carry on (ACCT-003).
    /// Returns the account's ID.
    pub async fn add_signed_in(&self, mut token: Token, user: &DriveUser) -> Result<String, String> {
        let who = identity_of(user);
        let id = {
            let mut cfg = self.cfg.lock().await;
            let mut draft = cfg.clone();
            let id = draft.upsert_account(&who).map_err(|e| e.to_string())?;
            draft.save(&self.data_dir).map_err(|e| e.to_string())?;
            *cfg = draft;
            id
        };
        let rt = if let Ok(rt) = self.get(&id) {
            rt
        } else {
            let rt = self.build(&id)?;
            self.start(&rt);
            rt
        };
        if !who.email.is_empty() {
            token.email = Some(who.email.clone());
        }
        rt.auth.store_new_token(token).map_err(|e| e.to_string())?;
        self.note(Event {
            time_ms: clock::to_ms(std::time::SystemTime::now()),
            pair: String::new(),
            action: Action::Signin,
            path: String::new(),
            device: None,
            detail: Some(format!(
                "Signed in as {}",
                if who.email.is_empty() { "your Google account" } else { &who.email }
            )),
            conflict: None,
        });
        rt.runner.sync_now();
        rt.ownership.resume_after_sign_in();
        self.changed();
        Ok(id)
    }

    /// Takes one account off this computer: revokes and deletes its sign-in. Its
    /// folders stay listed and wait; files are never touched (ACCT-005).
    pub async fn disconnect(&self, id: &str) -> Result<(), String> {
        let rt = self.get(id)?;
        rt.auth.logout().await.map_err(|e| e.to_string())?;
        {
            let mut cfg = self.cfg.lock().await;
            let mut draft = cfg.clone();
            if let Some(a) = draft.accounts.iter_mut().find(|a| a.id == id) {
                a.disconnected = true;
            }
            draft.save(&self.data_dir).map_err(|e| e.to_string())?;
            *cfg = draft;
        }
        rt.runner.sync_now();
        self.changed();
        Ok(())
    }

    /// Forgets a disconnected account that has no folders left.
    pub async fn remove(&self, id: &str) -> Result<(), String> {
        {
            let mut cfg = self.cfg.lock().await;
            let mut draft = cfg.clone();
            draft.remove_account(id).map_err(|e| e.to_string())?;
            draft.save(&self.data_dir).map_err(|e| e.to_string())?;
            *cfg = draft;
        }
        let rt = self.runtimes.lock().ok().and_then(|mut g| g.remove(id));
        if let Some(rt) = rt {
            rt.stop();
            let files = JobFiles::new(&self.data_dir);
            for j in rt.ownership.jobs() {
                files.remove(&j.id);
            }
        }
        if let Ok(mut g) = self.photos.lock() {
            g.remove(id);
        }
        self.changed();
        Ok(())
    }

    /// Asks every account for an immediate sync.
    pub fn sync_now(&self) {
        for rt in self.all() {
            rt.runner.sync_now();
        }
    }

    /// The ownership manager that has job `job_id`.
    pub fn owner_of_job(&self, job_id: &str) -> Result<Arc<AccountRuntime>, String> {
        self.all()
            .into_iter()
            .find(|rt| rt.ownership.has_job(job_id))
            .ok_or_else(|| "No such transfer.".to_string())
    }

    /// Status of every folder of every account.
    #[must_use]
    pub fn status(&self) -> HashMap<String, PairStatus> {
        self.shared.status()
    }

    /// Conflicts waiting for the user, over all accounts.
    #[must_use]
    pub fn conflicts(&self) -> Arc<ConflictStore> {
        self.shared.conflicts()
    }

    /// One page of activity, newest first, over all accounts.
    #[must_use]
    pub fn activity_page(&self, offset: usize, limit: usize) -> ActivityPage {
        self.shared.activity_page(offset, limit)
    }

    /// Records an app-level event.
    pub fn note(&self, e: Event) {
        self.shared.note(e);
        self.changed();
    }

    /// The profile picture of account `id`, as a `data:` URL. Fetched by Rust from
    /// Google's picture host without the sign-in token, and remembered while the
    /// address stays the same.
    pub async fn photo(&self, id: &str, link: Option<&str>) -> Option<String> {
        let link = link.filter(|l| !l.is_empty())?;
        if let Some((l, data)) = self.photos.lock().ok().and_then(|g| g.get(id).cloned()) {
            if l == link {
                return data;
            }
        }
        let data = fetch_photo(link).await;
        if let Ok(mut g) = self.photos.lock() {
            g.insert(id.to_string(), (link.to_string(), data.clone()));
        }
        data
    }
}
