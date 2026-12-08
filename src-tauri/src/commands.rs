//! IPC commands called by the UI. Every input is validated here in Rust (SEC-010);
//! the UI's own checks are only for convenience.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gds_core::clock;
use gds_core::config::{Config, PairConfig};
use gds_core::engine::{Action, Event};
use gds_core::names::Os;
use gds_core::remote::{Remote, RemoteFile};
use gds_drive::client::DriveClient;
use gds_drive::links::parse_folder_link;
use gds_drive::Auth;
use serde::Serialize;
use tauri::{AppHandle, Emitter as _, State};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_dialog::DialogExt as _;
use tauri_plugin_opener::OpenerExt as _;

use crate::conflicts::{self, Choice, ConflictStore, FileFacts};
use crate::ownership::OwnershipManager;
use crate::runner::{ActivityPage, PairStatus, Runner};
use crate::service::{self, SettingsInput};
use gds_core::config::random_id;
use gds_core::ownership::{valid_email, Direction, Failure, Incoming, Job, OwnershipApi, Scope, Status};
use gds_drive::client::StorageQuota;

/// Everything the commands share.
pub struct AppState {
    /// App data folder.
    pub data_dir: PathBuf,
    /// Settings and pairs (shared with the runner).
    pub cfg: Arc<tokio::sync::Mutex<Config>>,
    /// Google sign-in.
    pub auth: Arc<Auth>,
    /// Drive client.
    pub drive: DriveClient<Auth>,
    /// Background sync loop.
    pub runner: Arc<Runner<DriveClient<Auth>>>,
    /// Ownership transfers (v0.2.0).
    pub ownership: Arc<OwnershipManager<DriveClient<Auth>>>,
    /// Whether a Google OAuth client was found (`.env`, environment or build).
    pub has_client: bool,
}

type CmdResult<T> = Result<T, String>;

/// This device, for the UI.
#[derive(Serialize)]
pub struct DeviceView {
    id: String,
    name: String,
}

/// Settings, for the UI.
#[derive(Serialize)]
pub struct SettingsView {
    recovery_path: String,
    retention_days: u32,
    interval_secs: u32,
    parallel_files: u32,
    parallel_mb: u32,
    ownership_batch: u32,
    ownership_wait_min: u32,
    autostart: bool,
}

/// A pair with its status, for the UI.
#[derive(Serialize)]
pub struct PairView {
    #[serde(flatten)]
    pair: PairConfig,
    status: PairStatus,
}

/// One row of the Devices tab.
#[derive(Serialize)]
pub struct DeviceRow {
    name: String,
    files: usize,
    last_sync_ms: Option<i64>,
    this: bool,
}

/// What the UI shows.
#[derive(Serialize)]
pub struct StateView {
    version: &'static str,
    has_client: bool,
    signed_in: bool,
    email: Option<String>,
    device: DeviceView,
    settings: SettingsView,
    pairs: Vec<PairView>,
    devices: Vec<DeviceRow>,
    /// Conflicts waiting for review.
    conflicts: usize,
    /// All syncing paused from the toolbar.
    paused: bool,
}

/// The account menu (UI-020).
#[derive(Serialize)]
pub struct AccountView {
    name: String,
    email: String,
    device: String,
    storage: Option<StorageQuota>,
}

/// A Drive folder in the picker.
#[derive(Serialize)]
pub struct FolderView {
    id: String,
    name: String,
    owner: String,
    can_edit: bool,
}

impl From<RemoteFile> for FolderView {
    fn from(f: RemoteFile) -> Self {
        let owner = if f.owned_by_me {
            "me".to_string()
        } else {
            f.owner.unwrap_or_default()
        };
        Self {
            id: f.id,
            name: f.name,
            owner,
            can_edit: f.can_add_children,
        }
    }
}

async fn save(state: &AppState, cfg: &Config) -> CmdResult<()> {
    cfg.save(&state.data_dir).map_err(|e| e.to_string())
}

