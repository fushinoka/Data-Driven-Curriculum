use std::collections::{HashMap, HashSet};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use parking_lot::{Mutex, RwLock};
use sotto_api::{
    preview_of, CopyVariant, CoreEvent, DictationDetail, DictationFlag, DictationStatus, DictationSummary,
    ListQuery, ModelState, ModelStatus, NoticeLevel, RecorderPhase, RecorderState, Settings,
};
use sotto_audio::journal::{read_journal, JournalHeader, JournalWriter};
use sotto_audio::{sync_dir, vad, wav, AudioSource, Recorder, RecorderConfig, RecorderEvent, TARGET_SAMPLE_RATE};
use sotto_polish::{polish, PolishOptions};
use sotto_store::{now_ms, FinalizeRecording, NewAudio, PolishedText, RawTranscript, Store, StoreError};
use sotto_stt::{SttEngine, SttRequest};

use crate::paths::Paths;

pub const NO_MODEL_MESSAGE: &str =
    "Waiting for a speech model. Download one (see Settings → Speech model); this dictation will be transcribed automatically.";
const SETTINGS_KEY: &str = "app";
const MAX_ATTEMPTS: i64 = 3;
/// A live dictation parked for lack of a model is still auto-copied if the
/// model becomes ready within this window; later it would surprise the user.
const PARKED_DELIVERY_WINDOW: Duration = Duration::from_secs(120);

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Audio(#[from] sotto_audio::AudioError),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("A dictation is already being recorded.")]
    AlreadyRecording,
    #[error("Nothing is being recorded.")]
    NotRecording,
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// What the embedding application (desktop shell, CLI, tests) provides.
pub trait Host: Send + Sync + 'static {
    fn emit(&self, event: CoreEvent);
    fn write_clipboard(&self, text: &str) -> std::result::Result<(), String>;
}

pub struct NullHost;

impl Host for NullHost {
    fn emit(&self, _event: CoreEvent) {}
    fn write_clipboard(&self, _text: &str) -> std::result::Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct CoreOptions {
    /// First retry delay; doubles ×4 per attempt (1 s, 4 s by default).
    pub retry_backoff: Duration,
}

impl Default for CoreOptions {
    fn default() -> Self {
        Self { retry_backoff: Duration::from_secs(1) }
    }
}

#[derive(Debug, Default, Clone, PartialEq)]
pub struct RecoveryReport {
    /// Recordings rebuilt from journals left by a crash.
    pub recovered: Vec<String>,
    /// Journals whose recording had already been saved (crash during cleanup).
    pub journals_cleaned: u32,
    /// Rows left in `recording` with no audio at all.
    pub failed: Vec<String>,
    /// Dictations whose processing was resumed.
    pub resumed: u32,
}

#[derive(Clone)]
pub struct Core {
    inner: Arc<Inner>,
}

struct Inner {
    paths: Paths,
    store: Store,
    host: Arc<dyn Host>,
    options: CoreOptions,
    settings: RwLock<Settings>,
    engine: RwLock<Option<Arc<dyn SttEngine>>>,
    model: RwLock<ModelStatus>,
    active: Mutex<Option<Active>>,
    work_tx: Sender<Work>,
    in_flight: Mutex<HashSet<String>>,
    scheduled_retries: AtomicUsize,
    parked_live: Mutex<HashMap<String, Instant>>,
}

struct Active {
    id: String,
    started_at: i64,
    recorder: Recorder,
    journal: PathBuf,
}

enum Work {
    Process { id: String, deliver: bool },
    Shutdown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FinalizeKind {
    Live { interrupted: bool },
    Cancelled,
    Recovered,
}

impl Core {
    pub fn open(paths: Paths, host: Arc<dyn Host>) -> Result<Core> {
        Self::open_with(paths, host, CoreOptions::default())
    }

