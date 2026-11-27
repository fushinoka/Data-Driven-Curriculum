-- Sotto schema v1. Applied once; later versions add numbered migrations.

CREATE TABLE dictations (
  id                  TEXT PRIMARY KEY,          -- UUIDv7
  status              TEXT NOT NULL,
  mode                TEXT NOT NULL,
  started_at          INTEGER NOT NULL,          -- unix ms
  ended_at            INTEGER,
  duration_ms         INTEGER,
  language            TEXT,
  raw_revision_id     TEXT,
  current_revision_id TEXT,
  flags               INTEGER NOT NULL DEFAULT 0,
  starred             INTEGER NOT NULL DEFAULT 0,
  attempts            INTEGER NOT NULL DEFAULT 0,
  copied_at           INTEGER,
  last_error          TEXT,
  deleted_at          INTEGER,
  updated_at          INTEGER NOT NULL
);
CREATE INDEX dictations_started ON dictations(started_at DESC, id DESC);
CREATE INDEX dictations_status ON dictations(status);

CREATE TABLE transcript_revisions (
  id             TEXT PRIMARY KEY,
  dictation_id   TEXT NOT NULL REFERENCES dictations(id),
  kind           TEXT NOT NULL CHECK (kind IN ('raw', 'polished', 'user_edit', 'restore')),
  parent_id      TEXT REFERENCES transcript_revisions(id),
  text           TEXT NOT NULL,
  segments_json  TEXT,
  engine         TEXT,
  model_id       TEXT,
  prompt_version TEXT,
  validator_json TEXT,
  created_at     INTEGER NOT NULL
);
CREATE INDEX revisions_dictation ON transcript_revisions(dictation_id, created_at);
CREATE UNIQUE INDEX revisions_one_raw ON transcript_revisions(dictation_id) WHERE kind = 'raw';

-- The original wording must always be recoverable: revisions are append-only.
CREATE TRIGGER revisions_no_update BEFORE UPDATE ON transcript_revisions
BEGIN SELECT RAISE(ABORT, 'transcript revisions are immutable'); END;
-- Deletion is reserved for the explicit purge flow (a later migration).
CREATE TRIGGER revisions_no_delete BEFORE DELETE ON transcript_revisions
BEGIN SELECT RAISE(ABORT, 'transcript revisions cannot be deleted'); END;

CREATE TABLE audio_assets (
  id           TEXT PRIMARY KEY,
  dictation_id TEXT NOT NULL UNIQUE REFERENCES dictations(id),
  path         TEXT NOT NULL,                    -- relative to the data directory
  codec        TEXT NOT NULL,
  sample_rate  INTEGER NOT NULL,
  channels     INTEGER NOT NULL,
  duration_ms  INTEGER NOT NULL,
  bytes        INTEGER NOT NULL,
  created_at   INTEGER NOT NULL
);

CREATE TABLE dictation_events (
  id           INTEGER PRIMARY KEY,
  dictation_id TEXT NOT NULL,
  kind         TEXT NOT NULL,
  detail       TEXT,
  at           INTEGER NOT NULL
);
CREATE INDEX events_dictation ON dictation_events(dictation_id, id);

CREATE TABLE settings (
  key        TEXT PRIMARY KEY,
  value_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);

-- Substring search over raw + current text; rowid = dictations.rowid.
CREATE VIRTUAL TABLE search_index USING fts5(body, tokenize = 'trigram');
