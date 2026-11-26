//! Non-microphone audio sources: test tones and WAV playback ("fake mic").
//! Used by tests, the chaos suite, the CLI and `SOTTO_FAKE_MIC` in the app.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::recorder::{AudioChunk, AudioSource, ChunkSink, RunningSource};
use crate::AudioError;

const CHUNK_MS: u64 = 10;

struct ThreadSource {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl RunningSource for ThreadSource {
    fn stop(mut self: Box<Self>) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

/// Generates chunks from `next` at real-time pace (or as fast as possible)
/// until `next` returns `None` or the source is stopped.
fn spawn_paced<F>(sink: ChunkSink, realtime: bool, mut next: F) -> Result<Box<dyn RunningSource>, AudioError>
where
    F: FnMut() -> Option<AudioChunk> + Send + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();
    let handle = std::thread::Builder::new().name("sotto-synthetic-source".into()).spawn(move || {
        let start = Instant::now();
        let mut produced_ms = 0u64;
        while !stop2.load(Ordering::SeqCst) {
            let Some(chunk) = next() else { break };
            if realtime {
                let due = start + Duration::from_millis(produced_ms);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
            }
            produced_ms += CHUNK_MS;
            // Faster-than-realtime producers must not overrun the writer.
            while !sink.push(chunk.clone()) {
                if stop2.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    })?;
    Ok(Box::new(ThreadSource { stop, handle: Some(handle) }))
}

/// A sine tone, optionally limited to a total duration.
pub struct ToneSource {
    freq: f32,
    sample_rate: u32,
    channels: u16,
    total: Option<Duration>,
    realtime: bool,
    amplitude: f32,
}

impl ToneSource {
    pub fn new(freq: f32, sample_rate: u32, channels: u16) -> Self {
        Self { freq, sample_rate, channels, total: None, realtime: false, amplitude: 0.3 }
    }
    /// 0.0 produces digital silence.
    pub fn amplitude(mut self, amplitude: f32) -> Self {
        self.amplitude = amplitude;
        self
    }
    pub fn with_total(mut self, total: Duration) -> Self {
        self.total = Some(total);
        self
    }
    pub fn realtime(mut self, realtime: bool) -> Self {
        self.realtime = realtime;
        self
    }
}

impl AudioSource for ToneSource {
    fn start(self: Box<Self>, sink: ChunkSink) -> Result<Box<dyn RunningSource>, AudioError> {
        let per_chunk = (self.sample_rate as u64 * CHUNK_MS / 1000) as usize;
        let total_samples = self.total.map(|t| (t.as_secs_f64() * self.sample_rate as f64) as usize);
        let mut n = 0usize;
        let (freq, rate, channels, amp) = (self.freq, self.sample_rate, self.channels, self.amplitude);
        spawn_paced(sink, self.realtime, move || {
            if total_samples.is_some_and(|t| n >= t) {
                return None;
            }
            let count = total_samples.map_or(per_chunk, |t| per_chunk.min(t - n));
            let mut samples = Vec::with_capacity(count * channels as usize);
            for i in 0..count {
                let v = (2.0 * std::f32::consts::PI * freq * (n + i) as f32 / rate as f32).sin() * amp;
                samples.extend(std::iter::repeat_n(v, channels as usize));
            }
            n += count;
            Some(AudioChunk { samples, sample_rate: rate, channels })
        })
    }
}

/// Plays a WAV file as if it were a microphone. After the file ends it goes
/// quiet (like a real mic in a silent room) and sets [`WavFileSource::finished`].
pub struct WavFileSource {
    path: PathBuf,
    realtime: bool,
    finished: Arc<AtomicBool>,
}

impl WavFileSource {
    pub fn new(path: impl Into<PathBuf>, realtime: bool) -> Self {
        Self { path: path.into(), realtime, finished: Arc::new(AtomicBool::new(false)) }
    }

    /// Becomes true once every sample of the file has been delivered.
    pub fn finished(&self) -> Arc<AtomicBool> {
        self.finished.clone()
    }
}

impl AudioSource for WavFileSource {
    fn start(self: Box<Self>, sink: ChunkSink) -> Result<Box<dyn RunningSource>, AudioError> {
        let decoded = crate::wav::read_wav_mono_16k(&self.path)?;
        let samples = decoded.samples;
        let per_chunk = (crate::TARGET_SAMPLE_RATE as u64 * CHUNK_MS / 1000) as usize;
        let mut pos = 0usize;
        let finished = self.finished.clone();
        spawn_paced(sink, self.realtime, move || {
            if pos >= samples.len() {
                finished.store(true, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(CHUNK_MS));
                return Some(AudioChunk { samples: Vec::new(), sample_rate: crate::TARGET_SAMPLE_RATE, channels: 1 });
            }
            let end = (pos + per_chunk).min(samples.len());
            let chunk = samples[pos..end].to_vec();
            pos = end;
            Some(AudioChunk { samples: chunk, sample_rate: crate::TARGET_SAMPLE_RATE, channels: 1 })
        })
    }
}
