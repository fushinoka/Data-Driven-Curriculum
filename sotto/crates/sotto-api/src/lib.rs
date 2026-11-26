//! Shared types exchanged between the Rust core and the web UI.
//!
//! Every exported type generates a TypeScript binding in
//! `packages/client/src/generated/` when you run `cargo test -p sotto-api`.
//! CI fails if the checked-in bindings are stale (see `scripts/check-bindings.mjs`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Lifecycle of a single dictation (master prompt §2.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DictationStatus {
    Recording,
    Queued,
    Transcribing,
    Transcribed,
    Polishing,
    Ready,
    Delivered,
    Cancelled,
    Failed,
}

impl DictationStatus {
    pub const ALL: [DictationStatus; 9] = [
        Self::Recording,
        Self::Queued,
        Self::Transcribing,
        Self::Transcribed,
        Self::Polishing,
        Self::Ready,
        Self::Delivered,
        Self::Cancelled,
        Self::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Queued => "queued",
            Self::Transcribing => "transcribing",
            Self::Transcribed => "transcribed",
            Self::Polishing => "polishing",
            Self::Ready => "ready",
            Self::Delivered => "delivered",
            Self::Cancelled => "cancelled",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }

    /// Statuses that still need background processing.
    pub fn needs_processing(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Transcribing | Self::Transcribed | Self::Polishing
        )
    }
}

/// How aggressively cleanup may edit the raw transcript (master prompt §2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CleanupMode {
    /// Punctuation, capitalization and spacing only.
    Verbatim,
    /// Verbatim + removal of unambiguous fillers and stutters.
    #[default]
    Clean,
    /// Clean + grammar fixes. Grammar fixes need the local LLM (next milestone);
    /// until then Polished behaves like Clean.
    Polished,
}

impl CleanupMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Verbatim => "verbatim",
            Self::Clean => "clean",
            Self::Polished => "polished",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Verbatim, Self::Clean, Self::Polished]
            .into_iter()
            .find(|v| v.as_str() == s)
    }
}

/// Flags attached to a dictation. Stored as a bitmask, exposed as a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DictationFlag {
    /// Rebuilt from the crash-safe journal after the app stopped unexpectedly.
    Recovered,
    /// The microphone disconnected or errored mid-recording.
    Interrupted,
    /// No speech was detected; the audio is still kept.
    NoSpeech,
    /// Cleanup output failed validation; a lighter/no cleanup was used instead.
    PolishFallback,
    /// The user edited the text.
    Edited,
    /// No audio frames were captured.
    NoAudio,
}

impl DictationFlag {
    pub const ALL: [DictationFlag; 6] = [
        Self::Recovered,
        Self::Interrupted,
        Self::NoSpeech,
        Self::PolishFallback,
        Self::Edited,
        Self::NoAudio,
    ];

    pub fn bit(self) -> i64 {
        match self {
            Self::Recovered => 1,
            Self::Interrupted => 1 << 1,
            Self::NoSpeech => 1 << 2,
            Self::PolishFallback => 1 << 3,
            Self::Edited => 1 << 4,
            Self::NoAudio => 1 << 5,
        }
    }

    pub fn from_bits(bits: i64) -> Vec<DictationFlag> {
        Self::ALL.into_iter().filter(|f| bits & f.bit() != 0).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RevisionKind {
    /// Immutable speech-to-text output. Never modified.
    Raw,
    /// Output of the meaning-preserving cleanup pipeline.
    Polished,
    /// Text edited by the user.
    UserEdit,
    /// A copy of an earlier revision made current again.
    Restore,
}

impl RevisionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Polished => "polished",
            Self::UserEdit => "user_edit",
            Self::Restore => "restore",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        [Self::Raw, Self::Polished, Self::UserEdit, Self::Restore]
            .into_iter()
            .find(|v| v.as_str() == s)
    }
}