/// Everything the UI shows.
#[tauri::command]
pub async fn get_state(app: AppHandle, state: State<'_, AppState>) -> CmdResult<StateView> {
    let cfg = state.cfg.lock().await.clone();
    let status = state.runner.status();
    let mut devs: BTreeMap<String, DeviceRow> = BTreeMap::new();
    let mut pairs = Vec::with_capacity(cfg.pairs.len());
    for p in &cfg.pairs {
        let st = status.get(&p.id).cloned().unwrap_or_else(|| PairStatus {
            state: "idle".into(),
            ..PairStatus::default()
        });
        for d in &st.last.devices {
            let row = devs.entry(d.name.clone()).or_insert_with(|| DeviceRow {
                name: d.name.clone(),
                files: 0,
                last_sync_ms: None,
                this: false,
            });
            row.files += d.files;
            row.last_sync_ms = row.last_sync_ms.max(d.last_sync_ms);
        }
        pairs.push(PairView {
            pair: p.clone(),
            status: st,
        });
    }
    devs.entry(cfg.device_name.clone())
        .or_insert_with(|| DeviceRow {
            name: cfg.device_name.clone(),
            files: 0,
            last_sync_ms: None,
            this: false,
        })
        .this = true;
    let mut devices: Vec<DeviceRow> = devs.into_values().collect();
    devices.sort_by_key(|d| (!d.this, std::cmp::Reverse(d.last_sync_ms)));
    Ok(StateView {
        version: env!("CARGO_PKG_VERSION"),
        has_client: state.has_client,
        signed_in: state.auth.signed_in(),
        email: state.auth.email(),
        device: DeviceView {
            id: cfg.device_id.clone(),
            name: cfg.device_name.clone(),
        },
        settings: SettingsView {
            recovery_path: cfg.recovery_path.display().to_string(),
            retention_days: cfg.retention_days,
            interval_secs: cfg.interval_secs,
            parallel_files: cfg.parallel_files,
            parallel_mb: cfg.parallel_mb,
            ownership_batch: cfg.ownership_batch,
            ownership_wait_min: cfg.ownership_wait_min,
            autostart: app.autolaunch().is_enabled().unwrap_or(false),
        },
        pairs,
        devices,
        conflicts: state.runner.conflicts().list().len(),
        paused: cfg.paused,
    })
}

/// Opens Google's sign-in page in the system browser (RFC 8252) and waits for it to
/// finish. The UI moves to the main screens as soon as this returns.
#[tauri::command]
pub async fn login(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    if !state.has_client {
        return Err("No Google OAuth client is configured. Put GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET in the .env file and restart GD Sync.".into());
    }
    let pending = state.auth.begin_login().await.map_err(|e| e.to_string())?;
    app.opener()
        .open_url(pending.auth_url.clone(), None::<&str>)
        .map_err(|e| e.to_string())?;
    let token = pending
        .wait(Duration::from_secs(600))
        .await
        .map_err(|e| e.to_string())?;
    state.auth.store_new_token(token).map_err(|e| e.to_string())?;
    if let Ok(me) = state.drive.about().await {
        let _ = state.auth.set_email(me.email_address);
    }
    state.runner.note(Event {
        time_ms: clock::to_ms(std::time::SystemTime::now()),
        pair: String::new(),
        action: Action::Signin,
        path: String::new(),
        device: None,
        detail: Some(format!(
            "Signed in as {}",
            state.auth.email().unwrap_or_else(|| "your Google account".into())
        )),
        conflict: None,
    });
    state.runner.sync_now();
    state.ownership.resume_after_sign_in();
    let _ = app.emit("gds://changed", ());
    Ok(())
}

/// Signs out (revokes and deletes the token).
#[tauri::command]
pub async fn logout(state: State<'_, AppState>) -> CmdResult<()> {
    state.auth.logout().await.map_err(|e| e.to_string())
}