    pub fn open_with(paths: Paths, host: Arc<dyn Host>, options: CoreOptions) -> Result<Core> {
        paths.ensure()?;
        let store = Store::open(&paths.db)?;
        store.integrity_check()?;
        let settings = store.get_setting::<Settings>(SETTINGS_KEY)?.unwrap_or_default().normalized();
        let (work_tx, work_rx) = unbounded();
        let model = ModelStatus {
            state: ModelState::Missing,
            path: None,
            name: None,
            error: None,
            models_dir: paths.models.display().to_string(),
        };
        let inner = Arc::new(Inner {
            paths,
            store,
            host,
            options,
            settings: RwLock::new(settings),
            engine: RwLock::new(None),
            model: RwLock::new(model),
            active: Mutex::new(None),
            work_tx,
            in_flight: Mutex::new(HashSet::new()),
            scheduled_retries: AtomicUsize::new(0),
            parked_live: Mutex::new(HashMap::new()),
        });
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("sotto-worker".into())
            .spawn(move || worker_loop(weak, work_rx))?;
        Ok(Core { inner })
    }

    pub fn paths(&self) -> &Paths {
        &self.inner.paths
    }

    pub fn store(&self) -> &Store {
        &self.inner.store
    }

    fn emit(&self, event: CoreEvent) {
        self.inner.host.emit(event);
    }

    fn emit_status(&self, id: &str) {
        if let Ok(status) = self.inner.store.status(id) {
            self.emit(CoreEvent::DictationUpdated { id: id.to_string(), status });
        }
    }

    fn notice(&self, level: NoticeLevel, message: impl Into<String>) {
        self.emit(CoreEvent::Notice { level, message: message.into() });
    }

    // ------------------------------------------------------------- recording

    /// Begin a dictation. The history row and journal exist before the
    /// microphone opens, so no outcome after this point can lose audio.
    pub fn start(&self, source: Box<dyn AudioSource>) -> Result<String> {
        let mut active = self.inner.active.lock();
        if active.is_some() {
            return Err(CoreError::AlreadyRecording);
        }
        let settings = self.settings();
        let id = uuid::Uuid::now_v7().to_string();
        let started_at = now_ms();
        self.inner.store.create_dictation(&id, settings.cleanup_mode, started_at)?;

        let journal_path = self.inner.paths.journal_for(&id);
        let header = JournalHeader {
            dictation_id: id.clone(),
            sample_rate: TARGET_SAMPLE_RATE,
            channels: 1,
            created_at_ms: started_at,
        };
        let journal = match JournalWriter::create(&journal_path, &header) {
            Ok(j) => j,
            Err(e) => {
                let msg = format!("Could not create the recording journal: {e}");
                self.fail_unstarted(&id, &msg);
                return Err(e.into());
            }
        };

        let config = RecorderConfig {
            max_duration: Some(Duration::from_secs(settings.max_duration_secs as u64)),
            ..RecorderConfig::default()
        };
        let weak = Arc::downgrade(&self.inner);
        let event_id = id.clone();
        let on_event = Arc::new(move |ev: RecorderEvent| {
            if let Some(inner) = weak.upgrade() {
                Core { inner }.on_recorder_event(&event_id, ev);
            }
        });
        let recorder = match Recorder::start(journal, source, config, on_event) {
            Ok(r) => r,
            Err(e) => {
                // The microphone could not be opened. Close the row out.
                let _ = self.finalize(&id, &journal_path, FinalizeKind::Live { interrupted: true });
                let _ = self.inner.store.record_failure(&id, &e.to_string(), true);
                self.emit_status(&id);
                return Err(e.into());
            }
        };
        *active = Some(Active { id: id.clone(), started_at, recorder, journal: journal_path });
        drop(active);
        self.emit(CoreEvent::Recorder(RecorderState {
            phase: RecorderPhase::Recording,
            dictation_id: Some(id.clone()),
            started_at: Some(started_at),
        }));
        self.emit_status(&id);
        Ok(id)
    }

