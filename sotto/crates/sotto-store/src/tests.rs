use super::*;

fn validator(text: &str) -> ValidationReport {
    ValidationReport {
        passed: true,
        mode: CleanupMode::Clean,
        raw_words: text.split_whitespace().count() as u32,
        cleaned_words: text.split_whitespace().count() as u32,
        removed_fillers: 0,
        disallowed_ops: 0,
        disallowed_ratio: 0.0,
        inserted_content_words: vec![],
        missing_protected: vec![],
        length_ratio: 1.0,
        decision: "accepted".into(),
    }
}

fn finalize(store: &Store, id: &str) {
    store
        .finalize_recording(
            id,
            FinalizeRecording {
                ended_at: 2_000,
                duration_ms: 1_000,
                audio: Some(NewAudio { path: format!("audio/{id}.wav"), sample_rate: 16_000, duration_ms: 1_000, bytes: 32_044 }),
                add_flags: vec![],
                next: DictationStatus::Queued,
                trash: false,
                error: None,
            },
        )
        .unwrap();
}

fn raw(text: &str) -> RawTranscript {
    RawTranscript {
        text: text.into(),
        segments_json: None,
        engine: "test".into(),
        model_id: "tiny".into(),
        language: Some("en".into()),
        no_speech: false,
    }
}

fn polished(text: &str) -> PolishedText {
    PolishedText {
        text: text.into(),
        engine: "rules".into(),
        prompt_version: "rules-v1".into(),
        validator: validator(text),
        fallback: false,
    }
}

/// A dictation that has gone all the way to `ready`.
fn ready(store: &Store, id: &str, started_at: i64, raw_text: &str, clean: &str) {
    store.create_dictation(id, CleanupMode::Clean, started_at).unwrap();
    finalize(store, id);
    assert!(store.begin_stage(id, &[DictationStatus::Queued], DictationStatus::Transcribing).unwrap());
    store.save_raw(id, raw(raw_text)).unwrap();
    assert!(store.begin_stage(id, &[DictationStatus::Transcribed], DictationStatus::Polishing).unwrap());
    store.save_polished(id, polished(clean)).unwrap();
}

#[test]
fn full_lifecycle_keeps_raw_and_polished() {
    let store = Store::open_in_memory().unwrap();
    ready(&store, "a", 1_000, "um so i think", "So I think.");
    store.mark_delivered("a", 3_000).unwrap();

    let d = store.detail("a").unwrap();
    assert_eq!(d.dictation.status, DictationStatus::Delivered);
    assert_eq!(d.raw_text.as_deref(), Some("um so i think"));
    assert_eq!(d.current_text.as_deref(), Some("So I think."));
    assert_eq!(d.revisions.len(), 2);
    assert_eq!(d.revisions[0].kind, RevisionKind::Raw);
    assert_eq!(d.revisions[1].kind, RevisionKind::Polished);
    assert_eq!(d.revisions[1].parent_id.as_deref(), Some(d.revisions[0].id.as_str()));
    assert!(d.revisions[1].validator.as_ref().unwrap().passed);
    assert_eq!(d.audio.unwrap().duration_ms, 1_000);
    assert_eq!(d.dictation.copied_at, Some(3_000));
    let kinds: Vec<_> = d.events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["recording_started", "recording_saved", "transcribed", "polished", "copied"]);
}

#[test]
fn revisions_cannot_be_modified_or_deleted() {
    let store = Store::open_in_memory().unwrap();
    ready(&store, "a", 1_000, "original words", "Original words.");
    let upd = store.with_connection(|c| c.execute("UPDATE transcript_revisions SET text = 'tampered'", []));
    assert!(upd.is_err(), "UPDATE must be rejected");
    let del = store.with_connection(|c| c.execute("DELETE FROM transcript_revisions", []));
    assert!(del.is_err(), "DELETE must be rejected");
    assert_eq!(store.raw_text("a").unwrap().as_deref(), Some("original words"));
}

#[test]
fn save_raw_is_idempotent_and_only_one_raw_exists() {
    let store = Store::open_in_memory().unwrap();
    store.create_dictation("a", CleanupMode::Clean, 1).unwrap();
    finalize(&store, "a");
    let first = store.save_raw("a", raw("hello")).unwrap();
    let second = store.save_raw("a", raw("different")).unwrap();
    assert_eq!(first, second);
    assert_eq!(store.raw_text("a").unwrap().as_deref(), Some("hello"));
}

#[test]
fn invalid_transitions_are_rejected() {
    let store = Store::open_in_memory().unwrap();
    store.create_dictation("a", CleanupMode::Clean, 1).unwrap();
    // cannot transcribe while still recording
    assert!(matches!(store.save_raw("a", raw("x")), Err(StoreError::InvalidState { .. })));
    finalize(&store, "a");
    // cannot finalize twice
    let again = store.finalize_recording(
        "a",
        FinalizeRecording {
            ended_at: 1,
            duration_ms: 1,
            audio: None,
            add_flags: vec![],
            next: DictationStatus::Queued,
            trash: false,
            error: None,
        },
    );
    assert!(matches!(again, Err(StoreError::InvalidState { .. })));
    assert!(!store.begin_stage("a", &[DictationStatus::Transcribed], DictationStatus::Polishing).unwrap());
    assert!(matches!(store.status("missing"), Err(StoreError::NotFound(_))));
}