/// Folders for the picker: a place (`root`, `shared`, `starred`, `recent`, `drives`, `computers`) or a folder ID.
#[tauri::command]
pub async fn list_drive_folders(state: State<'_, AppState>, parent: String) -> CmdResult<Vec<FolderView>> {
    const PLACES: [&str; 6] = ["root", "shared", "starred", "recent", "drives", "computers"];
    if !PLACES.contains(&parent.as_str()) && !service::valid_drive_id(&parent) {
        return Err("Invalid folder.".into());
    }
    let folders = state
        .drive
        .list_folders(&parent)
        .await
        .map_err(|e| e.to_string())?;
    Ok(folders.into_iter().map(FolderView::from).collect())
}

/// Searches folders by name for the picker's search box.
#[tauri::command]
pub async fn search_drive_folders(state: State<'_, AppState>, text: String) -> CmdResult<Vec<FolderView>> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 200 {
        return Ok(Vec::new());
    }
    let folders = state
        .drive
        .search_folders(text)
        .await
        .map_err(|e| e.to_string())?;
    Ok(folders.into_iter().map(FolderView::from).collect())
}

/// Looks up a pasted folder link or ID.
#[tauri::command]
pub async fn resolve_drive_folder(state: State<'_, AppState>, query: String) -> CmdResult<FolderView> {
    let id = parse_folder_link(&query).ok_or("Paste a Google Drive folder link or folder ID.")?;
    let f = state
        .drive
        .get_file(&id)
        .await
        .map_err(|e| format!("Could not open that folder: {e}"))?;
    if !f.is_folder() {
        return Err("That link is a file, not a folder.".into());
    }
    Ok(f.into())
}

/// Native folder picker (runs in Rust, so the webview needs no dialog permission).
#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> CmdResult<Option<String>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |p| {
        let _ = tx.send(p);
    });
    let picked = rx.await.map_err(|e| e.to_string())?;
    Ok(picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string()))
}

/// Starts mirroring a Drive folder to a local folder.
#[tauri::command]
pub async fn add_pair(
    state: State<'_, AppState>,
    remote_id: String,
    local_path: String,
) -> CmdResult<PairConfig> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    let pair = service::add_pair(
        &state.drive,
        &mut draft,
        &state.data_dir,
        &remote_id,
        &PathBuf::from(local_path.trim()),
        Os::current(),
    )
    .await?;
    let path = state.drive.folder_path(&pair.remote_id).await.unwrap_or_default();
    if let Some(p) = draft.pairs.iter_mut().find(|p| p.id == pair.id) {
        p.remote_path = path;
    }
    save(&state, &draft).await?;
    *cfg = draft;
    drop(cfg);
    state.runner.sync_now();
    Ok(pair)
}

/// Pauses or resumes a pair.
#[tauri::command]
pub async fn toggle_pair(state: State<'_, AppState>, id: String) -> CmdResult<bool> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    let on = service::toggle_pair(&mut draft, &id)?;
    save(&state, &draft).await?;
    *cfg = draft;
    drop(cfg);
    state.runner.sync_now();
    Ok(on)
}

/// Stops mirroring a pair (files are kept).
#[tauri::command]
pub async fn remove_pair(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    service::remove_pair(&mut draft, &state.data_dir, &id)?;
    save(&state, &draft).await?;
    *cfg = draft;
    Ok(())
}

/// "Locate folder" for a pair whose folder on this computer went missing.
#[tauri::command]
pub async fn relocate_local(state: State<'_, AppState>, id: String, local_path: String) -> CmdResult<()> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    service::relocate_local(
        &mut draft,
        &state.data_dir,
        &id,
        &PathBuf::from(local_path.trim()),
        Os::current(),
    )?;
    save(&state, &draft).await?;
    *cfg = draft;
    drop(cfg);
    state.runner.sync_now();
    Ok(())
}

/// "Locate folder" for a pair whose Drive folder went missing.
#[tauri::command]
pub async fn relocate_drive(state: State<'_, AppState>, id: String, remote_id: String) -> CmdResult<()> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    service::relocate_drive(
        &state.drive,
        &mut draft,
        &state.data_dir,
        &id,
        remote_id.trim(),
        Os::current(),
    )
    .await?;
    if let Some(p) = draft.pairs.iter_mut().find(|p| p.id == id) {
        p.remote_path = state.drive.folder_path(&p.remote_id).await.unwrap_or_default();
    }
    save(&state, &draft).await?;
    *cfg = draft;
    drop(cfg);
    state.runner.sync_now();
    Ok(())
}

