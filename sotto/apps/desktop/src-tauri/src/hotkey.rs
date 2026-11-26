//! Global shortcut registration (master prompt §2.2).

use sotto_api::Settings;
use tauri::AppHandle;
use tauri::Manager;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::{AppState, Control};

const CANCEL_KEY: &str = "Escape";

#[derive(Debug, Clone, Default)]
pub struct HotkeyStatus {
    pub accelerator: String,
    pub error: Option<String>,
}

/// (Re-)register the dictation shortcut from settings. Errors are stored in
/// `AppState::hotkey` and shown in the UI rather than failing startup.
pub fn apply(app: &AppHandle, settings: &Settings) {
    let accelerator = settings.hotkey.trim().to_string();
    let error = register(app, &accelerator).err();
    if let Some(e) = &error {
        tracing::warn!("global shortcut: {e}");
    }
    *app.state::<AppState>().hotkey.lock() = HotkeyStatus { accelerator, error };
}

fn register(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    let shortcut: Shortcut = accelerator
        .parse()
        .map_err(|e| format!("“{accelerator}” is not a valid shortcut ({e})."))?;
    gs.on_shortcut(shortcut, |app, _shortcut, event| {
        let control = match event.state() {
            ShortcutState::Pressed => Control::HotkeyPressed,
            ShortcutState::Released => Control::HotkeyReleased,
        };
        app.state::<AppState>().controller.send(control);
    })
    .map_err(|e| {
        let hint = if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
            " On Wayland, bind a desktop keyboard shortcut to the command `sotto toggle` instead."
        } else {
            " Another app may already use it - choose a different shortcut in Settings."
        };
        format!("Couldn't register {accelerator}: {e}.{hint}")
    })
}

/// `Esc` cancels a dictation, but is only captured globally while recording.
pub fn set_cancel_enabled(app: &AppHandle, enabled: bool) {
    let gs = app.global_shortcut();
    let registered = gs.is_registered(CANCEL_KEY);
    if enabled && !registered {
        let result = gs.on_shortcut(CANCEL_KEY, |app, _s, event| {
            if event.state() == ShortcutState::Pressed {
                app.state::<AppState>().controller.send(Control::Cancel);
            }
        });
        if let Err(e) = result {
            tracing::debug!("cancel key unavailable: {e}");
        }
    } else if !enabled && registered {
        let _ = gs.unregister(CANCEL_KEY);
    }
}
