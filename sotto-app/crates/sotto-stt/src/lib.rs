//! Speech-to-text behind an engine trait so the core never depends on a
//! specific model runtime (and tests can use a deterministic fake).

use std::time::Duration;

use serde::Serialize;

#[cfg(feature = "whisper")]
pub mod whisper;

#[derive(Debug, thiserror::Error)]
pub enum SttError {
    #[error("could not load speech model: {0}")]
    Load(String),
    #[error("transcription failed: {0}")]
    Transcribe(String),
}

/// 16 kHz mono f32 samples plus recognition hints.
pub struct SttRequest<'a> {
    pub samples: &'a [f32],
    /// ISO code, or `None` for auto-detect.
    pub language: Option<&'a str>,
    /// Vocabulary hint (names, jargon).
    pub initial_prompt: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Segment {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
    pub no_speech_prob: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub segments: Vec<Segment>,
}

pub trait SttEngine: Send + Sync {
    fn engine_id(&self) -> &str;
    fn model_id(&self) -> &str;
    fn transcribe(&self, req: &SttRequest<'_>) -> Result<Transcript, SttError>;
}

/// Phrases Whisper is known to emit for silence/noise. Dropped only when the
/// segment itself is likely non-speech, never from real speech.
const HALLUCINATIONS: &[&str] = &[
    "thank you.",
    "thanks for watching!",
    "thank you for watching.",
    "you",
    "bye.",
    "[blank_audio]",
    "(silence)",
    "[music]",
    "[ silence ]",
];

/// Join segments into a transcript, dropping likely hallucinations and
/// non-speech annotations.
pub fn assemble(segments: Vec<Segment>) -> (String, Vec<Segment>) {
    let kept: Vec<Segment> = segments
        .into_iter()
        .map(|mut s| {
            s.text = s.text.replace("[BLANK_AUDIO]", "").trim().to_string();
            s
        })
        .filter(|s| {
            if s.text.is_empty() {
                return false;
            }
            let lower = s.text.to_lowercase();
            !(s.no_speech_prob > 0.5 && HALLUCINATIONS.contains(&lower.as_str()))
        })
        .collect();
    let text = kept.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    (text, kept)
}

/// Deterministic engine for tests and demos.
pub struct FixedEngine {
    pub text: String,
    pub delay: Duration,
    pub fail_times: std::sync::atomic::AtomicU32,
    pub on_start: Option<Box<dyn Fn() + Send + Sync>>,
}

impl FixedEngine {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into(), delay: Duration::ZERO, fail_times: 0.into(), on_start: None }
    }
    pub fn with_delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
    /// Fail the first `n` calls (exercises retries).
    pub fn failing(self, n: u32) -> Self {
        self.fail_times.store(n, std::sync::atomic::Ordering::SeqCst);
        self
    }
    pub fn on_start(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_start = Some(Box::new(f));
        self
    }
}

impl SttEngine for FixedEngine {
    fn engine_id(&self) -> &str {
        "fixed"
    }
    fn model_id(&self) -> &str {
        "fixed-test-model"
    }
    fn transcribe(&self, req: &SttRequest<'_>) -> Result<Transcript, SttError> {
        if let Some(f) = &self.on_start {
            f();
        }
        std::thread::sleep(self.delay);
        let remaining = self.fail_times.load(std::sync::atomic::Ordering::SeqCst);
        if remaining > 0 {
            self.fail_times.store(remaining - 1, std::sync::atomic::Ordering::SeqCst);
            return Err(SttError::Transcribe("simulated failure".into()));
        }
        let end_ms = (req.samples.len() as i64 * 1000) / 16_000;
        Ok(Transcript {
            text: self.text.clone(),
            language: Some("en".into()),
            segments: vec![Segment { start_ms: 0, end_ms, text: self.text.clone(), no_speech_prob: 0.0 }],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(text: &str, p: f32) -> Segment {
        Segment { start_ms: 0, end_ms: 1, text: text.into(), no_speech_prob: p }
    }

    #[test]
    fn assemble_drops_hallucinations_only_when_likely_silence() {
        let (text, kept) = assemble(vec![seg(" Hello there.", 0.1), seg(" Thank you.", 0.9), seg("[BLANK_AUDIO]", 0.0)]);
        assert_eq!(text, "Hello there.");
        assert_eq!(kept.len(), 1);
        let (text, _) = assemble(vec![seg(" Thank you.", 0.1)]);
        assert_eq!(text, "Thank you.", "real speech is never dropped");
    }
}
