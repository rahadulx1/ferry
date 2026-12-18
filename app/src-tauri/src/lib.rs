//! Ferry desktop shell: hosts the same service as the CLI daemon (Manager + ferry-ipc
//! socket server) inside the app process and exposes it to the React UI.
mod commands;
mod tray;

use ferry_core::settings::default_data_dir;
use ferry_core::{Event, Manager};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use tauri::{Emitter, Manager as _};
use tauri_plugin_notification::NotificationExt;

/// Event channel name the UI listens on.
pub const EVENT_CHANNEL: &str = "ferry://event";

pub struct AppState {
    pub manager: Manager,
    pub data_dir: PathBuf,
    pub limiter_on: AtomicBool,
    // Kept alive for the lifetime of the app: socket server and data-dir lock.
    _server: ferry_ipc::ServerHandle,
    _lock: std::fs::File,
}

fn forward_events(app: tauri::AppHandle, manager: Manager) {
    let mut rx = manager.subscribe();
    tauri::async_runtime::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let _ = app.emit(EVENT_CHANNEL, &ev);
                    match &ev {
                        Event::Status { id, status, .. } if *status == ferry_core::Status::Completed => {
                            if let Ok(row) = manager.store().get(*id).await {
                                let _ = app
                                    .notification()
                                    .builder()
                                    .title("Download complete")
                                    .body(row.file_name)
                                    .show();
                            }
                        }
                        Event::QueueFinished { after_finish, .. } if after_finish == "exit" => {
                            app.exit(0);
                        }
                        // `sleep`, `shutdown` and `command:` are not performed yet.
                        _ => {}
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(_) => break,
            }
        }
    });
}

pub fn show_main_window(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            show_main_window(app);
            // `ferry://...` links arrive as arguments on Windows and Linux.
            for a in args.iter().filter(|a| a.starts_with("ferry://")) {
                let _ = app.emit("ferry://deep-link", a.clone());
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_deep_link::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--minimized"]),
        ))
        .setup(|app| {
            let data_dir = default_data_dir();
            let (manager, server, lock, exit) = tauri::async_runtime::block_on(ferry_cli::daemon::start(&data_dir))?;
            // a queue's "exit" after-finish action asks the whole app to quit
            let quit = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                exit.notified().await;
                quit.exit(0);
            });
            forward_events(app.handle().clone(), manager.clone());
            app.manage(AppState {
                manager,
                data_dir,
                limiter_on: AtomicBool::new(false),
                _server: server,
                _lock: lock,
            });
            tray::build(app.handle())?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window hides it to the tray; Exit in the tray menu quits.
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_downloads,
            commands::add_download,
            commands::pause,
            commands::resume,
            commands::pause_all,
            commands::remove,
            commands::set_speed_limit,
            commands::get_settings,
            commands::set_settings,
            commands::list_categories,
            commands::list_queues,
            commands::update_queue,
            commands::create_queue,
            commands::get_prefs,
            commands::set_prefs,
            commands::open_path,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        eprintln!("ferry failed to start: {e}");
        std::process::exit(1);
    }
}
