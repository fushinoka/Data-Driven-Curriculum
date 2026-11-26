//! On-disk layout of the data directory.
//!
//! ```text
//! <data dir>/
//!   sotto.db (+ -wal, -shm)   history (SQLite)
//!   journals/<id>.sjr         in-progress recordings (crash-safe journal)
//!   audio/<id>.wav            finalized recordings
//!   models/                   whisper.cpp GGML models
//!   logs/                     logs (never contain transcript text)
//! ```

use std::io;
use std::path::{Path, PathBuf};

/// Must match `identifier` in `apps/desktop/src-tauri/tauri.conf.json`, so
/// the CLI and the desktop app share one data directory.
pub const APP_IDENTIFIER: &str = "dev.sotto.desktop";

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub db: PathBuf,
    pub journals: PathBuf,
    pub audio: PathBuf,
    pub models: PathBuf,
    pub logs: PathBuf,
}

impl Paths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            db: root.join("sotto.db"),
            journals: root.join("journals"),
            audio: root.join("audio"),
            models: root.join("models"),
            logs: root.join("logs"),
            root,
        }
    }

    pub fn ensure(&self) -> io::Result<()> {
        for dir in [&self.root, &self.journals, &self.audio, &self.models, &self.logs] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    pub fn journal_for(&self, id: &str) -> PathBuf {
        self.journals.join(format!("{id}.sjr"))
    }

    /// Audio paths are stored relative to the data directory (portable backups).
    pub fn audio_rel(id: &str) -> String {
        format!("audio/{id}.wav")
    }

    pub fn resolve(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }
}

/// `$SOTTO_DATA_DIR`, else the platform data dir + [`APP_IDENTIFIER`]
/// (same location Tauri's `app_data_dir()` uses):
/// * Linux: `~/.local/share/dev.sotto.desktop`
/// * macOS: `~/Library/Application Support/dev.sotto.desktop`
/// * Windows: `%APPDATA%\dev.sotto.desktop`
pub fn default_data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("SOTTO_DATA_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_IDENTIFIER)
}

/// Preferred models, best first (accuracy vs. speed on typical laptops).
const PREFERENCE: &[&str] = &[
    "ggml-large-v3-turbo-q5_0.bin",
    "ggml-large-v3-turbo.bin",
    "ggml-small.en.bin",
    "ggml-small.bin",
    "ggml-base.en.bin",
    "ggml-base.bin",
    "ggml-tiny.en.bin",
    "ggml-tiny.bin",
];

/// Resolve the speech model: explicit setting, then `$SOTTO_MODEL`, then the
/// best model found in `models_dir`.
pub fn find_model(models_dir: &Path, explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(p) = explicit.map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    if let Some(p) = std::env::var_os("SOTTO_MODEL").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(p);
    }
    for name in PREFERENCE {
        let p = models_dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    let mut others: Vec<PathBuf> = std::fs::read_dir(models_dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "bin"))
        .collect();
    others.sort();
    others.into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_better_models() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(find_model(dir.path(), None), None);
        std::fs::write(dir.path().join("ggml-tiny.en.bin"), b"x").unwrap();
        std::fs::write(dir.path().join("ggml-base.en.bin"), b"x").unwrap();
        assert_eq!(find_model(dir.path(), None).unwrap().file_name().unwrap(), "ggml-base.en.bin");
        let explicit = dir.path().join("ggml-tiny.en.bin");
        assert_eq!(find_model(dir.path(), explicit.to_str()).unwrap(), explicit);
        assert_eq!(
            find_model(dir.path(), Some("/does/not/exist.bin")).unwrap().file_name().unwrap(),
            "ggml-base.en.bin"
        );
    }
}
