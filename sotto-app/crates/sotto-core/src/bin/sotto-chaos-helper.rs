//! Test helper for `tests/chaos.rs`: performs work until it is SIGKILLed.
//!
//! * `record <data-dir>`  - records a real-time tone; prints `ACK <ms>` after
//!   each journal frame write (everything ACKed must survive the kill).
//! * `process <data-dir>` - records 0.6 s, stops, and is killed while the
//!   (slow, fake) speech engine is transcribing.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use sotto_core::api::{CoreEvent, ModelState, ModelStatus};
use sotto_core::audio::sources::ToneSource;
use sotto_core::stt::FixedEngine;
use sotto_core::{Core, Host, Paths};

struct PrintHost;

impl Host for PrintHost {
    fn emit(&self, event: CoreEvent) {
        if let CoreEvent::Level { captured_ms, .. } = event {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "ACK {captured_ms}");
            let _ = out.flush();
        }
    }
    fn write_clipboard(&self, _text: &str) -> Result<(), String> {
        Ok(())
    }
}

fn say(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (mode, dir) = (args[1].as_str(), args[2].as_str());
    let core = Core::open(Paths::new(dir), Arc::new(PrintHost)).expect("open core");
    let source = || Box::new(ToneSource::new(330.0, 48_000, 2).realtime(true));
    match mode {
        "record" => {
            let id = core.start(source()).expect("start");
            say(&format!("STARTED {id}"));
        }
        "process" => {
            let engine = FixedEngine::new("chaos words")
                .with_delay(Duration::from_secs(5))
                .on_start(|| say("TRANSCRIBING"));
            let status = ModelStatus {
                state: ModelState::Ready,
                path: None,
                name: None,
                error: None,
                models_dir: String::new(),
            };
            core.set_engine(Some(Arc::new(engine)), status);
            let id = core.start(source()).expect("start");
            std::thread::sleep(Duration::from_millis(600));
            core.stop().expect("stop");
            say(&format!("STOPPED {id}"));
        }
        other => panic!("unknown mode {other}"),
    }
    loop {
        std::thread::sleep(Duration::from_secs(60));
    }
}