    /// Stop recording, persist the audio and queue it for processing.
    pub fn stop(&self) -> Result<String> {
        let active = self.inner.active.lock().take().ok_or(CoreError::NotRecording)?;
        let stats = active.recorder.stop();
        self.emit_idle();
        let interrupted = match &stats {
            Ok(s) => s.interrupted,
            Err(e) => {
                tracing::error!("recorder failed: {e}; finalizing from journal");
                true
            }
        };
        let status = self.finalize(&active.id, &active.journal, FinalizeKind::Live { interrupted })?;
        self.emit_status(&active.id);
        if status == DictationStatus::Queued {
            let deliver = self.settings().auto_copy;
            self.enqueue(&active.id, deliver);
        } else if status == DictationStatus::Failed {
            self.notice(NoticeLevel::Warning, "No audio was captured. Check your microphone in Settings.");
        }
        Ok(active.id)
    }

    /// Stop and move the recording to Trash (audio kept, no processing).
    pub fn cancel(&self) -> Result<String> {
        let active = self.inner.active.lock().take().ok_or(CoreError::NotRecording)?;
        let _ = active.recorder.stop();
        self.emit_idle();
        self.finalize(&active.id, &active.journal, FinalizeKind::Cancelled)?;
        self.emit_status(&active.id);
        Ok(active.id)
    }

    /// Toggle helper for shortcuts: returns the id and whether recording started.
    pub fn toggle(&self, source: impl FnOnce() -> Box<dyn AudioSource>) -> Result<(String, bool)> {
        if self.is_recording() {
            self.stop().map(|id| (id, false))
        } else {
            self.start(source()).map(|id| (id, true))
        }
    }

    pub fn is_recording(&self) -> bool {
        self.inner.active.lock().is_some()
    }

    pub fn recorder_state(&self) -> RecorderState {
        match &*self.inner.active.lock() {
            Some(a) => RecorderState {
                phase: RecorderPhase::Recording,
                dictation_id: Some(a.id.clone()),
                started_at: Some(a.started_at),
            },
            None => RecorderState { phase: RecorderPhase::Idle, dictation_id: None, started_at: None },
        }
    }

    fn emit_idle(&self) {
        self.emit(CoreEvent::Recorder(RecorderState { phase: RecorderPhase::Idle, dictation_id: None, started_at: None }));
    }

    fn on_recorder_event(&self, id: &str, ev: RecorderEvent) {
        match ev {
            RecorderEvent::Frame { rms, captured_ms } => self.emit(CoreEvent::Level { rms, captured_ms }),
            RecorderEvent::SourceError(message) => {
                self.notice(NoticeLevel::Error, format!("{message}. Your recording so far is saved."));
                self.stop_async(id);
            }
            RecorderEvent::LimitReached => {
                self.notice(NoticeLevel::Warning, "Maximum dictation length reached; recording stopped and saved.");
                self.stop_async(id);
            }
        }
    }

    /// Stop from a non-owner thread (recorder callbacks must not join themselves).
    fn stop_async(&self, id: &str) {
        let core = self.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            let current = core.inner.active.lock().as_ref().map(|a| a.id.clone());
            if current.as_deref() == Some(id.as_str()) {
                if let Err(e) = core.stop() {
                    tracing::error!("auto-stop failed: {e}");
                }
            }
        });
    }

    fn fail_unstarted(&self, id: &str, message: &str) {
        let _ = self.inner.store.finalize_recording(
            id,
            FinalizeRecording {
                ended_at: now_ms(),
                duration_ms: 0,
                audio: None,
                add_flags: vec![DictationFlag::NoAudio],
                next: DictationStatus::Failed,
                trash: false,
                error: Some(message.to_string()),
            },
        );
        self.emit_status(id);
    }