/// Result of the deterministic meaning-preservation validator (master prompt §2.5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ValidationReport {
    pub passed: bool,
    pub mode: CleanupMode,
    pub raw_words: u32,
    pub cleaned_words: u32,
    pub removed_fillers: u32,
    pub disallowed_ops: u32,
    pub disallowed_ratio: f64,
    pub inserted_content_words: Vec<String>,
    pub missing_protected: Vec<String>,
    pub length_ratio: f64,
    pub decision: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DictationSummary {
    pub id: String,
    pub status: DictationStatus,
    pub mode: CleanupMode,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub duration_ms: Option<i64>,
    pub language: Option<String>,
    /// First characters of the current text (polished, edited or raw).
    pub preview: String,
    pub flags: Vec<DictationFlag>,
    pub starred: bool,
    pub copied_at: Option<i64>,
    pub last_error: Option<String>,
    pub deleted_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Revision {
    pub id: String,
    pub kind: RevisionKind,
    pub parent_id: Option<String>,
    pub text: String,
    pub engine: Option<String>,
    pub model_id: Option<String>,
    pub prompt_version: Option<String>,
    pub validator: Option<ValidationReport>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AudioInfo {
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    pub duration_ms: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DictationEvent {
    pub at: i64,
    pub kind: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DictationDetail {
    pub dictation: DictationSummary,
    /// The immutable original transcription.
    pub raw_text: Option<String>,
    /// The text that "Copy" uses (polished, edited or restored).
    pub current_text: Option<String>,
    pub current_revision_id: Option<String>,
    /// Oldest first.
    pub revisions: Vec<Revision>,
    pub audio: Option<AudioInfo>,
    /// Oldest first.
    pub events: Vec<DictationEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ListView {
    #[default]
    All,
    Starred,
    NeedsAttention,
    Trash,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct ListQuery {
    pub search: Option<String>,
    pub view: ListView,
    pub limit: Option<u32>,
    /// Opaque cursor from the last item of the previous page (`startedAt:id`).
    pub before: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CopyVariant {
    /// The current (polished or edited) text.
    Current,
    /// The immutable raw transcription.
    Original,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS, Default)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ActivationMode {
    /// Tap (<400 ms) toggles; hold (>=400 ms) is push-to-talk.
    #[default]
    Smart,
    Toggle,
    PushToTalk,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Settings {
    /// Global shortcut accelerator, e.g. `Control+Shift+Space`.
    pub hotkey: String,
    pub activation_mode: ActivationMode,
    pub cleanup_mode: CleanupMode,
    /// Copy the polished text to the clipboard as soon as it is ready.
    pub auto_copy: bool,
    /// Show the floating recording indicator.
    pub show_hud: bool,
    /// Absolute path to a whisper.cpp GGML model. `null` = auto-detect in the models folder.
    pub model_path: Option<String>,
    /// ISO language code (`en`, `de`, ...). `null` = auto-detect.
    pub language: Option<String>,
    /// Input device name. `null` = system default.
    pub input_device: Option<String>,
    pub max_duration_secs: u32,
    /// Names and jargon: biases recognition and is protected from cleanup edits.
    pub vocabulary: Vec<String>,
}

impl Settings {
    pub fn default_hotkey() -> &'static str {
        if cfg!(target_os = "macos") {
            "Control+Alt+Space"
        } else {
            "Control+Shift+Space"
        }
    }

    /// Clamp values into supported ranges.
    pub fn normalized(mut self) -> Self {
        self.max_duration_secs = self.max_duration_secs.clamp(10, 7200);
        if self.hotkey.trim().is_empty() {
            self.hotkey = Self::default_hotkey().to_string();
        }
        self.model_path = self.model_path.filter(|p| !p.trim().is_empty());
        self.language = self
            .language
            .map(|l| l.trim().to_lowercase())
            .filter(|l| !l.is_empty() && l != "auto");
        self.input_device = self.input_device.filter(|d| !d.trim().is_empty());
        self.vocabulary = self
            .vocabulary
            .into_iter()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect();
        self
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: Self::default_hotkey().to_string(),
            activation_mode: ActivationMode::Smart,
            cleanup_mode: CleanupMode::Clean,
            auto_copy: true,
            show_hud: true,
            model_path: None,
            language: None,
            input_device: None,
            max_duration_secs: 15 * 60,
            vocabulary: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct InputDevice {
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum RecorderPhase {
    Idle,
    Recording,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RecorderState {
    pub phase: RecorderPhase,
    pub dictation_id: Option<String>,
    pub started_at: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ModelState {
    Missing,
    Loading,
    Ready,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ModelStatus {
    pub state: ModelState,
    pub path: Option<String>,
    pub name: Option<String>,
    pub error: Option<String>,
    pub models_dir: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct AppStatus {
    pub version: String,
    pub platform: String,
    pub data_dir: String,
    pub recorder: RecorderState,
    pub model: ModelStatus,
    pub hotkey: String,
    /// Set when the global shortcut could not be registered.
    pub hotkey_error: Option<String>,
    /// Dictations still waiting to be transcribed/cleaned.
    pub pending: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum NoticeLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// Events pushed from the core to every window on `sotto://event`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
#[ts(export)]
pub enum CoreEvent {
    Recorder(RecorderState),
    /// Emitted after each journal frame is durably written (~4×/s).
    Level { rms: f32, captured_ms: i64 },
    DictationUpdated { id: String, status: DictationStatus },
    /// Text was placed on the clipboard automatically.
    Delivered { id: String, preview: String },
    Model(ModelStatus),
    Notice { level: NoticeLevel, message: String },
}

/// Truncate to at most `max_chars` characters on a char boundary.
pub fn preview_of(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips() {
        for s in DictationStatus::ALL {
            assert_eq!(DictationStatus::parse(s.as_str()), Some(s));
        }
    }

    #[test]
    fn flags_round_trip() {
        let bits = DictationFlag::Recovered.bit() | DictationFlag::NoSpeech.bit();
        assert_eq!(
            DictationFlag::from_bits(bits),
            vec![DictationFlag::Recovered, DictationFlag::NoSpeech]
        );
    }

    #[test]
    fn settings_tolerate_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"autoCopy": false}"#).unwrap();
        assert!(!s.auto_copy);
        assert_eq!(s.cleanup_mode, CleanupMode::Clean);
    }

    #[test]
    fn settings_normalize() {
        let s = Settings {
            max_duration_secs: 1,
            language: Some(" AUTO ".into()),
            hotkey: " ".into(),
            ..Settings::default()
        }
        .normalized();
        assert_eq!(s.max_duration_secs, 10);
        assert_eq!(s.language, None);
        assert_eq!(s.hotkey, Settings::default_hotkey());
    }

    #[test]
    fn event_json_shape() {
        let e = CoreEvent::Level { rms: 0.5, captured_ms: 250 };
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["type"], "level");
        assert_eq!(v["capturedMs"], 250);
    }

    #[test]
    fn preview_truncates_on_char_boundary() {
        assert_eq!(preview_of("héllo wörld", 5), "héllo…");
        assert_eq!(preview_of("  short  ", 50), "short");
    }
}
