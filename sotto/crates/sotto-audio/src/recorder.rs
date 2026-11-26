//! Moves audio from an [`AudioSource`] into a [`JournalWriter`] on a
//! dedicated thread: resample → 250 ms frames → `write()` → periodic fdatasync.

use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender, TrySendError};

use crate::journal::JournalWriter;
use crate::resample::Resampler;
use crate::{f32_to_i16, AudioError, TARGET_SAMPLE_RATE};

/// Interleaved device audio.
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

enum Msg {
    Chunk(AudioChunk),
    Error(String),
    Stop,
}

/// Handed to an audio source; cheap to clone and safe to call from a
/// real-time audio callback (never blocks).
#[derive(Clone)]
pub struct ChunkSink {
    tx: Sender<Msg>,
    dropped: Arc<std::sync::atomic::AtomicU64>,
}

impl ChunkSink {
    /// Returns false if the chunk had to be dropped (writer far behind).
    pub fn push(&self, chunk: AudioChunk) -> bool {
        match self.tx.try_send(Msg::Chunk(chunk)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                false
            }
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// Report a device error (e.g. microphone unplugged).
    pub fn error(&self, message: impl Into<String>) {
        let _ = self.tx.try_send(Msg::Error(message.into()));
    }
}

/// Something that produces audio: a microphone, a WAV file, a test tone.
pub trait AudioSource: Send {
    fn start(self: Box<Self>, sink: ChunkSink) -> Result<Box<dyn RunningSource>, AudioError>;
}

pub trait RunningSource: Send {
    /// Stop producing audio. After this returns, no more chunks are pushed.
    fn stop(self: Box<Self>);
}

#[derive(Debug, Clone)]
pub struct RecorderConfig {
    /// Journal frame length. Bounds what an app crash can lose.
    pub frame_ms: u32,
    /// fdatasync interval. Bounds what a power loss can lose.
    pub sync_interval: Duration,
    /// Auto-stop limit; `RecorderEvent::LimitReached` is emitted once.
    pub max_duration: Option<Duration>,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            frame_ms: 250,
            sync_interval: Duration::from_secs(1),
            max_duration: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecorderEvent {
    /// A frame was written to the journal (it is now crash-safe).
    Frame { rms: f32, captured_ms: i64 },
    SourceError(String),
    LimitReached,
}

#[derive(Debug, Clone, Default)]
pub struct RecordingStats {
    pub samples_written: u64,
    pub duration_ms: i64,
    pub dropped_chunks: u64,
    pub interrupted: bool,
    pub source_error: Option<String>,
}

pub type EventCallback = Arc<dyn Fn(RecorderEvent) + Send + Sync>;

pub struct Recorder {
    source: Option<Box<dyn RunningSource>>,
    tx: Sender<Msg>,
    writer: Option<JoinHandle<Result<RecordingStats, AudioError>>>,
    dropped: Arc<std::sync::atomic::AtomicU64>,
}

impl Recorder {
    pub fn start(
        journal: JournalWriter,
        source: Box<dyn AudioSource>,
        config: RecorderConfig,
        on_event: EventCallback,
    ) -> Result<Self, AudioError> {
        // ~20 s of 10 ms chunks of headroom before anything is dropped.
        let (tx, rx) = bounded::<Msg>(2048);
        let dropped = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let writer = std::thread::Builder::new()
            .name("sotto-journal".into())
            .spawn(move || writer_loop(journal, rx, config, on_event))?;
        let sink = ChunkSink { tx: tx.clone(), dropped: dropped.clone() };
        match source.start(sink) {
            Ok(running) => Ok(Self { source: Some(running), tx, writer: Some(writer), dropped }),
            Err(e) => {
                let _ = tx.send(Msg::Stop);
                let _ = writer.join();
                Err(e)
            }
        }
    }

