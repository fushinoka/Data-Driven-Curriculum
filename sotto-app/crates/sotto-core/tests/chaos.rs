//! Durability chaos suite (master prompt §10.2).
//!
//! Spawns a helper process, kills it abruptly (SIGKILL on Unix,
//! TerminateProcess on Windows) at a pseudo-random moment, then reopens the
//! data directory and asserts that nothing acknowledged was lost.
//!
//! Iterations: `SOTTO_CHAOS_ITERATIONS` (default 6; CI nightly uses 200+).

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use sotto_core::api::{DictationFlag, DictationStatus, ListQuery, ModelState, ModelStatus, RevisionKind};
use sotto_core::stt::FixedEngine;
use sotto_core::{Core, NullHost, Paths};

const HELPER: &str = env!("CARGO_BIN_EXE_sotto-chaos-helper");

fn iterations() -> u64 {
    std::env::var("SOTTO_CHAOS_ITERATIONS").ok().and_then(|v| v.parse().ok()).unwrap_or(6)
}

/// Deterministic pseudo-random delay per iteration (reproducible failures).
fn delay_ms(i: u64, min: u64, span: u64) -> u64 {
    // splitmix64
    let mut z = i.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    min + (z ^ (z >> 31)) % span
}

struct Child {
    child: std::process::Child,
    lines: mpsc::Receiver<String>,
    last_ack: Arc<AtomicI64>,
}

fn spawn(mode: &str, dir: &std::path::Path) -> Child {
    let mut child = Command::new(HELPER)
        .args([mode, dir.to_str().unwrap()])
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn helper");
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let last_ack = Arc::new(AtomicI64::new(0));
    let ack = last_ack.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(ms) = line.strip_prefix("ACK ") {
                ack.store(ms.parse().unwrap(), Ordering::SeqCst);
            } else {
                let _ = tx.send(line);
            }
        }
    });
    Child { child, lines: rx, last_ack }
}

fn wait_for(child: &Child, prefix: &str) -> String {
    loop {
        let line = child.lines.recv_timeout(Duration::from_secs(20)).expect("helper output");
        if line.starts_with(prefix) {
            return line;
        }
    }
}

fn reopen(dir: &std::path::Path) -> Core {
    let core = Core::open(Paths::new(dir), Arc::new(NullHost)).expect("reopen after crash");
    let status = ModelStatus { state: ModelState::Ready, path: None, name: None, error: None, models_dir: String::new() };
    core.set_engine(Some(Arc::new(FixedEngine::new("recovered words"))), status);
    core
}

#[test]
fn killed_while_recording_loses_nothing_acknowledged() {
    for i in 0..iterations() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = spawn("record", dir.path());
        let started = wait_for(&child, "STARTED ");
        let id = started.trim_start_matches("STARTED ").to_string();
        std::thread::sleep(Duration::from_millis(delay_ms(i, 300, 1_500)));
        child.child.kill().unwrap();
        child.child.wait().unwrap();
        // Let the reader thread drain the pipe so last_ack is final.
        std::thread::sleep(Duration::from_millis(50));
        let acked = child.last_ack.load(Ordering::SeqCst);

        let core = reopen(dir.path());
        core.store().integrity_check().unwrap();
        let report = core.recover().unwrap();
        assert!(core.wait_idle(Duration::from_secs(20)));

        let all = core.list(&ListQuery::default()).unwrap();
        assert_eq!(all.len(), 1, "iteration {i}: exactly one dictation");
        let d = core.detail(&id).unwrap();
        assert!(d.dictation.flags.contains(&DictationFlag::Recovered), "iteration {i}");
        if acked > 0 {
            assert_eq!(report.recovered, vec![id.clone()], "iteration {i}");
            let audio = d.audio.as_ref().expect("audio recovered");
            assert!(
                audio.duration_ms >= acked,
                "iteration {i}: recovered {} ms < acknowledged {acked} ms",
                audio.duration_ms
            );
            assert_eq!(d.dictation.status, DictationStatus::Ready, "iteration {i}: processed, not auto-copied");
            assert_eq!(d.raw_text.as_deref(), Some("recovered words"));
        }
        assert!(std::fs::read_dir(&core.paths().journals).unwrap().next().is_none(), "no journals left");
        eprintln!("iteration {i}: acked {acked} ms, recovered {:?} ms", d.audio.map(|a| a.duration_ms));
    }
}

#[test]
fn killed_while_transcribing_resumes_exactly_once() {
    for i in 0..iterations() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = spawn("process", dir.path());
        let id = wait_for(&child, "STOPPED ").trim_start_matches("STOPPED ").to_string();
        wait_for(&child, "TRANSCRIBING");
        std::thread::sleep(Duration::from_millis(delay_ms(i, 0, 500)));
        child.child.kill().unwrap();
        child.child.wait().unwrap();

        let core = reopen(dir.path());
        let report = core.recover().unwrap();
        assert_eq!(report.resumed, 1, "iteration {i}");
        assert!(core.wait_idle(Duration::from_secs(20)));
        let d = core.detail(&id).unwrap();
        assert_eq!(d.dictation.status, DictationStatus::Ready, "iteration {i}");
        let raws = d.revisions.iter().filter(|r| r.kind == RevisionKind::Raw).count();
        let polished = d.revisions.iter().filter(|r| r.kind == RevisionKind::Polished).count();
        assert_eq!((raws, polished), (1, 1), "iteration {i}: one raw + one polished revision");
        assert_eq!(d.raw_text.as_deref(), Some("recovered words"));
        assert!(d.audio.unwrap().duration_ms >= 500);
    }
}
