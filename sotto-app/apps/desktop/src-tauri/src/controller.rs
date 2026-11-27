//! Serializes every start/stop request (shortcut, tray, CLI, UI) on one
//! thread, so a quick push-to-talk tap can never race a start against a stop.

use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Sender};
use sotto_api::{ActivationMode, NoticeLevel};
use sotto_audio::AudioSource;
use tauri::{AppHandle, Manager};

use crate::{host, hotkey, AppState};

/// Hold the shortcut at least this long and Smart mode acts as push-to-talk.
const SMART_HOLD: Duration = Duration::from_millis(400);
/// OS key auto-repeat starts ~500 ms after the press; a second "Pressed"
/// without a "Released" inside this window is treated as a repeat.
const REPEAT_WINDOW: Duration = Duration::from_millis(700);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    HotkeyPressed,
    HotkeyReleased,
    Toggle,
    Start,
    Stop,
    Cancel,
    CopyLast,
}

#[derive(Clone)]
pub struct Controller {
    tx: Sender<Control>,
}

impl Controller {
    pub fn spawn(app: AppHandle) -> Controller {
        let (tx, rx) = unbounded::<Control>();
        std::thread::Builder::new()
            .name("sotto-controller".into())
            .spawn(move || {
                let mut key = KeyState::default();
                while let Ok(msg) = rx.recv() {
                    handle(&app, &mut key, msg);
                }
            })
            .expect("spawn controller thread");
        Controller { tx }
    }

    pub fn send(&self, control: Control) {
        let _ = self.tx.send(control);
    }
}

#[derive(Default)]
struct KeyState {
    down: bool,
    last_press: Option<Instant>,
    /// Set when the current press started a recording (Smart mode).
    started_by_press: Option<Instant>,
}

fn handle(app: &AppHandle, key: &mut KeyState, msg: Control) {
    let state = app.state::<AppState>();
    let core = &state.core;
    let mode = core.settings().activation_mode;
    match msg {
        Control::HotkeyPressed => {
            let now = Instant::now();
            if key.down && key.last_press.is_some_and(|t| now - t < REPEAT_WINDOW) {
                key.last_press = Some(now); // auto-repeat while held
                return;
            }
            key.down = true;
            key.last_press = Some(now);
            match mode {
                ActivationMode::Toggle => toggle(app),
                ActivationMode::PushToTalk => {
                    if !core.is_recording() {
                        start(app);
                    }
                }
                ActivationMode::Smart => {
                    if core.is_recording() {
                        stop(app);
                        key.started_by_press = None;
                    } else if start(app) {
                        key.started_by_press = Some(now);
                    }
                }
            }
        }
        Control::HotkeyReleased => {
            key.down = false;
            match mode {
                ActivationMode::PushToTalk => {
                    if core.is_recording() {
                        stop(app);
                    }
                }
                ActivationMode::Smart => {
                    if let Some(t) = key.started_by_press.take() {
                        if t.elapsed() >= SMART_HOLD && core.is_recording() {
                            stop(app);
                        }
                    }
                }
                ActivationMode::Toggle => {}
            }
        }
        Control::Toggle => toggle(app),
        Control::Start => {
            if !core.is_recording() {
                start(app);
            }
        }
        Control::Stop => {
            if core.is_recording() {
                stop(app);
            }
        }
        Control::Cancel => {
            if core.is_recording() {
                if let Err(e) = core.cancel() {
                    host::notice(app, NoticeLevel::Error, e.to_string());
                }
                hotkey::set_cancel_enabled(app, false);
                host::notice(app, NoticeLevel::Info, "Dictation cancelled. The recording is in Trash.");
            }
        }
        Control::CopyLast => match core.copy_latest() {
            Ok(Some(_)) => host::notice(app, NoticeLevel::Success, "Last dictation copied."),
            Ok(None) => host::notice(app, NoticeLevel::Info, "Nothing to copy yet."),
            Err(e) => host::notice(app, NoticeLevel::Error, e.to_string()),
        },
    }
}

fn toggle(app: &AppHandle) {
    if app.state::<AppState>().core.is_recording() {
        stop(app);
    } else {
        start(app);
    }
}

fn start(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    match state.core.start(audio_source(&state)) {
        Ok(_) => {
            hotkey::set_cancel_enabled(app, true);
            true
        }
        Err(e) => {
            host::notice(app, NoticeLevel::Error, format!("Couldn't start dictation: {e}"));
            false
        }
    }
}

fn stop(app: &AppHandle) {
    hotkey::set_cancel_enabled(app, false);
    if let Err(e) = app.state::<AppState>().core.stop() {
        host::notice(app, NoticeLevel::Error, format!("Couldn't stop dictation: {e}"));
    }
}

fn audio_source(state: &AppState) -> Box<dyn AudioSource> {
    match &state.fake_mic {
        Some(path) => Box::new(sotto_audio::sources::WavFileSource::new(path.clone(), true)),
        None => Box::new(sotto_audio::capture::MicSource::new(state.core.settings().input_device)),
    }
}
