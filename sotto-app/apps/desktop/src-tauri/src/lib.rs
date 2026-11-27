//! Sotto desktop shell.
//!
//! The web UI (apps/web) renders in Tauri webviews and talks to this process
//! only through the typed commands in [`commands`] and the `sotto://event`
//! stream. Everything privileged - microphone, global shortcut, clipboard,
//! files, speech model - lives here in Rust.

mod commands;
mod controller;
mod host;
mod hotkey;
mod hud;
mod model;
mod tray;

use std::path::PathBuf;
use std::sync::Arc;

use parking_lot::Mutex;
use sotto_api::NoticeLevel;
use sotto_core::{Core, Paths};
use tauri::{Manager, RunEvent, WindowEvent};

pub use controller::{Control, Controller};

pub struct AppState {
    pub core: Core,
    pub controller: Controller,
    pub hotkey: Mutex<hotkey::HotkeyStatus>,
    /// `SOTTO_FAKE_MIC=/path/to/file.wav` replays a file instead of the microphone
    /// (demos, automated end-to-end tests, machines without a mic).
    pub fake_mic: Option<PathBuf>,
}

pub fn run() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("SOTTO_LOG")
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,sotto=info")),
        )
        .init();

    let app = tauri::Builder::default()
        // Must be registered first. A second launch (`sotto toggle`, a desktop
        // shortcut binding) forwards its arguments here instead of starting a new instance.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if !handle_cli_args(app, &argv) {
                show_main_window(app);
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            setup(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the main window keeps Sotto running in the tray so the
            // shortcut keeps working.
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_status,
            commands::start_dictation,
            commands::stop_dictation,
            commands::toggle_dictation,
            commands::cancel_dictation,
            commands::list_dictations,
            commands::get_dictation,
            commands::copy_dictation,
            commands::copy_last,
            commands::save_edit,
            commands::restore_revision,
            commands::retry_dictation,
            commands::set_starred,
            commands::trash_dictation,
            commands::restore_dictation,
            commands::read_audio,
            commands::get_settings,
            commands::update_settings,
            commands::list_input_devices,
            commands::reload_model,
        ])
        .build(tauri::generate_context!())
        .expect("failed to build the Sotto app");

    app.run(|app, event| match event {
        RunEvent::ExitRequested { api, code, .. } => {
            // Keep running in the tray when windows close; only an explicit
            // Quit (which passes an exit code) ends the process.
            if code.is_none() {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            if let Some(state) = app.try_state::<AppState>() {
                // Saves an in-progress recording; pending processing resumes next launch.
                state.core.shutdown();
            }
        }
        _ => {}
    });
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data_dir = match std::env::var_os("SOTTO_DATA_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => app.path().app_data_dir()?,
    };
    let paths = Paths::new(&data_dir);
    tracing::info!(data_dir = %data_dir.display(), "starting Sotto");

    let host = Arc::new(host::TauriHost::new(app.handle().clone()));
    let core = Core::open(paths, host)?;
    let fake_mic = std::env::var_os("SOTTO_FAKE_MIC").map(PathBuf::from).filter(|p| p.is_file());
    if let Some(p) = &fake_mic {
        tracing::warn!(file = %p.display(), "SOTTO_FAKE_MIC set: replaying a file instead of the microphone");
    }
    let controller = Controller::spawn(app.handle().clone());
    app.manage(AppState {
        core: core.clone(),
        controller,
        hotkey: Mutex::new(hotkey::HotkeyStatus::default()),
        fake_mic,
    });

    hud::create(app.handle())?;
    if let Err(e) = tray::create(app.handle()) {
        // Some Linux desktops have no tray host; the app still works without it.
        tracing::warn!("system tray unavailable: {e}");
    }
    hotkey::apply(app.handle(), &core.settings());

    // Crash recovery and model loading run in the background so the window
    // appears immediately.
    let handle = app.handle().clone();
    std::thread::Builder::new().name("sotto-startup".into()).spawn(move || {
        match core.recover() {
            Ok(report) if !report.recovered.is_empty() || !report.failed.is_empty() => {
                tracing::info!(?report, "crash recovery finished");
            }
            Ok(_) => {}
            Err(e) => host::notice(&handle, NoticeLevel::Error, format!("Crash recovery failed: {e}")),
        }
        model::load(&handle);
    })?;

    let args: Vec<String> = std::env::args().collect();
    handle_cli_args(app.handle(), &args);
    Ok(())
}

/// `sotto toggle|start|stop|cancel|copy-last` - for binding a key in the
/// desktop environment when global shortcuts are unavailable (e.g. Wayland).
fn handle_cli_args(app: &tauri::AppHandle, argv: &[String]) -> bool {
    let Some(state) = app.try_state::<AppState>() else { return false };
    let control = match argv.get(1).map(String::as_str) {
        Some("toggle") => Control::Toggle,
        Some("start") => Control::Start,
        Some("stop") => Control::Stop,
        Some("cancel") => Control::Cancel,
        Some("copy-last") => Control::CopyLast,
        _ => return false,
    };
    state.controller.send(control);
    true
}

pub fn show_main_window(app: &tauri::AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}
