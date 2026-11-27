//! The dictation engine, independent of any UI or OS integration.
//!
//! [`Core`] owns the lifecycle in master prompt §2.7:
//!
//! ```text
//! start ─▶ recording ─stop─▶ queued ─▶ transcribing ─▶ transcribed ─▶ polishing ─▶ ready ─▶ delivered
//! ```
//!
//! Durability rules it enforces:
//! 1. The history row exists before the microphone opens.
//! 2. Audio goes to the crash-safe journal while recording.
//! 3. Each stage commits before the next starts; work resumes after a crash.
//! 4. Side effects (clipboard) only happen after the text is committed.
//! 5. Recovered dictations are never copied to the clipboard automatically.

pub mod paths;
mod service;

pub use paths::{default_data_dir, find_model, Paths, APP_IDENTIFIER};
pub use service::{Core, CoreError, CoreOptions, Host, NullHost, RecoveryReport, Result, NO_MODEL_MESSAGE};
pub use sotto_api as api;
pub use sotto_audio as audio;
pub use sotto_stt as stt;
