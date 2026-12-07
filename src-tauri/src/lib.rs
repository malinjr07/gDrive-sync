//! GD Sync desktop app: a Tauri 2 shell around the sync engine. It lives in the
//! system tray; closing the window only hides it.

pub mod commands;
pub mod runner;
pub mod service;
mod tray;

use std::sync::Arc;

use gds_core::config::Config;
use gds_drive::client::DriveClient;
use gds_drive::oauth::ClientCreds;
use gds_drive::token_store::default_store;
use gds_drive::Auth;
use tauri::{Emitter, Manager, WindowEvent};

use crate::commands::AppState;
use crate::runner::{host_name, Runner};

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
    if cfg.client_id.is_empty() {
        if let Some((id, secret)) = service::load_env_creds(std::path::Path::new(".env")) {
            cfg.client_id = id;
            cfg.client_secret = secret;
        }
    }
    let auth = Arc::new(Auth::new(
        ClientCreds {
            client_id: cfg.client_id.clone(),
            client_secret: cfg.client_secret.clone(),
        },
        default_store(&data_dir),
    ));
    let drive = DriveClient::new(Arc::clone(&auth))?;
    let cfg = Arc::new(tokio::sync::Mutex::new(cfg));
    let handle = app.handle().clone();
    let signed_in_auth = Arc::clone(&auth);
    let runner = Arc::new(
        Runner::with_config(data_dir.clone(), drive.clone(), Arc::clone(&cfg))
            .signed_in(move || signed_in_auth.signed_in())
            .on_change(move || {
                let _ = handle.emit("gds://changed", ());
            }),
    );
    app.manage(AppState {
        data_dir,
        cfg,
        auth,
        drive,
        runner: Arc::clone(&runner),
    });
    tauri::async_runtime::spawn(runner.run_forever());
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
            commands::set_client,
            commands::login,
            commands::logout,
            commands::list_drive_folders,
            commands::resolve_drive_folder,
            commands::pick_folder,
            commands::add_pair,
            commands::toggle_pair,
            commands::remove_pair,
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