/// A conflict as the review screen shows it (UI-019).
#[derive(Serialize)]
pub struct ConflictView {
    id: String,
    time_ms: i64,
    pair: String,
    path: String,
    kept_from: Option<String>,
    other_from: String,
    /// The newer version, in the mirrored folder (None if it is gone).
    current: Option<FileFacts>,
    /// The older version, in the recovery folder.
    other: Option<FileFacts>,
}

/// Conflicts waiting for the user, newest first.
#[tauri::command]
pub async fn get_conflicts(state: State<'_, AppState>) -> CmdResult<Vec<ConflictView>> {
    let cfg = state.cfg.lock().await.clone();
    Ok(state
        .runner
        .conflicts()
        .list()
        .into_iter()
        .filter_map(|r| {
            let pair = cfg.pairs.iter().find(|p| p.id == r.pair_id)?;
            let current = conflicts::current_path(&pair.local_path, &r.path).ok()?;
            Some(ConflictView {
                current: conflicts::facts(&current),
                other: conflicts::facts(&r.other_copy),
                id: r.id,
                time_ms: r.time_ms,
                pair: pair.remote_name.clone(),
                path: r.path,
                kept_from: r.kept_from,
                other_from: r.other_from,
            })
        })
        .collect())
}

fn resolve_one(cfg: &Config, store: &ConflictStore, id: &str, choice: Choice) -> Result<(), String> {
    let rec = store.get(id).ok_or("This conflict was already resolved.")?;
    let pair = cfg
        .pairs
        .iter()
        .find(|p| p.id == rec.pair_id)
        .ok_or("This folder is no longer mirrored.")?;
    conflicts::resolve(
        &rec,
        &pair.local_path,
        &cfg.recovery_path,
        choice,
        std::time::SystemTime::now(),
    )?;
    store.remove(id);
    Ok(())
}

/// Keeps the newer version, the older one, or both.
#[tauri::command]
pub async fn resolve_conflict(state: State<'_, AppState>, id: String, choice: Choice) -> CmdResult<()> {
    let cfg = state.cfg.lock().await.clone();
    resolve_one(&cfg, &state.runner.conflicts(), &id, choice)?;
    state.runner.sync_now();
    Ok(())
}

/// Applies one choice to every open conflict; returns how many could not be resolved.
#[tauri::command]
pub async fn resolve_all_conflicts(state: State<'_, AppState>, choice: Choice) -> CmdResult<usize> {
    let cfg = state.cfg.lock().await.clone();
    let store = state.runner.conflicts();
    let failed = store
        .list()
        .iter()
        .filter(|r| resolve_one(&cfg, &store, &r.id, choice).is_err())
        .count();
    state.runner.sync_now();
    Ok(failed)
}

/// Shows one version of a conflicted file in the file manager (never opens or
/// runs it). `which` is "newer" or "older".
#[tauri::command]
pub async fn reveal_conflict_file(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    which: String,
) -> CmdResult<()> {
    let cfg = state.cfg.lock().await.clone();
    let rec = state
        .runner
        .conflicts()
        .get(&id)
        .ok_or("This conflict was already resolved.")?;
    let path = match which.as_str() {
        "older" => rec.other_copy.clone(),
        "newer" => {
            let pair = cfg
                .pairs
                .iter()
                .find(|p| p.id == rec.pair_id)
                .ok_or("This folder is no longer mirrored.")?;
            conflicts::current_path(&pair.local_path, &rec.path)?
        }
        _ => return Err("Unknown version.".into()),
    };
    if !path.is_file() {
        return Err("That file is not there anymore.".into());
    }
    app.opener().reveal_item_in_dir(path).map_err(|e| e.to_string())
}

