//! Audio for Sotto.
//!
//! * [`journal`]: append-only, checksummed recording journal. Every frame is
//!   written with a single `write()` as soon as it is complete, so a process
//!   crash loses nothing that was acknowledged, and `fdatasync` runs every
//!   second to bound power-loss exposure.
//! * [`recorder`]: drives an [`AudioSource`] into the journal on a dedicated thread.
//! * [`wav`]: atomic WAV finalization and WAV reading.
//! * [`resample`], [`vad`]: 16 kHz mono conversion and energy-based speech detection.

pub mod journal;
pub mod recorder;
pub mod resample;
pub mod sources;
pub mod vad;
pub mod wav;

#[cfg(feature = "capture")]
pub mod capture;

pub use recorder::{
    AudioChunk, AudioSource, ChunkSink, Recorder, RecorderConfig, RecorderEvent, RecordingStats,
    RunningSource,
};

/// Sample rate used for journals, archived audio and speech recognition.
pub const TARGET_SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("journal is corrupt: {0}")]
    BadJournal(String),
    #[error("WAV error: {0}")]
    Wav(#[from] hound::Error),
    #[error("audio device error: {0}")]
    Device(String),
    #[error("recorder thread panicked")]
    ThreadPanicked,
}

/// fsync a directory so that file creations/renames inside it are durable.
/// No-op on platforms where directories cannot be opened as files.
pub fn sync_dir(dir: &std::path::Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        std::fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        let _ = dir;
        Ok(())
    }
}

pub(crate) fn f32_to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16
}

pub fn i16_to_f32(s: i16) -> f32 {
    s as f32 / i16::MAX as f32
}

pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}
