use super::*;
use sotto_api::DictationFlag as F;
use sotto_audio::recorder::{AudioChunk, ChunkSink, RunningSource};
use sotto_audio::sources::ToneSource;
use sotto_stt::FixedEngine;
use std::sync::atomic::AtomicBool;

#[derive(Default)]
struct TestHost {
    events: Mutex<Vec<CoreEvent>>,
    clipboard: Mutex<Vec<String>>,
}

impl Host for TestHost {
    fn emit(&self, event: CoreEvent) {
        self.events.lock().push(event);
    }
    fn write_clipboard(&self, text: &str) -> std::result::Result<(), String> {
        self.clipboard.lock().push(text.to_string());
        Ok(())
    }
}

fn ready_status() -> ModelStatus {
    ModelStatus { state: ModelState::Ready, path: None, name: Some("fixed".into()), error: None, models_dir: String::new() }
}

fn open(dir: &Path) -> (Core, Arc<TestHost>) {
    let host = Arc::new(TestHost::default());
    let core = Core::open_with(Paths::new(dir), host.clone(), CoreOptions { retry_backoff: Duration::from_millis(10) })
        .unwrap();
    (core, host)
}

fn with_engine(core: &Core, engine: FixedEngine) {
    core.set_engine(Some(Arc::new(engine)), ready_status());
}

fn tone(ms: u64) -> Box<dyn AudioSource> {
    Box::new(ToneSource::new(440.0, 48_000, 2).with_total(Duration::from_millis(ms)))
}

/// Record a synthetic dictation of `ms` milliseconds and stop.
fn dictate(core: &Core, source: Box<dyn AudioSource>) -> String {
    core.start(source).unwrap();
    std::thread::sleep(Duration::from_millis(150)); // let the synthetic source finish pushing
    let id = core.stop().unwrap();
    assert!(core.wait_idle(Duration::from_secs(10)), "processing did not finish");
    id
}

const RAW: &str = "um so i think we should uh ship it on friday";
const CLEAN: &str = "So I think we should ship it on friday.";

#[test]
fn dictation_flows_from_audio_to_clipboard_keeping_raw_and_polished() {
    let dir = tempfile::tempdir().unwrap();
    let (core, host) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW));
    let id = dictate(&core, tone(1_000));

    let d = core.detail(&id).unwrap();
    assert_eq!(d.dictation.status, DictationStatus::Delivered);
    assert_eq!(d.raw_text.as_deref(), Some(RAW), "raw transcription stored verbatim");
    assert_eq!(d.current_text.as_deref(), Some(CLEAN));
    assert_eq!(*host.clipboard.lock(), vec![CLEAN.to_string()]);
    let audio = d.audio.unwrap();
    assert!((audio.duration_ms - 1_000).abs() <= 1, "{audio:?}");
    assert!(core.audio_file(&id).unwrap().unwrap().is_file());
    assert!(!core.paths().journal_for(&id).exists(), "journal removed after finalize");
    assert!(host.events.lock().iter().any(|e| matches!(e, CoreEvent::Delivered { .. })));
    assert!(host.events.lock().iter().any(|e| matches!(e, CoreEvent::Level { .. })));
}

#[test]
fn second_start_is_rejected_while_recording() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = open(dir.path());
    core.start(tone(5_000)).unwrap();
    assert!(matches!(core.start(tone(100)), Err(CoreError::AlreadyRecording)));
    assert!(core.is_recording());
    core.stop().unwrap();
    assert!(matches!(core.stop(), Err(CoreError::NotRecording)));
}

#[test]
fn waits_for_a_model_then_delivers_the_parked_dictation() {
    let dir = tempfile::tempdir().unwrap();
    let (core, host) = open(dir.path());
    let id = dictate(&core, tone(800));
    let s = core.store().summary(&id).unwrap();
    assert_eq!(s.status, DictationStatus::Queued);
    assert_eq!(s.last_error.as_deref(), Some(NO_MODEL_MESSAGE));

    with_engine(&core, FixedEngine::new(RAW));
    assert!(core.wait_idle(Duration::from_secs(10)));
    let s = core.store().summary(&id).unwrap();
    assert_eq!(s.status, DictationStatus::Delivered);
    assert_eq!(s.last_error, None);
    assert_eq!(host.clipboard.lock().len(), 1);
}

#[test]
fn silence_is_kept_but_never_transcribed_or_copied() {
    let dir = tempfile::tempdir().unwrap();
    let (core, host) = open(dir.path());
    let called = Arc::new(AtomicBool::new(false));
    let c = called.clone();
    with_engine(&core, FixedEngine::new("Thank you.").on_start(move || c.store(true, Ordering::SeqCst)));
    let id = dictate(&core, Box::new(ToneSource::new(440.0, 16_000, 1).amplitude(0.0).with_total(Duration::from_millis(1_500))));
    let d = core.detail(&id).unwrap();
    assert_eq!(d.dictation.status, DictationStatus::Ready);
    assert!(d.dictation.flags.contains(&F::NoSpeech));
    assert!(d.audio.is_some(), "audio is kept");
    assert!(!called.load(Ordering::SeqCst), "engine must not run on silence");
    assert!(host.clipboard.lock().is_empty());
}