/// One ownership job, for the Ownership tab (OWN-014).
#[derive(Serialize)]
pub struct JobView {
    id: String,
    direction: Direction,
    scope: Scope,
    root_id: String,
    root_name: String,
    email: String,
    created_ms: i64,
    status: Status,
    next_at_ms: Option<i64>,
    /// Items found so far.
    found: u64,
    /// Items still to handle.
    left: u64,
    done: u64,
    skipped: u64,
    failed: u64,
    failures: Vec<Failure>,
    batches: u32,
    last_error: Option<String>,
}

impl From<Job> for JobView {
    fn from(j: Job) -> Self {
        Self {
            left: j.queue.len() as u64,
            found: j.total,
            failures: j.failures.into_iter().take(20).collect(),
            id: j.id,
            direction: j.direction,
            scope: j.scope,
            root_id: j.root_id,
            root_name: j.root_name,
            email: j.email,
            created_ms: j.created_ms,
            status: j.status,
            next_at_ms: j.next_at_ms,
            done: j.done,
            skipped: j.skipped,
            failed: j.failed,
            batches: j.batches,
            last_error: j.last_error,
        }
    }
}

/// The Ownership tab.
#[derive(Serialize)]
pub struct OwnershipView {
    jobs: Vec<JobView>,
    batch: u32,
    wait_min: u32,
}

/// Ownership jobs and batch settings.
#[tauri::command]
pub async fn get_ownership(state: State<'_, AppState>) -> CmdResult<OwnershipView> {
    let cfg = state.cfg.lock().await;
    Ok(OwnershipView {
        jobs: state.ownership.jobs().into_iter().map(JobView::from).collect(),
        batch: cfg.ownership_batch,
        wait_min: cfg.ownership_wait_min,
    })
}

/// Folders other people offered to this account.
#[tauri::command]
pub async fn list_incoming(state: State<'_, AppState>) -> CmdResult<Vec<Incoming>> {
    state.ownership.api().incoming().await.map_err(|e| e.to_string())
}

/// Starts offering a folder (or the folder and everything inside) to `email`.
#[tauri::command]
pub async fn start_transfer(
    state: State<'_, AppState>,
    folder_id: String,
    email: String,
    scope: Scope,
) -> CmdResult<()> {
    let email = email.trim().to_lowercase();
    if !valid_email(&email) {
        return Err("Enter the new owner's Google email address.".into());
    }
    if !service::valid_drive_id(&folder_id) {
        return Err("That is not a valid Google Drive folder.".into());
    }
    if state
        .auth
        .email()
        .is_some_and(|me| me.eq_ignore_ascii_case(&email))
    {
        return Err("That is your own account.".into());
    }
    let api = state.ownership.api();
    let root = api.item(&folder_id).await.map_err(|e| e.to_string())?;
    if !root.owned_by_me {
        return Err(format!(
            "You don't own \"{}\", so you can't transfer it. (Items in shared drives belong to the shared drive.)",
            root.name
        ));
    }
    if state
        .ownership
        .jobs()
        .iter()
        .any(|j| j.active() && j.direction == Direction::Send && j.root_id == root.id)
    {
        return Err("This folder is already being transferred.".into());
    }
    let job = Job::new(
        random_id(8),
        Direction::Send,
        scope,
        &root,
        &email,
        clock::to_ms(std::time::SystemTime::now()),
    );
    state.ownership.add(job);
    Ok(())
}

/// Starts accepting a folder offered to this account.
#[tauri::command]
pub async fn accept_transfer(
    state: State<'_, AppState>,
    folder_id: String,
    scope: Scope,
    from: Option<String>,
) -> CmdResult<()> {
    if !service::valid_drive_id(&folder_id) {
        return Err("That is not a valid Google Drive folder.".into());
    }
    let root = state
        .ownership
        .api()
        .item(&folder_id)
        .await
        .map_err(|e| e.to_string())?;
    if root.owned_by_me && scope == Scope::FolderOnly {
        return Err("You already own this folder.".into());
    }
    if state
        .ownership
        .jobs()
        .iter()
        .any(|j| j.active() && j.direction == Direction::Accept && j.root_id == root.id)
    {
        return Err("This folder is already being accepted.".into());
    }
    let from = from.or_else(|| root.owner.clone()).unwrap_or_default();
    let job = Job::new(
        random_id(8),
        Direction::Accept,
        scope,
        &root,
        &from,
        clock::to_ms(std::time::SystemTime::now()),
    );
    state.ownership.add(job);
    Ok(())
}