    /// Stop the source, flush the final partial frame and fsync.
    pub fn stop(mut self) -> Result<RecordingStats, AudioError> {
        if let Some(src) = self.source.take() {
            src.stop();
        }
        let _ = self.tx.send(Msg::Stop);
        let handle = self.writer.take().expect("writer joined twice");
        let mut stats = handle.join().map_err(|_| AudioError::ThreadPanicked)??;
        stats.dropped_chunks = self.dropped.load(std::sync::atomic::Ordering::Relaxed);
        Ok(stats)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(src) = self.source.take() {
            src.stop();
        }
        let _ = self.tx.send(Msg::Stop);
        if let Some(h) = self.writer.take() {
            let _ = h.join();
        }
    }
}

fn writer_loop(
    mut journal: JournalWriter,
    rx: Receiver<Msg>,
    config: RecorderConfig,
    on_event: EventCallback,
) -> Result<RecordingStats, AudioError> {
    let frame_len = (TARGET_SAMPLE_RATE * config.frame_ms / 1000).max(160) as usize;
    let max_samples = config
        .max_duration
        .map(|d| (d.as_secs_f64() * TARGET_SAMPLE_RATE as f64) as u64);
    let mut resampler: Option<Resampler> = None;
    let mut pending: Vec<f32> = Vec::with_capacity(frame_len * 2);
    let mut stats = RecordingStats::default();
    let mut limit_sent = false;

    let write_frame = |journal: &mut JournalWriter, frame: &[f32]| -> Result<(), AudioError> {
        let pcm: Vec<i16> = frame.iter().copied().map(f32_to_i16).collect();
        journal.append(&pcm)?;
        on_event(RecorderEvent::Frame { rms: crate::rms(frame), captured_ms: journal.duration_ms() });
        Ok(())
    };

    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(Msg::Chunk(chunk)) => {
                if max_samples.is_some_and(|m| journal.samples_written() >= m) {
                    continue; // over the limit: drop until the owner stops us
                }
                let r = match &mut resampler {
                    Some(r) if r.in_rate() == chunk.sample_rate => r,
                    _ => resampler.insert(Resampler::new(chunk.sample_rate, TARGET_SAMPLE_RATE)),
                };
                r.process(&chunk.samples, chunk.channels, &mut pending);
                while pending.len() >= frame_len {
                    let frame: Vec<f32> = pending.drain(..frame_len).collect();
                    write_frame(&mut journal, &frame)?;
                }
                if let Some(m) = max_samples {
                    if !limit_sent && journal.samples_written() >= m {
                        limit_sent = true;
                        on_event(RecorderEvent::LimitReached);
                    }
                }
            }
            Ok(Msg::Error(message)) => {
                tracing::warn!("audio source error: {message}");
                stats.interrupted = true;
                stats.source_error = Some(message.clone());
                on_event(RecorderEvent::SourceError(message));
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        journal.maybe_sync(config.sync_interval)?;
    }
    if !pending.is_empty() {
        write_frame(&mut journal, &pending)?;
    }
    journal.sync()?;
    stats.samples_written = journal.samples_written();
    stats.duration_ms = journal.duration_ms();
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::{read_journal, JournalHeader};
    use crate::sources::ToneSource;
    use std::sync::Mutex;

    fn journal(dir: &std::path::Path) -> JournalWriter {
        JournalWriter::create(
            &dir.join("r.sjr"),
            &JournalHeader {
                dictation_id: "test".into(),
                sample_rate: TARGET_SAMPLE_RATE,
                channels: 1,
                created_at_ms: 0,
            },
        )
        .unwrap()
    }

    #[test]
    fn records_resampled_audio_into_journal() {
        let dir = tempfile::tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev = events.clone();
        let source = ToneSource::new(440.0, 48_000, 2).with_total(Duration::from_millis(1_000));
        let rec = Recorder::start(
            journal(dir.path()),
            Box::new(source),
            RecorderConfig::default(),
            Arc::new(move |e| ev.lock().unwrap().push(e)),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let stats = rec.stop().unwrap();
        assert!((stats.samples_written as i64 - 16_000).abs() <= 2, "{stats:?}");
        let recovered = read_journal(&dir.path().join("r.sjr")).unwrap();
        assert_eq!(recovered.samples.len() as u64, stats.samples_written);
        let frames = events
            .lock()
            .unwrap()
            .iter()
            .filter(|e| matches!(e, RecorderEvent::Frame { .. }))
            .count();
        assert_eq!(frames as u64, recovered.frames);
        assert!(frames >= 4);
    }

    #[test]
    fn limit_reached_is_signalled_once() {
        let dir = tempfile::tempdir().unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let ev = events.clone();
        let source = ToneSource::new(440.0, 16_000, 1).with_total(Duration::from_millis(2_000));
        let config = RecorderConfig { max_duration: Some(Duration::from_millis(500)), ..Default::default() };
        let rec = Recorder::start(journal(dir.path()), Box::new(source), config, Arc::new(move |e| {
            ev.lock().unwrap().push(e)
        }))
        .unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let stats = rec.stop().unwrap();
        let limits = events.lock().unwrap().iter().filter(|e| **e == RecorderEvent::LimitReached).count();
        assert_eq!(limits, 1);
        assert!(stats.duration_ms >= 500 && stats.duration_ms <= 760, "{stats:?}");
    }

    #[test]
    fn source_errors_mark_recording_interrupted() {
        struct Failing;
        struct Running;
        impl RunningSource for Running {
            fn stop(self: Box<Self>) {}
        }
        impl AudioSource for Failing {
            fn start(self: Box<Self>, sink: ChunkSink) -> Result<Box<dyn RunningSource>, AudioError> {
                sink.push(AudioChunk { samples: vec![0.1; 8_000], sample_rate: 16_000, channels: 1 });
                sink.error("device unplugged");
                Ok(Box::new(Running))
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let rec = Recorder::start(journal(dir.path()), Box::new(Failing), RecorderConfig::default(), Arc::new(|_| {}))
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let stats = rec.stop().unwrap();
        assert!(stats.interrupted);
        assert_eq!(stats.samples_written, 8_000);
    }
}
