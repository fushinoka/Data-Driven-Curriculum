# ADR 0001 - Milestone 1 scope and deviations from the master prompt

- Status: accepted
- Date: 2026-11-26

## Context

The master prompt (§12) plans M0-M7. This first delivery covers M0 (foundation)
and the core of M1/M2: global shortcut → microphone → crash-safe journal →
local transcription → meaning-preserving cleanup → clipboard, with dual
raw/polished history storage and a web dashboard.

## Decisions

1. **Tauri 2 + Rust core + React SPA.** The web UI talks only to
   `@sotto/client`; transports exist for Tauri IPC and an in-browser mock. Core
   crates have no Tauri/UI dependencies, so they can be reused by future
   mobile shells (Tauri mobile or UniFFI).
2. **Crash-safe journal** (`sotto-audio::journal`): 250 ms checksummed frames,
   one `write()` per frame, `fdatasync` every second. The history row is
   committed *before* the microphone opens; the journal is deleted only after
   the finalized audio is committed. Verified by `tests/chaos.rs`, which
   SIGKILLs a recording/transcribing process and checks that every
   acknowledged frame is recovered and processing resumes exactly once.
3. **Append-only revisions.** `transcript_revisions` rejects UPDATE and
   DELETE via triggers; a unique index allows one raw revision per dictation.
4. **Validator before LLM.** The deterministic meaning-preservation validator
   (§2.5) is implemented and enforced now on the rule-based cleanup, so the
   local LLM pass can slot in later without changing the safety contract.
5. **State-derived work queue.** Pending work is derived from
   `dictations.status` (queued/transcribing/transcribed/polishing) instead of
   a separate `jobs` table. Each stage commits atomically and is idempotent,
   which gives the same durability with less machinery.
6. **Type sharing via ts-rs.** Rust types in `sotto-api` generate the
   TypeScript bindings (`pnpm bindings`).

## Deviations (scheduled for later milestones)

| Master prompt | This milestone | Planned |
|---|---|---|
| SQLCipher DB + AEAD-encrypted audio, keys in OS keychain (§8) | Plain SQLite (WAL, `synchronous=FULL`) and CRC-checked journal/WAV in the per-user app data folder | M5: encryption at rest, key hierarchy, recovery key |
| Opus archival audio | 16 kHz mono 16-bit WAV (~1.9 MB/min) | M5: Opus encode on finalize |
| Silero VAD | Conservative energy VAD (errs toward "speech present") | M3 |
| Local LLM cleanup (Polished grammar fixes) | Rule-based cleanup + validator; Polished == Clean for now | M3 |
| Inference in a supervised child process | In-process whisper.cpp; a native crash is still recoverable from the journal on relaunch | M2 follow-up |
| Backups, retention, app lock, audit log | Not yet | M5 |
| Auto-paste, Quick Recall palette, source-app capture | Not yet (tray "Copy last dictation" and history search cover retrieval) | M4 |
| Streaming segment transcription while speaking | Whole-clip transcription after stop | M2 follow-up |
| Browser companion mode (loopback server) | Web UI runs inside the desktop app; `pnpm dev:web` runs it in a browser with the demo client | M6 |

## Consequences

Data is durable but not yet encrypted at rest: it relies on OS account
permissions until M5. This is called out in the README.