    /// Journal → WAV → one transaction → delete journal.
    fn finalize(&self, id: &str, journal_path: &Path, kind: FinalizeKind) -> Result<DictationStatus> {
        let (samples, created_at) = match read_journal(journal_path) {
            Ok(j) => {
                if j.truncated() {
                    tracing::warn!(id, valid = j.valid_bytes, total = j.total_bytes, "journal had a torn tail");
                }
                (j.samples, Some(j.header.created_at_ms))
            }
            Err(e) => {
                tracing::warn!(id, "journal unreadable: {e}");
                (Vec::new(), None)
            }
        };
        let duration_ms = samples.len() as i64 * 1000 / TARGET_SAMPLE_RATE as i64;
        let ended_at = match (kind, created_at) {
            (FinalizeKind::Recovered, Some(c)) => c + duration_ms,
            _ => now_ms(),
        };
        let mut flags = Vec::new();
        match kind {
            FinalizeKind::Recovered => flags.push(DictationFlag::Recovered),
            FinalizeKind::Live { interrupted: true } => flags.push(DictationFlag::Interrupted),
            _ => {}
        }
        let cancelled = kind == FinalizeKind::Cancelled;
        let (audio, next, error) = if samples.is_empty() {
            flags.push(DictationFlag::NoAudio);
            let next = if cancelled { DictationStatus::Cancelled } else { DictationStatus::Failed };
            (None, next, (!cancelled).then(|| "No audio was captured.".to_string()))
        } else {
            let rel = Paths::audio_rel(id);
            let bytes = wav::write_wav_atomic(&self.inner.paths.resolve(&rel), &samples, TARGET_SAMPLE_RATE)?;
            let audio = NewAudio { path: rel, sample_rate: TARGET_SAMPLE_RATE, duration_ms, bytes: bytes as i64 };
            let next = if cancelled { DictationStatus::Cancelled } else { DictationStatus::Queued };
            (Some(audio), next, None)
        };
        self.inner.store.finalize_recording(
            id,
            FinalizeRecording { ended_at, duration_ms, audio, add_flags: flags, next, trash: cancelled, error },
        )?;
        remove_journal(journal_path)?;
        Ok(next)
    }

    // -------------------------------------------------------------- recovery

