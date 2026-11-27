//! Bridges core events to the webviews, tray and HUD, and owns clipboard writes.

use sotto_api::{CoreEvent, NoticeLevel};
use sotto_core::Host;
use tauri::{AppHandle, Emitter};
use tauri_plugin_clipboard_manager::ClipboardExt;

pub const EVENT: &str = "sotto://event";

pub struct TauriHost {
    app: AppHandle,
}

impl TauriHost {
    pub fn new(app: AppHandle) -> Self {
        Self { app }
    }
}

impl Host for TauriHost {
    fn emit(&self, event: CoreEvent) {
        if let Err(e) = self.app.emit(EVENT, &event) {
            tracing::warn!("could not emit event: {e}");
        }
        match &event {
            CoreEvent::Recorder(state) => {
                crate::tray::on_recorder(&self.app, state);
                crate::hud::on_recorder(&self.app, state);
            }
            CoreEvent::DictationUpdated { id, status } => crate::hud::on_status(&self.app, id, *status),
            _ => {}
        }
    }

    fn write_clipboard(&self, text: &str) -> Result<(), String> {
        self.app.clipboard().write_text(text.to_string()).map_err(|e| e.to_string())
    }
}

/// Send a user-facing notice to every window.
pub fn notice(app: &AppHandle, level: NoticeLevel, message: impl Into<String>) {
    let message = message.into();
    match level {
        NoticeLevel::Error => tracing::error!("{message}"),
        NoticeLevel::Warning => tracing::warn!("{message}"),
        _ => tracing::info!("{message}"),
    }
    let _ = app.emit(EVENT, &CoreEvent::Notice { level, message });
}