#[test]
fn edits_and_restores_append_revisions() {
    let store = Store::open_in_memory().unwrap();
    ready(&store, "a", 1, "the raw text", "The raw text.");
    store.save_user_edit("a", "The edited text.").unwrap();
    // identical edit is a no-op
    store.save_user_edit("a", "The edited text.").unwrap();
    let d = store.detail("a").unwrap();
    assert_eq!(d.revisions.len(), 3);
    assert!(d.dictation.flags.contains(&DictationFlag::Edited));
    assert_eq!(d.current_text.as_deref(), Some("The edited text."));

    let raw_id = d.revisions[0].id.clone();
    store.restore_revision("a", &raw_id).unwrap();
    let d = store.detail("a").unwrap();
    assert_eq!(d.revisions.len(), 4);
    assert_eq!(d.revisions[3].kind, RevisionKind::Restore);
    assert_eq!(d.current_text.as_deref(), Some("the raw text"));
    assert_eq!(d.raw_text.as_deref(), Some("the raw text"));
}

#[test]
fn search_matches_raw_and_current_text_case_insensitively() {
    let store = Store::open_in_memory().unwrap();
    ready(&store, "a", 1, "remind me to call the dentist", "Remind me to call the dentist.");
    ready(&store, "b", 2, "quarterly budget review notes", "Quarterly budget review notes.");
    store.save_user_edit("b", "Quarterly finance review notes.").unwrap();

    let ids = |search: &str| -> Vec<String> {
        store
            .list(&ListQuery { search: Some(search.into()), ..Default::default() })
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect()
    };
    assert_eq!(ids("DENTIST"), ["a"]);
    assert_eq!(ids("budget"), ["b"], "raw wording stays searchable after edits");
    assert_eq!(ids("finance"), ["b"]);
    assert_eq!(ids("review notes"), ["b"]);
    assert_eq!(ids("dent"), ["a"], "substring match");
    assert!(ids("100%_").is_empty(), "LIKE wildcards are escaped");
    assert_eq!(ids("e"), ["b", "a"], "short terms still work (newest first)");
}

#[test]
fn views_and_pagination() {
    let store = Store::open_in_memory().unwrap();
    for i in 0..5 {
        ready(&store, &format!("d{i}"), i, "words here", "Words here.");
    }
    store.set_starred("d1", true).unwrap();
    store.move_to_trash("d2", 99).unwrap();
    store.record_failure("d3", "engine crashed", true).unwrap();

    let ids = |q: ListQuery| -> Vec<String> { store.list(&q).unwrap().into_iter().map(|s| s.id).collect() };
    assert_eq!(ids(ListQuery::default()), ["d4", "d3", "d1", "d0"]);
    assert_eq!(ids(ListQuery { view: ListView::Starred, ..Default::default() }), ["d1"]);
    assert_eq!(ids(ListQuery { view: ListView::Trash, ..Default::default() }), ["d2"]);
    assert_eq!(ids(ListQuery { view: ListView::NeedsAttention, ..Default::default() }), ["d3"]);

    let page1 = store.list(&ListQuery { limit: Some(2), ..Default::default() }).unwrap();
    let page2 = store
        .list(&ListQuery { limit: Some(2), before: Some(cursor_for(page1.last().unwrap())), ..Default::default() })
        .unwrap();
    let all: Vec<_> = page1.iter().chain(page2.iter()).map(|s| s.id.as_str()).collect();
    assert_eq!(all, ["d4", "d3", "d1", "d0"]);

    store.restore_from_trash("d2").unwrap();
    assert_eq!(ids(ListQuery::default()).len(), 5);
}

#[test]
fn failure_and_requeue() {
    let store = Store::open_in_memory().unwrap();
    store.create_dictation("a", CleanupMode::Clean, 1).unwrap();
    finalize(&store, "a");
    assert_eq!(store.record_failure("a", "boom", false).unwrap(), 1);
    assert_eq!(store.status("a").unwrap(), DictationStatus::Queued);
    assert_eq!(store.record_failure("a", "boom", true).unwrap(), 2);
    assert_eq!(store.status("a").unwrap(), DictationStatus::Failed);
    assert_eq!(store.requeue("a").unwrap(), DictationStatus::Queued);
    assert_eq!(store.pending_work().unwrap(), ["a"]);
    assert_eq!(store.summary("a").unwrap().last_error, None);
}

#[test]
fn data_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sotto.db");
    {
        let store = Store::open(&path).unwrap();
        ready(&store, "a", 1, "persist me", "Persist me.");
        store.set_setting("app", &serde_json::json!({"x": 1})).unwrap();
    }
    let store = Store::open(&path).unwrap();
    store.integrity_check().unwrap();
    assert_eq!(store.current_text("a").unwrap().as_deref(), Some("Persist me."));
    assert_eq!(store.get_setting::<serde_json::Value>("app").unwrap().unwrap()["x"], 1);
    let journal_mode: String = store.with_connection(|c| c.query_row("PRAGMA journal_mode", [], |r| r.get(0))).unwrap();
    assert_eq!(journal_mode, "wal");
    let sync: i64 = store.with_connection(|c| c.query_row("PRAGMA synchronous", [], |r| r.get(0))).unwrap();
    assert_eq!(sync, 2, "synchronous=FULL");
}

#[test]
fn no_speech_goes_straight_to_ready() {
    let store = Store::open_in_memory().unwrap();
    store.create_dictation("a", CleanupMode::Clean, 1).unwrap();
    finalize(&store, "a");
    store.save_raw("a", RawTranscript { no_speech: true, text: String::new(), ..raw("") }).unwrap();
    let s = store.summary("a").unwrap();
    assert_eq!(s.status, DictationStatus::Ready);
    assert!(s.flags.contains(&DictationFlag::NoSpeech));
    assert!(store.pending_work().unwrap().is_empty());
}
