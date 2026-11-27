//! Durable dictation history.
//!
//! * SQLite in WAL mode with `synchronous=FULL`: a committed transaction
//!   survives app crashes and power loss.
//! * Every state change is one transaction that also appends to
//!   `dictation_events`, so the lifecycle is auditable.
//! * Transcript revisions are append-only (enforced by triggers). The raw
//!   transcription is written once and can always be recovered.

use std::path::Path;

use parking_lot::Mutex;
use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Transaction};
use serde::{de::DeserializeOwned, Serialize};
use sotto_api::{
    preview_of, AudioInfo, CleanupMode, DictationDetail, DictationEvent, DictationFlag, DictationStatus,
    DictationSummary, ListQuery, ListView, Revision, RevisionKind, ValidationReport,
};

const SCHEMA_V1: &str = include_str!("schema.sql");
const SCHEMA_VERSION: i64 = 1;
const PREVIEW_CHARS: usize = 280;
const MAX_PAGE: u32 = 500;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("dictation {0} not found")]
    NotFound(String),
    #[error("dictation {id} is '{actual}', expected one of: {expected}")]
    InvalidState { id: String, actual: String, expected: String },
    #[error("database integrity check failed: {0}")]
    Corrupt(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn new_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[derive(Debug, Clone)]
pub struct NewAudio {
    /// Path relative to the data directory.
    pub path: String,
    pub sample_rate: u32,
    pub duration_ms: i64,
    pub bytes: i64,
}

#[derive(Debug, Clone)]
pub struct FinalizeRecording {
    pub ended_at: i64,
    pub duration_ms: i64,
    pub audio: Option<NewAudio>,
    pub add_flags: Vec<DictationFlag>,
    /// `Queued` normally, `Cancelled` for a cancel, `Failed` when nothing was captured.
    pub next: DictationStatus,
    pub trash: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RawTranscript {
    pub text: String,
    pub segments_json: Option<String>,
    pub engine: String,
    pub model_id: String,
    pub language: Option<String>,
    pub no_speech: bool,
}

#[derive(Debug, Clone)]
pub struct PolishedText {
    pub text: String,
    pub engine: String,
    pub prompt_version: String,
    pub validator: ValidationReport,
    pub fallback: bool,
}

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::init(Connection::open(path)?)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        let _mode: String = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get(0))?;
        conn.execute_batch(
            "PRAGMA synchronous = FULL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version < 1 {
            let tx = conn.transaction()?;
            tx.execute_batch(SCHEMA_V1)?;
            tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))?;
            tx.commit()?;
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// `PRAGMA quick_check`; returns `Corrupt` on any problem.
    pub fn integrity_check(&self) -> Result<()> {
        let conn = self.conn.lock();
        let result: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if result == "ok" {
            Ok(())
        } else {
            Err(StoreError::Corrupt(result))
        }
    }

    fn with_tx<T>(&self, f: impl FnOnce(&Transaction) -> Result<T>) -> Result<T> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    }

    // ---------------------------------------------------------------- lifecycle

    /// Step 1 of a recording: the row exists before the microphone opens.
    pub fn create_dictation(&self, id: &str, mode: CleanupMode, started_at: i64) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "INSERT INTO dictations (id, status, mode, started_at, updated_at) VALUES (?1, 'recording', ?2, ?3, ?3)",
                params![id, mode.as_str(), started_at],
            )?;
            event(tx, id, "recording_started", None)
        })
    }

    /// Atomically attach the finalized audio and leave the `recording` state.
    pub fn finalize_recording(&self, id: &str, f: FinalizeRecording) -> Result<()> {
        self.with_tx(|tx| {
            expect_status(tx, id, &[DictationStatus::Recording])?;
            let bits = f.add_flags.iter().fold(0i64, |acc, fl| acc | fl.bit());
            tx.execute(
                "UPDATE dictations SET status = ?2, ended_at = ?3, duration_ms = ?4, flags = flags | ?5,
                        deleted_at = CASE WHEN ?6 THEN ?3 ELSE deleted_at END,
                        last_error = ?7, updated_at = ?3
                 WHERE id = ?1",
                params![id, f.next.as_str(), f.ended_at, f.duration_ms, bits, f.trash, f.error],
            )?;
            if let Some(a) = &f.audio {
                tx.execute(
                    "INSERT INTO audio_assets (id, dictation_id, path, codec, sample_rate, channels, duration_ms, bytes, created_at)
                     VALUES (?1, ?2, ?3, 'wav/pcm_s16le', ?4, 1, ?5, ?6, ?7)
                     ON CONFLICT(dictation_id) DO UPDATE SET path = excluded.path, duration_ms = excluded.duration_ms,
                                                           bytes = excluded.bytes",
                    params![new_id(), id, a.path, a.sample_rate, a.duration_ms, a.bytes, f.ended_at],
                )?;
            }
            let kind = match f.next {
                DictationStatus::Cancelled => "cancelled",
                DictationStatus::Failed => "recording_failed",
                _ => "recording_saved",
            };
            let detail = format!(
                "{} ms{}",
                f.duration_ms,
                if f.add_flags.contains(&DictationFlag::Recovered) { ", recovered after crash" } else { "" }
            );
            event(tx, id, kind, Some(&detail))
        })
    }

    /// Conditionally move between states. Returns false if the dictation was
    /// not in one of `from` (e.g. another worker already advanced it).
    pub fn begin_stage(&self, id: &str, from: &[DictationStatus], to: DictationStatus) -> Result<bool> {
        self.with_tx(|tx| {
            let current = status_of(tx, id)?;
            if !from.contains(&current) {
                return Ok(false);
            }
            if current != to {
                tx.execute(
                    "UPDATE dictations SET status = ?2, updated_at = ?3 WHERE id = ?1",
                    params![id, to.as_str(), now_ms()],
                )?;
            }
            Ok(true)
        })
    }

    /// Store the immutable raw transcription. Idempotent.
    pub fn save_raw(&self, id: &str, raw: RawTranscript) -> Result<String> {
        self.with_tx(|tx| {
            if let Some(existing) = raw_revision_id(tx, id)? {
                return Ok(existing);
            }
            expect_status(tx, id, &[DictationStatus::Queued, DictationStatus::Transcribing])?;
            let rev = new_id();
            let now = now_ms();
            tx.execute(
                "INSERT INTO transcript_revisions (id, dictation_id, kind, text, segments_json, engine, model_id, created_at)
                 VALUES (?1, ?2, 'raw', ?3, ?4, ?5, ?6, ?7)",
                params![rev, id, raw.text, raw.segments_json, raw.engine, raw.model_id, now],
            )?;
            let (status, flag) = if raw.no_speech {
                (DictationStatus::Ready, DictationFlag::NoSpeech.bit())
            } else {
                (DictationStatus::Transcribed, 0)
            };
            tx.execute(
                "UPDATE dictations SET raw_revision_id = ?2, current_revision_id = ?2, status = ?3, language = ?4,
                        flags = flags | ?5, attempts = 0, last_error = NULL, updated_at = ?6
                 WHERE id = ?1",
                params![id, rev, status.as_str(), raw.language, flag, now],
            )?;
            refresh_search(tx, id)?;
            let detail = if raw.no_speech { "no speech detected".to_string() } else { raw.model_id.clone() };
            event(tx, id, "transcribed", Some(&detail))?;
            Ok(rev)
        })
    }

    /// Store the cleaned text as the new current revision. Idempotent.
    pub fn save_polished(&self, id: &str, p: PolishedText) -> Result<String> {
        self.with_tx(|tx| {
            let status = status_of(tx, id)?;
            if matches!(status, DictationStatus::Ready | DictationStatus::Delivered) {
                return current_revision_id(tx, id)?.ok_or_else(|| StoreError::NotFound(id.into()));
            }
            expect_status(tx, id, &[DictationStatus::Transcribed, DictationStatus::Polishing])?;
            let parent = raw_revision_id(tx, id)?;
            let rev = new_id();
            let now = now_ms();
            tx.execute(
                "INSERT INTO transcript_revisions (id, dictation_id, kind, parent_id, text, engine, prompt_version, validator_json, created_at)
                 VALUES (?1, ?2, 'polished', ?3, ?4, ?5, ?6, ?7, ?8)",
                params![rev, id, parent, p.text, p.engine, p.prompt_version, serde_json::to_string(&p.validator)?, now],
            )?;
            let flag = if p.fallback { DictationFlag::PolishFallback.bit() } else { 0 };
            tx.execute(
                "UPDATE dictations SET current_revision_id = ?2, status = 'ready', flags = flags | ?3,
                        attempts = 0, last_error = NULL, updated_at = ?4
                 WHERE id = ?1",
                params![id, rev, flag, now],
            )?;
            refresh_search(tx, id)?;
            event(tx, id, "polished", Some(&p.validator.decision))?;
            Ok(rev)
        })
    }

    pub fn save_user_edit(&self, id: &str, text: &str) -> Result<String> {
        self.with_tx(|tx| {
            let current = current_revision_id(tx, id)?;
            if let Some(cur) = &current {
                let cur_text: String =
                    tx.query_row("SELECT text FROM transcript_revisions WHERE id = ?1", [cur], |r| r.get(0))?;
                if cur_text == text {
                    return Ok(cur.clone());
                }
            }
            let rev = new_id();
            let now = now_ms();
            tx.execute(
                "INSERT INTO transcript_revisions (id, dictation_id, kind, parent_id, text, engine, created_at)
                 VALUES (?1, ?2, 'user_edit', ?3, ?4, 'user', ?5)",
                params![rev, id, current, text, now],
            )?;
            tx.execute(
                "UPDATE dictations SET current_revision_id = ?2, flags = flags | ?3, updated_at = ?4 WHERE id = ?1",
                params![id, rev, DictationFlag::Edited.bit(), now],
            )?;
            refresh_search(tx, id)?;
            event(tx, id, "edited", None)?;
            Ok(rev)
        })
    }

    /// Make an earlier revision current again by appending a `restore` copy.
    pub fn restore_revision(&self, id: &str, revision_id: &str) -> Result<String> {
        self.with_tx(|tx| {
            let text: Option<String> = tx
                .query_row(
                    "SELECT text FROM transcript_revisions WHERE id = ?1 AND dictation_id = ?2",
                    params![revision_id, id],
                    |r| r.get(0),
                )
                .optional()?;
            let text = text.ok_or_else(|| StoreError::NotFound(format!("revision {revision_id}")))?;
            let rev = new_id();
            let now = now_ms();
            tx.execute(
                "INSERT INTO transcript_revisions (id, dictation_id, kind, parent_id, text, engine, created_at)
                 VALUES (?1, ?2, 'restore', ?3, ?4, 'user', ?5)",
                params![rev, id, revision_id, text, now],
            )?;
            tx.execute(
                "UPDATE dictations SET current_revision_id = ?2, updated_at = ?3 WHERE id = ?1",
                params![id, rev, now],
            )?;
            refresh_search(tx, id)?;
            event(tx, id, "restored", Some(revision_id))?;
            Ok(rev)
        })
    }

    /// Auto-copy succeeded: `ready` → `delivered`.
    pub fn mark_delivered(&self, id: &str, at: i64) -> Result<()> {
        self.with_tx(|tx| {
            tx.execute(
                "UPDATE dictations SET status = 'delivered', copied_at = ?2, updated_at = ?2 WHERE id = ?1 AND status = 'ready'",
                params![id, at],
            )?;
            event(tx, id, "copied", Some("automatic"))
        })
    }

    pub fn record_copy(&self, id: &str, at: i64, variant: &str) -> Result<()> {
        self.with_tx(|tx| {
            exists_or_err(tx, id)?;
            tx.execute("UPDATE dictations SET copied_at = ?2, updated_at = ?2 WHERE id = ?1", params![id, at])?;
            event(tx, id, "copied", Some(variant))
        })
    }

    /// Record a processing error. Returns the attempt count. `permanent`
    /// moves the dictation to `failed` (audio and any text are kept).
    pub fn record_failure(&self, id: &str, error: &str, permanent: bool) -> Result<i64> {
        self.with_tx(|tx| {
            exists_or_err(tx, id)?;
            tx.execute(
                "UPDATE dictations SET attempts = attempts + 1, last_error = ?2,
                        status = CASE WHEN ?3 THEN 'failed' ELSE status END, updated_at = ?4
                 WHERE id = ?1",
                params![id, error, permanent, now_ms()],
            )?;
            event(tx, id, if permanent { "failed" } else { "error" }, Some(error))?;
            Ok(tx.query_row("SELECT attempts FROM dictations WHERE id = ?1", [id], |r| r.get(0))?)
        })
    }

    /// Note why processing is waiting (e.g. no model installed) without failing it.
    pub fn set_waiting_reason(&self, id: &str, reason: Option<&str>) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "UPDATE dictations SET last_error = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, reason, now_ms()],
        )?;
        Ok(())
    }

    /// Retry a failed dictation from the earliest unfinished stage.
    pub fn requeue(&self, id: &str) -> Result<DictationStatus> {
        self.with_tx(|tx| {
            let status = status_of(tx, id)?;
            let next = match status {
                DictationStatus::Failed => {
                    if raw_revision_id(tx, id)?.is_some() {
                        DictationStatus::Transcribed
                    } else {
                        let has_audio: bool = tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM audio_assets WHERE dictation_id = ?1)",
                            [id],
                            |r| r.get(0),
                        )?;
                        if !has_audio {
                            return Err(StoreError::InvalidState {
                                id: id.into(),
                                actual: "failed without audio".into(),
                                expected: "a dictation with recorded audio".into(),
                            });
                        }
                        DictationStatus::Queued
                    }
                }
                s if s.needs_processing() => s,
                other => {
                    return Err(StoreError::InvalidState {
                        id: id.into(),
                        actual: other.as_str().into(),
                        expected: "failed or pending".into(),
                    })
                }
            };
            tx.execute(
                "UPDATE dictations SET status = ?2, attempts = 0, last_error = NULL, updated_at = ?3 WHERE id = ?1",
                params![id, next.as_str(), now_ms()],
            )?;
            event(tx, id, "retry", None)?;
            Ok(next)
        })
    }

    pub fn set_starred(&self, id: &str, starred: bool) -> Result<()> {
        self.with_tx(|tx| {
            exists_or_err(tx, id)?;
            tx.execute("UPDATE dictations SET starred = ?2, updated_at = ?3 WHERE id = ?1", params![id, starred, now_ms()])?;
            Ok(())
        })
    }

    pub fn move_to_trash(&self, id: &str, at: i64) -> Result<()> {
        self.with_tx(|tx| {
            exists_or_err(tx, id)?;
            tx.execute("UPDATE dictations SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1", params![id, at])?;
            event(tx, id, "trashed", None)
        })
    }

    pub fn restore_from_trash(&self, id: &str) -> Result<()> {
        self.with_tx(|tx| {
            exists_or_err(tx, id)?;
            tx.execute("UPDATE dictations SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1", params![id, now_ms()])?;
            event(tx, id, "restored_from_trash", None)
        })
    }

    pub fn add_event(&self, id: &str, kind: &str, detail: Option<&str>) -> Result<()> {
        self.with_tx(|tx| event(tx, id, kind, detail))
    }

    // ------------------------------------------------------------------ queries

    pub fn exists(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        Ok(conn.query_row("SELECT EXISTS(SELECT 1 FROM dictations WHERE id = ?1)", [id], |r| r.get(0))?)
    }

    pub fn attempts(&self, id: &str) -> Result<i64> {
        let conn = self.conn.lock();
        conn.query_row("SELECT attempts FROM dictations WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .ok_or_else(|| StoreError::NotFound(id.into()))
    }

    pub fn status(&self, id: &str) -> Result<DictationStatus> {
        let conn = self.conn.lock();
        status_of(&conn, id)
    }

    pub fn ids_with_status(&self, status: DictationStatus) -> Result<Vec<String>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare("SELECT id FROM dictations WHERE status = ?1 ORDER BY started_at")?;
        let ids = stmt.query_map([status.as_str()], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    /// Dictations that still need transcription or cleanup, oldest first.
    pub fn pending_work(&self) -> Result<Vec<String>> {
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(
            "SELECT id FROM dictations
             WHERE status IN ('queued', 'transcribing', 'transcribed', 'polishing') AND deleted_at IS NULL
             ORDER BY started_at",
        )?;
        let ids = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    pub fn audio_path(&self, id: &str) -> Result<Option<String>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row("SELECT path FROM audio_assets WHERE dictation_id = ?1", [id], |r| r.get(0))
            .optional()?)
    }

    pub fn raw_text(&self, id: &str) -> Result<Option<String>> {
        self.revision_text(id, "raw_revision_id")
    }

    pub fn current_text(&self, id: &str) -> Result<Option<String>> {
        self.revision_text(id, "current_revision_id")
    }

    fn revision_text(&self, id: &str, column: &str) -> Result<Option<String>> {
        let conn = self.conn.lock();
        let sql = format!(
            "SELECT r.text FROM dictations d JOIN transcript_revisions r ON r.id = d.{column} WHERE d.id = ?1"
        );
        Ok(conn.query_row(&sql, [id], |r| r.get(0)).optional()?)
    }

    /// Most recent non-deleted dictation that has text.
    pub fn latest_with_text(&self) -> Result<Option<String>> {
        let conn = self.conn.lock();
        Ok(conn
            .query_row(
                "SELECT d.id FROM dictations d JOIN transcript_revisions r ON r.id = d.current_revision_id
                 WHERE d.deleted_at IS NULL AND length(trim(r.text)) > 0
                 ORDER BY d.started_at DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn summary(&self, id: &str) -> Result<DictationSummary> {
        let conn = self.conn.lock();
        summary_of(&conn, id)
    }

    pub fn detail(&self, id: &str) -> Result<DictationDetail> {
        let conn = self.conn.lock();
        let dictation = summary_of(&conn, id)?;
        let (raw_id, current_id): (Option<String>, Option<String>) = conn.query_row(
            "SELECT raw_revision_id, current_revision_id FROM dictations WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let mut stmt = conn.prepare(
            "SELECT id, kind, parent_id, text, engine, model_id, prompt_version, validator_json, created_at
             FROM transcript_revisions WHERE dictation_id = ?1 ORDER BY rowid",
        )?;
        let revisions: Vec<Revision> = stmt
            .query_map([id], |r| {
                let validator: Option<String> = r.get(7)?;
                Ok(Revision {
                    id: r.get(0)?,
                    kind: RevisionKind::parse(&r.get::<_, String>(1)?).unwrap_or(RevisionKind::UserEdit),
                    parent_id: r.get(2)?,
                    text: r.get(3)?,
                    engine: r.get(4)?,
                    model_id: r.get(5)?,
                    prompt_version: r.get(6)?,
                    validator: validator.and_then(|v| serde_json::from_str(&v).ok()),
                    created_at: r.get(8)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let text_of = |rev: &Option<String>| {
            rev.as_ref().and_then(|rid| revisions.iter().find(|r| &r.id == rid).map(|r| r.text.clone()))
        };
        let raw_text = text_of(&raw_id);
        let current_text = text_of(&current_id);
        let audio = conn
            .query_row(
                "SELECT codec, sample_rate, channels, duration_ms, bytes FROM audio_assets WHERE dictation_id = ?1",
                [id],
                |r| {
                    Ok(AudioInfo {
                        codec: r.get(0)?,
                        sample_rate: r.get(1)?,
                        channels: r.get(2)?,
                        duration_ms: r.get(3)?,
                        bytes: r.get(4)?,
                    })
                },
            )
            .optional()?;
        let mut stmt = conn.prepare("SELECT at, kind, detail FROM dictation_events WHERE dictation_id = ?1 ORDER BY id")?;
        let events = stmt
            .query_map([id], |r| Ok(DictationEvent { at: r.get(0)?, kind: r.get(1)?, detail: r.get(2)? }))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(DictationDetail { dictation, raw_text, current_text, current_revision_id: current_id, revisions, audio, events })
    }

    pub fn list(&self, q: &ListQuery) -> Result<Vec<DictationSummary>> {
        let mut sql = format!("{SUMMARY_SELECT} WHERE ");
        let mut args: Vec<Value> = Vec::new();
        sql.push_str(match q.view {
            ListView::All => "d.deleted_at IS NULL",
            ListView::Starred => "d.deleted_at IS NULL AND d.starred = 1",
            ListView::NeedsAttention => {
                "d.deleted_at IS NULL AND (d.status = 'failed' OR d.last_error IS NOT NULL
                  OR ((d.flags & 1) != 0 AND d.copied_at IS NULL))"
            }
            ListView::Trash => "d.deleted_at IS NOT NULL",
        });
        if let Some(search) = q.search.as_deref() {
            for term in search.split_whitespace().take(8) {
                sql.push_str(" AND d.rowid IN (SELECT rowid FROM search_index WHERE body LIKE ? ESCAPE '\\')");
                args.push(Value::Text(format!("%{}%", escape_like(term))));
            }
        }
        if let Some((at, id)) = q.before.as_deref().and_then(parse_cursor) {
            sql.push_str(" AND (d.started_at < ? OR (d.started_at = ? AND d.id < ?))");
            args.extend([Value::Integer(at), Value::Integer(at), Value::Text(id)]);
        }
        sql.push_str(" ORDER BY d.started_at DESC, d.id DESC LIMIT ?");
        args.push(Value::Integer(q.limit.unwrap_or(100).clamp(1, MAX_PAGE) as i64));
        let conn = self.conn.lock();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(args), summary_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn count_pending(&self) -> Result<u32> {
        let conn = self.conn.lock();
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM dictations WHERE status IN ('queued','transcribing','transcribed','polishing') AND deleted_at IS NULL",
            [],
            |r| r.get(0),
        )?)
    }

    // ----------------------------------------------------------------- settings

    pub fn get_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let conn = self.conn.lock();
        let raw: Option<String> =
            conn.query_row("SELECT value_json FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?;
        Ok(match raw {
            Some(v) => Some(serde_json::from_str(&v)?),
            None => None,
        })
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let json = serde_json::to_string(value)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO settings (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, json, now_ms()],
        )?;
        Ok(())
    }

    /// Escape hatch for tests and diagnostics.
    pub fn with_connection<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let conn = self.conn.lock();
        Ok(f(&conn)?)
    }
}

pub fn cursor_for(summary: &DictationSummary) -> String {
    format!("{}:{}", summary.started_at, summary.id)
}

fn parse_cursor(c: &str) -> Option<(i64, String)> {
    let (at, id) = c.split_once(':')?;
    Some((at.parse().ok()?, id.to_string()))
}

fn escape_like(term: &str) -> String {
    term.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

const SUMMARY_SELECT: &str = "SELECT d.id, d.status, d.mode, d.started_at, d.ended_at, d.duration_ms, d.language,
        d.flags, d.starred, d.copied_at, d.last_error, d.deleted_at, substr(r.text, 1, 600)
   FROM dictations d LEFT JOIN transcript_revisions r ON r.id = d.current_revision_id";

fn summary_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<DictationSummary> {
    let status: String = r.get(1)?;
    let mode: String = r.get(2)?;
    let text: Option<String> = r.get(12)?;
    Ok(DictationSummary {
        id: r.get(0)?,
        status: DictationStatus::parse(&status).unwrap_or(DictationStatus::Failed),
        mode: CleanupMode::parse(&mode).unwrap_or_default(),
        started_at: r.get(3)?,
        ended_at: r.get(4)?,
        duration_ms: r.get(5)?,
        language: r.get(6)?,
        flags: DictationFlag::from_bits(r.get(7)?),
        starred: r.get(8)?,
        copied_at: r.get(9)?,
        last_error: r.get(10)?,
        deleted_at: r.get(11)?,
        preview: text.map(|t| preview_of(&t, PREVIEW_CHARS)).unwrap_or_default(),
    })
}

fn summary_of(conn: &Connection, id: &str) -> Result<DictationSummary> {
    conn.query_row(&format!("{SUMMARY_SELECT} WHERE d.id = ?1"), [id], summary_from_row)
        .optional()?
        .ok_or_else(|| StoreError::NotFound(id.into()))
}

fn status_of(conn: &Connection, id: &str) -> Result<DictationStatus> {
    let s: Option<String> =
        conn.query_row("SELECT status FROM dictations WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    let s = s.ok_or_else(|| StoreError::NotFound(id.into()))?;
    Ok(DictationStatus::parse(&s).unwrap_or(DictationStatus::Failed))
}

fn expect_status(conn: &Connection, id: &str, allowed: &[DictationStatus]) -> Result<DictationStatus> {
    let s = status_of(conn, id)?;
    if allowed.contains(&s) {
        Ok(s)
    } else {
        Err(StoreError::InvalidState {
            id: id.into(),
            actual: s.as_str().into(),
            expected: allowed.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "),
        })
    }
}

fn exists_or_err(conn: &Connection, id: &str) -> Result<()> {
    status_of(conn, id).map(|_| ())
}

fn raw_revision_id(conn: &Connection, id: &str) -> Result<Option<String>> {
    exists_or_err(conn, id)?;
    Ok(conn.query_row("SELECT raw_revision_id FROM dictations WHERE id = ?1", [id], |r| r.get(0))?)
}

fn current_revision_id(conn: &Connection, id: &str) -> Result<Option<String>> {
    exists_or_err(conn, id)?;
    Ok(conn.query_row("SELECT current_revision_id FROM dictations WHERE id = ?1", [id], |r| r.get(0))?)
}

fn event(conn: &Connection, id: &str, kind: &str, detail: Option<&str>) -> Result<()> {
    conn.execute(
        "INSERT INTO dictation_events (dictation_id, kind, detail, at) VALUES (?1, ?2, ?3, ?4)",
        params![id, kind, detail, now_ms()],
    )?;
    Ok(())
}

fn refresh_search(conn: &Connection, id: &str) -> Result<()> {
    let (rowid, raw, current): (i64, Option<String>, Option<String>) = conn.query_row(
        "SELECT d.rowid, raw.text, cur.text FROM dictations d
           LEFT JOIN transcript_revisions raw ON raw.id = d.raw_revision_id
           LEFT JOIN transcript_revisions cur ON cur.id = d.current_revision_id
          WHERE d.id = ?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    conn.execute("DELETE FROM search_index WHERE rowid = ?1", [rowid])?;
    let mut body = raw.unwrap_or_default();
    if let Some(cur) = current {
        if cur != body {
            body.push('\n');
            body.push_str(&cur);
        }
    }
    conn.execute("INSERT INTO search_index (rowid, body) VALUES (?1, ?2)", params![rowid, body])?;
    Ok(())
}

#[cfg(test)]
mod tests;
