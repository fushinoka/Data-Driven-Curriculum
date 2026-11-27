//! Menu-bar / system-tray icon and menu.

use sotto_api::{RecorderPhase, RecorderState};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

use crate::{AppState, Control};

const TRAY_ID: &str = "sotto-tray";
static ICON_IDLE: &[u8] = include_bytes!("../icons/tray-idle.png");
static ICON_RECORDING: &[u8] = include_bytes!("../icons/tray-recording.png");

pub struct TrayItems {
    status: MenuItem<tauri::Wry>,
    toggle: MenuItem<tauri::Wry>,
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let hotkey = app.state::<AppState>().core.settings().hotkey;
    let status = MenuItem::with_id(app, "status", format!("Ready - {hotkey} to dictate"), false, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Start dictation", true, None::<&str>)?;
    let copy_last = MenuItem::with_id(app, "copy_last", "Copy last dictation", true, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Open Sotto", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Sotto", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[&status, &PredefinedMenuItem::separator(app)?, &toggle, &copy_last, &open, &PredefinedMenuItem::separator(app)?, &quit],
    )?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(ICON_IDLE)?)
        .icon_as_template(true)
        .tooltip("Sotto")
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| {
            let state = app.state::<AppState>();
            match event.id().as_ref() {
                "toggle" => state.controller.send(Control::Toggle),
                "copy_last" => state.controller.send(Control::CopyLast),
                "open" => crate::show_main_window(app),
                "quit" => {
                    // Saves any in-progress recording first (RunEvent::Exit).
                    app.exit(0);
                }
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                if !cfg!(target_os = "macos") {
                    crate::show_main_window(tray.app_handle());
                }
            }
        })
        .build(app)?;
    app.manage(TrayItems { status, toggle });
    Ok(())
}

pub fn on_recorder(app: &AppHandle, state: &RecorderState) {
    let Some(items) = app.try_state::<TrayItems>() else { return };
    let recording = state.phase == RecorderPhase::Recording;
    let hotkey = app.try_state::<AppState>().map(|s| s.core.settings().hotkey).unwrap_or_default();
    let _ = items.toggle.set_text(if recording { "Stop dictation" } else { "Start dictation" });
    let _ = items
        .status
        .set_text(if recording { "Recording… (Esc to cancel)".to_string() } else { format!("Ready - {hotkey} to dictate") });
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let bytes = if recording { ICON_RECORDING } else { ICON_IDLE };
        if let Ok(icon) = Image::from_bytes(bytes) {
            let _ = tray.set_icon(Some(icon));
            // The recording icon is coloured, so it must not be a template image.
            let _ = tray.set_icon_as_template(!recording);
        }
        let _ = tray.set_tooltip(Some(if recording { "Sotto - recording" } else { "Sotto" }));
    }
}
