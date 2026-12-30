//! GD Sync desktop app: a Tauri 2 shell around the sync engine. It lives in the
//! system tray; closing the window only hides it.

pub mod accounts;
pub mod commands;
pub mod conflicts;
pub mod ownership;
pub mod runner;
pub mod service;
mod tray;

use std::sync::Arc;

use gds_core::config::Config;
use gds_drive::oauth::ClientCreds;
use gds_drive::token_store::{account_store, legacy_stores};
use tauri::{Emitter, Manager, WindowEvent};

use crate::accounts::AccountHub;
use crate::commands::AppState;
use crate::runner::host_name;

fn init_logging(dir: &std::path::Path) {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("gd-sync.log"));
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false);
    let _ = match file {
        Ok(f) => builder.with_writer(std::sync::Mutex::new(f)).try_init(),
        Err(_) => builder.try_init(),
    };
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = app.path().app_data_dir()?;
    gds_core::fsutil::create_private_dir(&data_dir)?;
    init_logging(&data_dir);
    let mut cfg = Config::load_or_init(&data_dir, &host_name())?;
    // Upgrade from 0.2 (one sign-in, no account list): works offline.
    let make = |id: &str| account_store(&data_dir, id);
    match gds_drive::accounts::migrate_from_v02(&mut cfg, &data_dir, &legacy_stores(&data_dir), &make) {
        Ok(Some(id)) => {
            tracing::info!("moved the single sign-in of 0.2 to account {id}");
            cfg.save(&data_dir)?;
        }
        Ok(None) => {}
        Err(e) => {
            tracing::error!("could not move the old sign-in to the account list: {e}");
            cfg = Config::load_or_init(&data_dir, &host_name())?;
        }
    }
    let embedded = (
        option_env!("GDS_EMBEDDED_CLIENT_ID").filter(|s| !s.is_empty()),
        option_env!("GDS_EMBEDDED_CLIENT_SECRET").filter(|s| !s.is_empty()),
    );
    let (client_id, client_secret) = service::resolve_creds(
        |k| std::env::var(k).ok(),
        &service::dotenv_candidates(),
        embedded,
        (cfg.client_id.as_str(), cfg.client_secret.as_str()),
    )
    .unwrap_or_default();
    if client_id.is_empty() {
        tracing::warn!(
            "no Google OAuth client configured; set GOOGLE_CLIENT_ID and GOOGLE_CLIENT_SECRET in .env"
        );
    }
    let shared_cfg = Arc::new(tokio::sync::Mutex::new(cfg.clone()));
    let handle = app.handle().clone();
    let hub = Arc::new(AccountHub::new(
        data_dir.clone(),
        Arc::clone(&shared_cfg),
        ClientCreds {
            client_id: client_id.clone(),
            client_secret,
        },
        move || {
            let _ = handle.emit("gds://changed", ());
        },
    ));
    hub.start_all(&cfg);
    app.manage(AppState {
        data_dir,
        cfg: shared_cfg,
        hub: Arc::clone(&hub),
        has_client: !client_id.is_empty(),
    });
    tauri::async_runtime::spawn(async move { hub.refresh_missing_identities().await });
    tray::create(app.handle())?;
    if !std::env::args().any(|a| a == "--minimized") {
        tray::show_main(app.handle());
    }
    Ok(())
}

/// Starts the app.
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main(app)
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(setup)
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                // Keep syncing in the background (UI-010).
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_state,
            commands::add_account,
            commands::disconnect_account,
            commands::remove_account,
            commands::open_legal,
            commands::list_drive_folders,
            commands::search_drive_folders,
            commands::resolve_drive_folder,
            commands::pick_folder,
            commands::add_pair,
            commands::toggle_pair,
            commands::pick_exclude,
            commands::add_exclude,
            commands::remove_exclude,
            commands::get_ignore_file,
            commands::save_ignore_file,
            commands::open_ignore_file,
            commands::remove_pair,
            commands::relocate_local,
            commands::relocate_drive,
            commands::get_conflicts,
            commands::resolve_conflict,
            commands::resolve_all_conflicts,
            commands::reveal_conflict_file,
            commands::get_ownership,
            commands::list_incoming,
            commands::start_transfer,
            commands::accept_transfer,
            commands::ownership_job_action,
            commands::get_left_out,
            commands::run_transfer_again,
            commands::set_paused,
            commands::get_account,
            commands::open_drive,
            commands::open_storage,
            commands::sync_now,
            commands::save_settings,
            commands::set_autostart,
            commands::get_activity,
            commands::open_path,
            commands::quit,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        tracing::error!("GD Sync failed to start: {e}");
        eprintln!("GD Sync failed to start: {e}");
        std::process::exit(1);
    }
}