    /// Run once at startup: rebuild recordings from journals, close out rows
    /// that never captured audio, and resume unfinished processing.
    pub fn recover(&self) -> Result<RecoveryReport> {
        let mut report = RecoveryReport::default();
        let active_id = self.inner.active.lock().as_ref().map(|a| a.id.clone());

        let mut journals: Vec<PathBuf> = std::fs::read_dir(&self.inner.paths.journals)?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "sjr"))
            .collect();
        journals.sort();
        for path in journals {
            let Some(id) = path.file_stem().map(|s| s.to_string_lossy().to_string()) else { continue };
            if active_id.as_deref() == Some(id.as_str()) {
                continue;
            }
            match self.inner.store.status(&id) {
                Ok(DictationStatus::Recording) => {
                    self.finalize(&id, &path, FinalizeKind::Recovered)?;
                    report.recovered.push(id);
                }
                Ok(_) => {
                    // Saved before the crash; only the journal deletion was lost.
                    remove_journal(&path)?;
                    report.journals_cleaned += 1;
                }
                Err(StoreError::NotFound(_)) => {
                    // Should be impossible (the row is written first) but never discard audio.
                    let created = read_journal(&path).map(|j| j.header.created_at_ms).unwrap_or_else(|_| now_ms());
                    self.inner.store.create_dictation(&id, self.settings().cleanup_mode, created)?;
                    self.finalize(&id, &path, FinalizeKind::Recovered)?;
                    report.recovered.push(id);
                }
                Err(e) => return Err(e.into()),
            }
        }

        for id in self.inner.store.ids_with_status(DictationStatus::Recording)? {
            if active_id.as_deref() == Some(id.as_str()) {
                continue;
            }
            let _ = self.inner.store.finalize_recording(
                &id,
                FinalizeRecording {
                    ended_at: now_ms(),
                    duration_ms: 0,
                    audio: None,
                    add_flags: vec![DictationFlag::Recovered, DictationFlag::NoAudio],
                    next: DictationStatus::Failed,
                    trash: false,
                    error: Some("The app stopped before any audio was captured.".into()),
                },
            );
            report.failed.push(id);
        }

        report.resumed = self.resume_pending()?;
        if !report.recovered.is_empty() {
            let n = report.recovered.len();
            self.notice(
                NoticeLevel::Info,
                format!(
                    "Recovered {n} dictation{} from your last session. Find {} in Needs attention.",
                    if n == 1 { "" } else { "s" },
                    if n == 1 { "it" } else { "them" }
                ),
            );
        }
        for id in report.recovered.iter().chain(report.failed.iter()) {
            self.emit_status(id);
        }
        Ok(report)
    }

    /// Queue every dictation that still needs processing. Returns the count.
    pub fn resume_pending(&self) -> Result<u32> {
        let ids = self.inner.store.pending_work()?;
        let mut parked = self.inner.parked_live.lock();
        for id in &ids {
            let deliver = parked.remove(id).is_some_and(|t| t.elapsed() < PARKED_DELIVERY_WINDOW);
            self.enqueue(id, deliver);
        }
        Ok(ids.len() as u32)
    }

    fn enqueue(&self, id: &str, deliver: bool) {
        if self.inner.in_flight.lock().insert(id.to_string()) {
            let _ = self.inner.work_tx.send(Work::Process { id: id.to_string(), deliver });
        }
    }

    // ------------------------------------------------------------ processing

    /// Process one dictation. Returns a retry delay if it should be retried
    /// (the caller schedules it after clearing the in-flight marker).
    fn process(&self, id: &str, deliver: bool) -> Option<Duration> {
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| self.try_process(id, deliver)));
        let error = match result {
            Ok(Ok(())) => return None,
            Ok(Err(e)) => e.to_string(),
            Err(_) => "the speech engine crashed".to_string(),
        };
        tracing::warn!(id, "processing failed: {error}");
        let attempts = self.inner.store.attempts(id).unwrap_or(MAX_ATTEMPTS) + 1;
        let permanent = attempts >= MAX_ATTEMPTS;
        if let Err(e) = self.inner.store.record_failure(id, &error, permanent) {
            tracing::error!(id, "could not record failure: {e}");
            return None;
        }
        self.emit_status(id);
        if permanent {
            self.notice(
                NoticeLevel::Error,
                format!("Transcription failed: {error}. The audio is saved; retry it from History."),
            );
            None
        } else {
            // Counted before the in-flight marker is cleared so `is_idle` never
            // reports idle while a retry is pending.
            self.inner.scheduled_retries.fetch_add(1, Ordering::SeqCst);
            Some(self.inner.options.retry_backoff * 4u32.pow((attempts - 1) as u32))
        }
    }

    fn schedule_retry(&self, id: String, deliver: bool, delay: Duration) {
        let core = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(delay);
            core.enqueue(&id, deliver);
            core.inner.scheduled_retries.fetch_sub(1, Ordering::SeqCst);
        });
    }

    fn try_process(&self, id: &str, deliver: bool) -> Result<()> {
        let store = &self.inner.store;
        let settings = self.settings();

        if matches!(store.status(id)?, DictationStatus::Queued | DictationStatus::Transcribing) {
            let Some(engine) = self.engine() else {
                store.set_waiting_reason(id, Some(NO_MODEL_MESSAGE))?;
                if deliver {
                    self.inner.parked_live.lock().insert(id.to_string(), Instant::now());
                }
                self.emit_status(id);
                return Ok(());
            };
            store.begin_stage(id, &[DictationStatus::Queued, DictationStatus::Transcribing], DictationStatus::Transcribing)?;
            self.emit_status(id);

            let rel = store.audio_path(id)?.ok_or_else(|| CoreError::Other("the audio file is missing".into()))?;
            let audio = wav::read_wav_mono_16k(&self.inner.paths.resolve(&rel))?;
            let raw = match vad::speech_bounds(&audio.samples, TARGET_SAMPLE_RATE) {
                None => RawTranscript {
                    text: String::new(),
                    segments_json: None,
                    engine: engine.engine_id().to_string(),
                    model_id: engine.model_id().to_string(),
                    language: None,
                    no_speech: true,
                },
                Some(bounds) => {
                    let prompt = (!settings.vocabulary.is_empty()).then(|| settings.vocabulary.join(", "));
                    let transcript = engine
                        .transcribe(&SttRequest {
                            samples: &audio.samples[bounds.start..bounds.end],
                            language: settings.language.as_deref(),
                            initial_prompt: prompt.as_deref(),
                        })
                        .map_err(|e| CoreError::Other(e.to_string()))?;
                    let offset = bounds.start as i64 * 1000 / TARGET_SAMPLE_RATE as i64;
                    let segments: Vec<_> = transcript
                        .segments
                        .into_iter()
                        .map(|mut s| {
                            s.start_ms += offset;
                            s.end_ms += offset;
                            s
                        })
                        .collect();
                    let text = transcript.text.trim().to_string();
                    RawTranscript {
                        no_speech: text.is_empty(),
                        text,
                        segments_json: serde_json::to_string(&segments).ok(),
                        engine: engine.engine_id().to_string(),
                        model_id: engine.model_id().to_string(),
                        language: transcript.language,
                    }
                }
            };
            let no_speech = raw.no_speech;
            store.save_raw(id, raw)?;
            self.emit_status(id);
            if no_speech {
                self.notice(NoticeLevel::Info, "No speech detected. The recording is kept in History.");
                return Ok(());
            }
        }

        if matches!(store.status(id)?, DictationStatus::Transcribed | DictationStatus::Polishing) {
            store.begin_stage(id, &[DictationStatus::Transcribed, DictationStatus::Polishing], DictationStatus::Polishing)?;
            self.emit_status(id);
            let raw = store.raw_text(id)?.unwrap_or_default();
            let mode = store.summary(id)?.mode;
            let outcome = polish(&raw, &PolishOptions { mode, protected_terms: settings.vocabulary.clone() });
            store.save_polished(
                id,
                PolishedText {
                    text: outcome.text,
                    engine: sotto_polish::ENGINE_ID.into(),
                    prompt_version: sotto_polish::PROMPT_VERSION.into(),
                    validator: outcome.report,
                    fallback: outcome.fallback,
                },
            )?;
            self.emit_status(id);
        }

        if deliver && store.status(id)? == DictationStatus::Ready {
            let text = store.current_text(id)?.unwrap_or_default();
            if !text.trim().is_empty() {
                match self.inner.host.write_clipboard(&text) {
                    Ok(()) => {
                        store.mark_delivered(id, now_ms())?;
                        self.emit(CoreEvent::Delivered { id: id.to_string(), preview: preview_of(&text, 80) });
                        self.emit_status(id);
                    }
                    Err(e) => {
                        store.add_event(id, "copy_failed", Some(&e))?;
                        self.notice(
                            NoticeLevel::Warning,
                            format!("Couldn't copy to the clipboard ({e}). The text is saved in History."),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// True when no processing is running or scheduled.
    pub fn is_idle(&self) -> bool {
        self.inner.in_flight.lock().is_empty() && self.inner.scheduled_retries.load(Ordering::SeqCst) == 0
    }

    /// Block until idle or `timeout` (tests and the CLI).
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.is_idle() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        self.is_idle()
    }

    // ---------------------------------------------------------------- model

    pub fn engine(&self) -> Option<Arc<dyn SttEngine>> {
        self.inner.engine.read().clone()
    }

    pub fn model_status(&self) -> ModelStatus {
        self.inner.model.read().clone()
    }

    /// Install (or remove) the speech engine. Pending work resumes when ready.
    pub fn set_engine(&self, engine: Option<Arc<dyn SttEngine>>, status: ModelStatus) {
        let ready = engine.is_some();
        *self.inner.engine.write() = engine;
        *self.inner.model.write() = status.clone();
        self.emit(CoreEvent::Model(status));
        if ready {
            if let Ok(ids) = self.inner.store.pending_work() {
                for id in ids {
                    let _ = self.inner.store.set_waiting_reason(&id, None);
                }
            }
            if let Err(e) = self.resume_pending() {
                tracing::error!("could not resume pending work: {e}");
            }
        }
    }

    pub fn set_model_status(&self, status: ModelStatus) {
        *self.inner.model.write() = status.clone();
        self.emit(CoreEvent::Model(status));
    }

    // ------------------------------------------------------- history & settings

    pub fn settings(&self) -> Settings {
        self.inner.settings.read().clone()
    }

    pub fn update_settings(&self, settings: Settings) -> Result<Settings> {
        let settings = settings.normalized();
        self.inner.store.set_setting(SETTINGS_KEY, &settings)?;
        *self.inner.settings.write() = settings.clone();
        Ok(settings)
    }

    pub fn list(&self, query: &ListQuery) -> Result<Vec<DictationSummary>> {
        Ok(self.inner.store.list(query)?)
    }

    pub fn detail(&self, id: &str) -> Result<DictationDetail> {
        Ok(self.inner.store.detail(id)?)
    }

    pub fn pending_count(&self) -> u32 {
        self.inner.store.count_pending().unwrap_or(0)
    }

    /// Copy the current or original text to the clipboard.
    pub fn copy(&self, id: &str, variant: CopyVariant) -> Result<String> {
        let text = match variant {
            CopyVariant::Current => self.inner.store.current_text(id)?,
            CopyVariant::Original => self.inner.store.raw_text(id)?,
        }
        .ok_or_else(|| CoreError::Other("This dictation has no text yet.".into()))?;
        self.inner.host.write_clipboard(&text).map_err(CoreError::Other)?;
        let label = match variant {
            CopyVariant::Current => "current",
            CopyVariant::Original => "original",
        };
        self.inner.store.record_copy(id, now_ms(), label)?;
        self.emit_status(id);
        Ok(text)
    }

    /// Re-copy the most recent dictation that has text.
    pub fn copy_latest(&self) -> Result<Option<String>> {
        match self.inner.store.latest_with_text()? {
            Some(id) => self.copy(&id, CopyVariant::Current).map(Some),
            None => Ok(None),
        }
    }

    pub fn save_edit(&self, id: &str, text: &str) -> Result<DictationDetail> {
        self.inner.store.save_user_edit(id, text)?;
        self.emit_status(id);
        self.detail(id)
    }

    pub fn restore_revision(&self, id: &str, revision_id: &str) -> Result<DictationDetail> {
        self.inner.store.restore_revision(id, revision_id)?;
        self.emit_status(id);
        self.detail(id)
    }

    pub fn retry(&self, id: &str) -> Result<()> {
        self.inner.store.requeue(id)?;
        self.emit_status(id);
        self.enqueue(id, false);
        Ok(())
    }

    pub fn set_starred(&self, id: &str, starred: bool) -> Result<()> {
        self.inner.store.set_starred(id, starred)?;
        self.emit_status(id);
        Ok(())
    }

    pub fn trash(&self, id: &str) -> Result<()> {
        if self.inner.active.lock().as_ref().is_some_and(|a| a.id == id) {
            return Err(CoreError::Other("Stop the recording before moving it to Trash.".into()));
        }
        self.inner.store.move_to_trash(id, now_ms())?;
        self.emit_status(id);
        Ok(())
    }

    pub fn untrash(&self, id: &str) -> Result<()> {
        self.inner.store.restore_from_trash(id)?;
        self.emit_status(id);
        Ok(())
    }

    pub fn audio_file(&self, id: &str) -> Result<Option<PathBuf>> {
        Ok(self.inner.store.audio_path(id)?.map(|rel| self.inner.paths.resolve(&rel)))
    }

    /// Stop any recording (saving it) and stop the worker. Unfinished
    /// processing is durable and resumes on the next launch.
    pub fn shutdown(&self) {
        if self.is_recording() {
            if let Err(e) = self.stop() {
                tracing::error!("could not stop recording during shutdown: {e}");
            }
        }
        let _ = self.inner.work_tx.send(Work::Shutdown);
    }
}

fn worker_loop(weak: Weak<Inner>, rx: Receiver<Work>) {
    while let Ok(work) = rx.recv() {
        match work {
            Work::Shutdown => break,
            Work::Process { id, deliver } => {
                let Some(inner) = weak.upgrade() else { break };
                let core = Core { inner };
                let retry = core.process(&id, deliver);
                core.inner.in_flight.lock().remove(&id);
                if let Some(delay) = retry {
                    core.schedule_retry(id, deliver, delay);
                }
            }
        }
    }
}

fn remove_journal(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    if let Some(dir) = path.parent() {
        sync_dir(dir)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
