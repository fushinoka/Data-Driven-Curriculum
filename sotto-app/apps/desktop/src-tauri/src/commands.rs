//! Typed IPC commands for the web UI. Argument and result types come from
//! `sotto-api`, whose TypeScript bindings live in `packages/client`.

use sotto_api::{
    AppStatus, CopyVariant, DictationDetail, DictationSummary, InputDevice, ListQuery, Settings,
};
use tauri::ipc::Response;
use tauri::{AppHandle, State};

use crate::{hotkey, model, AppState, Control};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
pub fn app_status(state: State<'_, AppState>) -> AppStatus {
    let hk = state.hotkey.lock().clone();
    AppStatus {
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS.to_string(),
        data_dir: state.core.paths().root.display().to_string(),
        recorder: state.core.recorder_state(),
        model: state.core.model_status(),
        hotkey: hk.accelerator,
        hotkey_error: hk.error,
        pending: state.core.pending_count(),
    }
}

#[tauri::command]
pub fn start_dictation(state: State<'_, AppState>) {
    state.controller.send(Control::Start);
}

#[tauri::command]
pub fn stop_dictation(state: State<'_, AppState>) {
    state.controller.send(Control::Stop);
}

#[tauri::command]
pub fn toggle_dictation(state: State<'_, AppState>) {
    state.controller.send(Control::Toggle);
}

#[tauri::command]
pub fn cancel_dictation(state: State<'_, AppState>) {
    state.controller.send(Control::Cancel);
}

#[tauri::command]
pub fn list_dictations(state: State<'_, AppState>, query: ListQuery) -> CmdResult<Vec<DictationSummary>> {
    state.core.list(&query).map_err(err)
}

#[tauri::command]
pub fn get_dictation(state: State<'_, AppState>, id: String) -> CmdResult<DictationDetail> {
    state.core.detail(&id).map_err(err)
}

#[tauri::command]
pub fn copy_dictation(state: State<'_, AppState>, id: String, variant: CopyVariant) -> CmdResult<()> {
    state.core.copy(&id, variant).map(|_| ()).map_err(err)
}

#[tauri::command]
pub fn copy_last(state: State<'_, AppState>) {
    state.controller.send(Control::CopyLast);
}

#[tauri::command]
pub fn save_edit(state: State<'_, AppState>, id: String, text: String) -> CmdResult<DictationDetail> {
    state.core.save_edit(&id, &text).map_err(err)
}

#[tauri::command]
pub fn restore_revision(state: State<'_, AppState>, id: String, revision_id: String) -> CmdResult<DictationDetail> {
    state.core.restore_revision(&id, &revision_id).map_err(err)
}

#[tauri::command]
pub fn retry_dictation(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.core.retry(&id).map_err(err)
}

#[tauri::command]
pub fn set_starred(state: State<'_, AppState>, id: String, starred: bool) -> CmdResult<()> {
    state.core.set_starred(&id, starred).map_err(err)
}

#[tauri::command]
pub fn trash_dictation(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.core.trash(&id).map_err(err)
}

#[tauri::command]
pub fn restore_dictation(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.core.untrash(&id).map_err(err)
}

/// WAV bytes for playback (arrives as an `ArrayBuffer` in the webview).
#[tauri::command]
pub fn read_audio(state: State<'_, AppState>, id: String) -> CmdResult<Response> {
    let path = state.core.audio_file(&id).map_err(err)?.ok_or("This dictation has no audio.")?;
    let bytes = std::fs::read(path).map_err(err)?;
    Ok(Response::new(bytes))
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> Settings {
    state.core.settings()
}

#[tauri::command]
pub fn update_settings(app: AppHandle, state: State<'_, AppState>, settings: Settings) -> CmdResult<AppStatus> {
    let before = state.core.settings();
    let after = state.core.update_settings(settings).map_err(err)?;
    if before.hotkey != after.hotkey || before.activation_mode != after.activation_mode {
        hotkey::apply(&app, &after);
    }
    if before.model_path != after.model_path {
        model::reload(&app);
    }
    Ok(app_status(state))
}

#[tauri::command]
pub fn list_input_devices() -> Vec<InputDevice> {
    sotto_audio::capture::list_input_devices()
        .into_iter()
        .map(|d| InputDevice { name: d.name, is_default: d.is_default })
        .collect()
}

#[tauri::command]
pub fn reload_model(app: AppHandle) {
    model::reload(&app);
}
