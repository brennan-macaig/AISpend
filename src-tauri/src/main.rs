#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod usage;

use std::sync::Mutex;
use std::time::Duration;
use tauri::{
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Rect, State, WindowEvent,
};
use usage::{compute, short_tokens, Usage};

struct AppState {
    selected: Mutex<String>,
}

#[tauri::command]
fn get_usage(state: State<AppState>, profile: Option<String>) -> Usage {
    if let Some(p) = profile {
        *state.selected.lock().unwrap() = p;
    }
    let sel = state.selected.lock().unwrap().clone();
    compute(&sel)
}

#[tauri::command]
fn set_profile(app: AppHandle, state: State<AppState>, profile: String) -> Usage {
    *state.selected.lock().unwrap() = profile.clone();
    let u = compute(&profile);
    update_title(&app, &u);
    u
}

fn update_title(app: &AppHandle, u: &Usage) {
    if let Some(tray) = app.tray_by_id("main") {
        let t = &u.today.total;
        let text = format!("{} · ${:.2}", short_tokens(t.total_tokens()), t.cost);
        let _ = tray.set_title(Some(text));
        let _ = tray.set_tooltip(Some(format!(
            "AI usage today ({}): {} tokens, ~${:.2}",
            u.selected,
            short_tokens(t.total_tokens()),
            t.cost
        )));
    }
}

fn toggle(app: &AppHandle, rect: Rect) {
    let Some(w) = app.get_webview_window("main") else { return };
    if w.is_visible().unwrap_or(false) {
        let _ = w.hide();
        return;
    }
    let scale = w.scale_factor().unwrap_or(2.0);
    let pos = rect.position.to_physical::<f64>(scale);
    let size = rect.size.to_physical::<f64>(scale);
    let win_w = w.outer_size().map(|s| s.width as f64).unwrap_or(380.0 * scale);
    let x = pos.x + size.width / 2.0 - win_w / 2.0;
    let y = pos.y + size.height + 4.0;
    let _ = w.set_position(tauri::PhysicalPosition::new(x.max(0.0) as i32, y as i32));
    let _ = w.show();
    let _ = w.set_focus();
    let _ = app.emit("refresh", ());
}

fn main() {
    tauri::Builder::default()
        .manage(AppState { selected: Mutex::new("All".into()) })
        .invoke_handler(tauri::generate_handler![get_usage, set_profile])
        .on_window_event(|window, event| {
            // Behave like a popover: hide when it loses focus.
            if let WindowEvent::Focused(false) = event {
                let _ = window.hide();
            }
        })
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            TrayIconBuilder::with_id("main")
                // Text only, no icon: just "tokens · $cost".
                .title("…")
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        rect,
                        ..
                    } = event
                    {
                        toggle(tray.app_handle(), rect);
                    }
                })
                .build(app)?;

            // Background refresh: keeps the menu bar title current and nudges the UI.
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                let sel = handle.state::<AppState>().selected.lock().unwrap().clone();
                let u = compute(&sel);
                update_title(&handle, &u);
                let _ = handle.emit("refresh", ());
                std::thread::sleep(Duration::from_secs(60));
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