/// Pause, resume, cancel or remove an ownership job.
#[tauri::command]
pub async fn ownership_job_action(state: State<'_, AppState>, id: String, action: String) -> CmdResult<()> {
    match action.as_str() {
        "pause" => state.ownership.update(&id, Job::pause),
        "resume" => state.ownership.update(&id, Job::resume),
        "cancel" => state.ownership.update(&id, Job::cancel),
        "remove" => state.ownership.remove(&id),
        _ => Err("Unknown action.".into()),
    }
}

/// Syncs every pair now.
#[tauri::command]
pub async fn sync_now(state: State<'_, AppState>) -> CmdResult<()> {
    state.runner.sync_now();
    Ok(())
}

/// Saves the settings form.
#[tauri::command]
pub async fn save_settings(state: State<'_, AppState>, input: SettingsInput) -> CmdResult<()> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    service::apply_settings(&mut draft, input, Os::current())?;
    std::fs::create_dir_all(&draft.recovery_path)
        .map_err(|e| format!("Could not create the recovery folder: {e}"))?;
    save(&state, &draft).await?;
    *cfg = draft;
    Ok(())
}

/// Turns start-at-login on or off.
#[tauri::command]
pub async fn set_autostart(app: AppHandle, on: bool) -> CmdResult<()> {
    let auto = app.autolaunch();
    let result = if on { auto.enable() } else { auto.disable() };
    result.map_err(|e| e.to_string())
}

/// Recent activity, newest first.
#[tauri::command]
pub async fn get_activity(
    state: State<'_, AppState>,
    limit: usize,
    offset: Option<usize>,
) -> CmdResult<ActivityPage> {
    Ok(state
        .runner
        .activity_page(offset.unwrap_or(0), limit.clamp(1, 500)))
}

/// Opens a mirrored folder or the recovery folder in the file manager.
#[tauri::command]
pub async fn open_path(app: AppHandle, state: State<'_, AppState>, path: String) -> CmdResult<()> {
    let cfg = state.cfg.lock().await.clone();
    let p = PathBuf::from(&path);
    service::check_open_path(&cfg, &p)?;
    std::fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Pauses or resumes all syncing (UI-020).
#[tauri::command]
pub async fn set_paused(state: State<'_, AppState>, paused: bool) -> CmdResult<()> {
    let mut cfg = state.cfg.lock().await;
    let mut draft = cfg.clone();
    draft.paused = paused;
    save(&state, &draft).await?;
    *cfg = draft;
    drop(cfg);
    state.runner.sync_now();
    Ok(())
}

/// Name, email and storage of the signed-in account, for the account menu.
#[tauri::command]
pub async fn get_account(state: State<'_, AppState>) -> CmdResult<AccountView> {
    let device = state.cfg.lock().await.device_name.clone();
    let me = state.drive.about().await.map_err(|e| e.to_string())?;
    Ok(AccountView {
        name: me.display_name,
        email: me.email_address,
        device,
        storage: state.drive.storage_quota().await.ok(),
    })
}

/// Opens Google Drive in the browser: a mirrored folder, or Drive's home.
/// Only drive.google.com URLs built here are opened.
#[tauri::command]
pub async fn open_drive(app: AppHandle, folder_id: Option<String>) -> CmdResult<()> {
    let url = match folder_id.as_deref() {
        Some(id) if service::valid_drive_id(id) => format!("https://drive.google.com/drive/folders/{id}"),
        Some(_) => return Err("That is not a valid Google Drive folder.".into()),
        None => "https://drive.google.com/drive/my-drive".to_string(),
    };
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Opens Google's storage page.
#[tauri::command]
pub async fn open_storage(app: AppHandle) -> CmdResult<()> {
    app.opener()
        .open_url("https://one.google.com/storage", None::<&str>)
        .map_err(|e| e.to_string())
}

/// Quits the app.
#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}