#[test]
fn cancel_moves_the_recording_to_trash_with_audio() {
    let dir = tempfile::tempdir().unwrap();
    let (core, host) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW));
    core.start(tone(600)).unwrap();
    std::thread::sleep(Duration::from_millis(150));
    let id = core.cancel().unwrap();
    assert!(core.wait_idle(Duration::from_secs(5)));
    let d = core.detail(&id).unwrap();
    assert_eq!(d.dictation.status, DictationStatus::Cancelled);
    assert!(d.dictation.deleted_at.is_some());
    assert!(d.audio.is_some());
    assert!(d.raw_text.is_none());
    assert!(host.clipboard.lock().is_empty());
    let trash = core.list(&ListQuery { view: sotto_api::ListView::Trash, ..Default::default() }).unwrap();
    assert_eq!(trash.len(), 1);
}

#[test]
fn transient_failures_are_retried() {
    let dir = tempfile::tempdir().unwrap();
    let (core, host) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW).failing(2));
    let id = dictate(&core, tone(700));
    let d = core.detail(&id).unwrap();
    assert_eq!(d.dictation.status, DictationStatus::Delivered);
    assert_eq!(d.events.iter().filter(|e| e.kind == "error").count(), 2);
    assert_eq!(host.clipboard.lock().len(), 1);
}

#[test]
fn permanent_failure_keeps_audio_and_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW).failing(100));
    let id = dictate(&core, tone(700));
    let s = core.store().summary(&id).unwrap();
    assert_eq!(s.status, DictationStatus::Failed);
    assert!(s.last_error.unwrap().contains("simulated failure"));
    assert!(core.audio_file(&id).unwrap().unwrap().is_file());
    let attention = core.list(&ListQuery { view: sotto_api::ListView::NeedsAttention, ..Default::default() }).unwrap();
    assert_eq!(attention[0].id, id);

    with_engine(&core, FixedEngine::new(RAW));
    core.retry(&id).unwrap();
    assert!(core.wait_idle(Duration::from_secs(5)));
    assert_eq!(core.store().status(&id).unwrap(), DictationStatus::Ready, "manual retry does not auto-copy");
    assert_eq!(core.store().raw_text(&id).unwrap().as_deref(), Some(RAW));
}

/// Writes a journal the way a recording that crashed mid-way leaves it.
fn simulate_crashed_recording(dir: &Path, frames: usize) -> String {
    let paths = Paths::new(dir);
    paths.ensure().unwrap();
    let store = Store::open(&paths.db).unwrap();
    let id = uuid::Uuid::now_v7().to_string();
    store.create_dictation(&id, sotto_api::CleanupMode::Clean, 1_000).unwrap();
    let mut w = JournalWriter::create(
        &paths.journal_for(&id),
        &JournalHeader { dictation_id: id.clone(), sample_rate: 16_000, channels: 1, created_at_ms: 1_000 },
    )
    .unwrap();
    let frame: Vec<i16> = (0..4_000).map(|i| ((i as f32 * 0.07).sin() * 8_000.0) as i16).collect();
    for _ in 0..frames {
        w.append(&frame).unwrap();
    }
    // Torn final frame: header written, payload cut short.
    let mut torn = Vec::new();
    torn.extend_from_slice(&sotto_audio::journal::FRAME_MAGIC.to_le_bytes());
    torn.extend_from_slice(&(frames as u64).to_le_bytes());
    torn.extend_from_slice(&4_000u32.to_le_bytes());
    torn.extend_from_slice(&[0, 0, 0, 0, 1, 2, 3]);
    use std::io::Write;
    std::fs::OpenOptions::new().append(true).open(paths.journal_for(&id)).unwrap().write_all(&torn).unwrap();
    id
}

#[test]
fn recovery_rebuilds_a_crashed_recording_without_auto_copying() {
    let dir = tempfile::tempdir().unwrap();
    let id = simulate_crashed_recording(dir.path(), 6);
    let (core, host) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW));
    let report = core.recover().unwrap();
    assert_eq!(report.recovered, vec![id.clone()]);
    assert!(core.wait_idle(Duration::from_secs(10)));

    let d = core.detail(&id).unwrap();
    assert_eq!(d.dictation.status, DictationStatus::Ready, "recovered items are never auto-copied");
    assert!(d.dictation.flags.contains(&F::Recovered));
    assert_eq!(d.audio.unwrap().duration_ms, 1_500, "all 6 complete frames recovered, torn frame dropped");
    assert_eq!(d.raw_text.as_deref(), Some(RAW));
    assert!(host.clipboard.lock().is_empty());
    assert!(!core.paths().journal_for(&id).exists());
    let attention = core.list(&ListQuery { view: sotto_api::ListView::NeedsAttention, ..Default::default() }).unwrap();
    assert_eq!(attention.len(), 1);
    assert!(host.events.lock().iter().any(|e| matches!(e, CoreEvent::Notice { message, .. } if message.contains("Recovered 1 dictation"))));
}

