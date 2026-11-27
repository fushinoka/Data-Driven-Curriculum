//! The floating recording indicator ("HUD pill").
//!
//! It is created non-focusable so showing it never steals keyboard focus
//! from the app the user is dictating into.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use sotto_api::{DictationStatus, RecorderPhase, RecorderState};
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::AppState;

const LABEL: &str = "hud";
const WIDTH: f64 = 320.0;
const HEIGHT: f64 = 64.0;

#[derive(Default)]
pub struct HudState {
    live_id: Mutex<Option<String>>,
    hide_token: AtomicU64,
    click_through: std::sync::atomic::AtomicBool,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    app.manage(HudState::default());
    // Linux/Windows: a transparent, click-through window. WebKitGTK may enforce
    // a minimum height larger than the pill; the extra area stays invisible
    // and never intercepts clicks. macOS honours the exact size.
    let transparent = cfg!(not(target_os = "macos"));
    let url = if transparent { "index.html#/hud?transparent=1" } else { "index.html#/hud" };
    let builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App(url.into()))
        .title("Sotto")
        .inner_size(WIDTH, HEIGHT)
        .min_inner_size(WIDTH, HEIGHT)
        .max_inner_size(WIDTH, HEIGHT)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .skip_taskbar(true)
        .focused(false)
        .focusable(false)
        .visible(false)
        .shadow(false);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.transparent(true);
    builder.build()?;
    Ok(())
}

fn window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window(LABEL)
}

fn position(app: &AppHandle, w: &tauri::WebviewWindow) {
    let Ok(Some(monitor)) = app.primary_monitor() else { return };
    let size = monitor.size();
    let origin = monitor.position();
    let scale = monitor.scale_factor();
    let (pw, ph) = ((WIDTH * scale) as i32, (HEIGHT * scale) as i32);
    let x = origin.x + (size.width as i32 - pw) / 2;
    let y = origin.y + size.height as i32 - ph - (96.0 * scale) as i32;
    let _ = w.set_position(PhysicalPosition::new(x, y));
}

pub fn on_recorder(app: &AppHandle, state: &RecorderState) {
    let Some(hud) = app.try_state::<HudState>() else { return };
    if state.phase == RecorderPhase::Recording {
        *hud.live_id.lock() = state.dictation_id.clone();
        hud.hide_token.fetch_add(1, Ordering::SeqCst);
        let enabled = app.try_state::<AppState>().is_some_and(|s| s.core.settings().show_hud);
        if let (true, Some(w)) = (enabled, window(app)) {
            let _ = w.show();
            // Click-through needs a realized native window (tao panics on Linux
            // if it is set before the first show).
            if !hud.click_through.swap(true, Ordering::SeqCst) {
                let _ = w.set_ignore_cursor_events(true);
            }
            let _ = w.set_size(LogicalSize::new(WIDTH, HEIGHT));
            position(app, &w);
        }
    } else if app.try_state::<AppState>().is_some_and(|s| s.core.engine().is_none()) {
        // No model yet: the dictation waits in History; don't linger.
        hide_after(app, Duration::from_millis(3_000));
    }
}

pub fn on_status(app: &AppHandle, id: &str, status: DictationStatus) {
    let Some(hud) = app.try_state::<HudState>() else { return };
    if hud.live_id.lock().as_deref() != Some(id) {
        return;
    }
    let delay = match status {
        DictationStatus::Cancelled => Duration::from_millis(500),
        DictationStatus::Ready | DictationStatus::Delivered => Duration::from_millis(1_600),
        DictationStatus::Failed => Duration::from_millis(3_500),
        _ => return,
    };
    hide_after(app, delay);
}

fn hide_after(app: &AppHandle, delay: Duration) {
    let Some(hud) = app.try_state::<HudState>() else { return };
    let token = hud.hide_token.fetch_add(1, Ordering::SeqCst) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let Some(hud) = app.try_state::<HudState>() else { return };
        // A newer show/hide superseded this one.
        if hud.hide_token.load(Ordering::SeqCst) != token {
            return;
        }
        if app.try_state::<AppState>().is_some_and(|s| s.core.is_recording()) {
            return;
        }
        if let Some(w) = window(&app) {
            let _ = w.hide();
        }
    });
}
