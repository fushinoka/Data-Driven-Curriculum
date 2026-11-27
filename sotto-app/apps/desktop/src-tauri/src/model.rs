//! Finds and loads the whisper.cpp model in the background.

use std::sync::Arc;

use sotto_api::{ModelState, ModelStatus, NoticeLevel};
use sotto_core::find_model;
use sotto_stt::whisper::WhisperEngine;
use sotto_stt::SttEngine;
use tauri::{AppHandle, Manager};

use crate::{host, AppState};

pub fn load(app: &AppHandle) {
    let state = app.state::<AppState>();
    let core = &state.core;
    let models_dir = core.paths().models.clone();
    let models_dir_str = models_dir.display().to_string();
    let settings = core.settings();

    let Some(path) = find_model(&models_dir, settings.model_path.as_deref()) else {
        core.set_engine(
            None,
            ModelStatus { state: ModelState::Missing, path: None, name: None, error: None, models_dir: models_dir_str },
        );
        return;
    };

    let name = path.file_name().map(|n| n.to_string_lossy().to_string());
    core.set_model_status(ModelStatus {
        state: ModelState::Loading,
        path: Some(path.display().to_string()),
        name: name.clone(),
        error: None,
        models_dir: models_dir_str.clone(),
    });
    let started = std::time::Instant::now();
    match WhisperEngine::load(&path) {
        Ok(engine) => {
            tracing::info!(model = engine.model_id(), secs = started.elapsed().as_secs_f32(), "speech model loaded");
            core.set_engine(
                Some(Arc::new(engine)),
                ModelStatus {
                    state: ModelState::Ready,
                    path: Some(path.display().to_string()),
                    name,
                    error: None,
                    models_dir: models_dir_str,
                },
            );
        }
        Err(e) => {
            host::notice(app, NoticeLevel::Error, format!("Couldn't load the speech model: {e}"));
            core.set_engine(
                None,
                ModelStatus {
                    state: ModelState::Error,
                    path: Some(path.display().to_string()),
                    name,
                    error: Some(e.to_string()),
                    models_dir: models_dir_str,
                },
            );
        }
    }
}

/// Reload on a background thread (e.g. after the model setting changed).
pub fn reload(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || load(&app));
}
