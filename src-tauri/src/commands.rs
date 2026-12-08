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

use crate::runner::{ActivityPage, PairStatus, Runner};
use crate::service::{self, SettingsInput};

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
            autostart: app.autolaunch().is_enabled().unwrap_or(false),
        },
        pairs,
        devices,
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
    });
    state.runner.sync_now();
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

/// Quits the app.
#[tauri::command]
pub fn quit(app: AppHandle) {
    app.exit(0);
}