#[test]
fn recovery_removes_journal_left_after_a_committed_save() {
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW));
    let id = dictate(&core, tone(500));
    // Crash between the commit and deleting the journal:
    std::fs::write(core.paths().journal_for(&id), b"leftover").unwrap();
    let report = core.recover().unwrap();
    assert_eq!(report.journals_cleaned, 1);
    assert!(report.recovered.is_empty());
    assert!(!core.paths().journal_for(&id).exists());
    assert_eq!(core.list(&ListQuery::default()).unwrap().len(), 1);
}

#[test]
fn recovery_closes_rows_that_never_captured_audio() {
    let dir = tempfile::tempdir().unwrap();
    {
        let paths = Paths::new(dir.path());
        paths.ensure().unwrap();
        Store::open(&paths.db).unwrap().create_dictation("crashed-early", sotto_api::CleanupMode::Clean, 1).unwrap();
    }
    let (core, _) = open(dir.path());
    let report = core.recover().unwrap();
    assert_eq!(report.failed, vec!["crashed-early".to_string()]);
    let s = core.store().summary("crashed-early").unwrap();
    assert_eq!(s.status, DictationStatus::Failed);
    assert!(s.flags.contains(&F::NoAudio) && s.flags.contains(&F::Recovered));
}

#[test]
fn recovery_never_discards_an_orphaned_journal() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::new(dir.path());
    paths.ensure().unwrap();
    let mut w = JournalWriter::create(
        &paths.journal_for("orphan"),
        &JournalHeader { dictation_id: "orphan".into(), sample_rate: 16_000, channels: 1, created_at_ms: 5 },
    )
    .unwrap();
    w.append(&[1000i16; 4000]).unwrap();
    drop(w);
    let (core, _) = open(dir.path());
    let report = core.recover().unwrap();
    assert_eq!(report.recovered, vec!["orphan".to_string()]);
    assert_eq!(core.store().summary("orphan").unwrap().duration_ms, Some(250));
}

#[test]
fn device_errors_auto_stop_and_keep_the_audio() {
    struct Unplugged;
    struct Running;
    impl RunningSource for Running {
        fn stop(self: Box<Self>) {}
    }
    impl AudioSource for Unplugged {
        fn start(self: Box<Self>, sink: ChunkSink) -> std::result::Result<Box<dyn RunningSource>, sotto_audio::AudioError> {
            sink.push(AudioChunk { samples: vec![0.2; 16_000], sample_rate: 16_000, channels: 1 });
            sink.error("Microphone error: device unplugged");
            Ok(Box::new(Running))
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let (core, _) = open(dir.path());
    let id = core.start(Box::new(Unplugged)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    // Wait for the committed state (not just `is_recording`, which flips
    // before the audio is finalized).
    while core.store().status(&id).unwrap() == DictationStatus::Recording && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!core.is_recording(), "recording auto-stopped");
    let s = core.store().summary(&id).unwrap();
    assert!(s.flags.contains(&F::Interrupted));
    assert_eq!(s.duration_ms, Some(1_000));
}

#[test]
fn copy_original_edit_and_restore() {
    let dir = tempfile::tempdir().unwrap();
    let (core, host) = open(dir.path());
    with_engine(&core, FixedEngine::new(RAW));
    let id = dictate(&core, tone(500));
    assert_eq!(core.copy(&id, CopyVariant::Original).unwrap(), RAW);
    core.save_edit(&id, "So I think we should ship it Monday.").unwrap();
    assert_eq!(core.copy(&id, CopyVariant::Current).unwrap(), "So I think we should ship it Monday.");
    let detail = core.detail(&id).unwrap();
    let polished_id = detail.revisions.iter().find(|r| r.kind == sotto_api::RevisionKind::Polished).unwrap().id.clone();
    let restored = core.restore_revision(&id, &polished_id).unwrap();
    assert_eq!(restored.current_text.as_deref(), Some(CLEAN));
    assert_eq!(restored.raw_text.as_deref(), Some(RAW));
    assert_eq!(core.copy_latest().unwrap().as_deref(), Some(CLEAN));
    assert_eq!(host.clipboard.lock().len(), 4);
}

#[test]
fn settings_persist_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    {
        let (core, _) = open(dir.path());
        let mut s = core.settings();
        s.auto_copy = false;
        s.cleanup_mode = sotto_api::CleanupMode::Verbatim;
        core.update_settings(s).unwrap();
    }
    let (core, _) = open(dir.path());
    assert!(!core.settings().auto_copy);
    assert_eq!(core.settings().cleanup_mode, sotto_api::CleanupMode::Verbatim);
}
