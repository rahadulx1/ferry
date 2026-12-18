use crate::{show_main_window, AppState};
use std::sync::atomic::Ordering;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager};

/// Rate used when the speed limiter is toggled on and no limit is configured.
const DEFAULT_LIMIT_BPS: u64 = 1024 * 1024;

pub fn build(app: &AppHandle) -> tauri::Result<()> {
    let add = MenuItem::with_id(app, "add", "Add URL...", true, None::<&str>)?;
    let pause_all = MenuItem::with_id(app, "pause_all", "Pause all", true, None::<&str>)?;
    let limiter = CheckMenuItem::with_id(app, "limiter", "Speed limiter", true, false, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let exit = MenuItem::with_id(app, "exit", "Exit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&add, &pause_all, &limiter, &sep, &exit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Ferry")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "add" => {
                show_main_window(app);
                let _ = app.emit("ferry://ui", "add-url");
            }
            "pause_all" => {
                let m = app.state::<AppState>().manager.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = m.pause_all().await;
                });
            }
            "limiter" => {
                let st = app.state::<AppState>();
                let on = !st.limiter_on.load(Ordering::SeqCst);
                st.limiter_on.store(on, Ordering::SeqCst);
                let configured = st.manager.settings().speed_limit;
                let bps = if !on { 0 } else if configured > 0 { configured } else { DEFAULT_LIMIT_BPS };
                st.manager.set_speed_limit(bps);
                let _ = app.emit("ferry://ui", if on { "limiter-on" } else { "limiter-off" });
            }
            "exit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}
