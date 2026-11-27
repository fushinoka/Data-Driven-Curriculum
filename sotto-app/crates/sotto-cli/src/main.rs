//! `sotto-cli`: drive the Sotto engine without the desktop UI.
//!
//! Shares the desktop app's data directory (override with `--data` or
//! `SOTTO_DATA_DIR`), so anything dictated here shows up in the app's history.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sotto_api::{CleanupMode, CoreEvent, ListQuery, ModelState, ModelStatus, NoticeLevel};
use sotto_audio::capture::{list_input_devices, MicSource};
use sotto_audio::sources::WavFileSource;
use sotto_core::{default_data_dir, find_model, Core, Host, Paths};
use sotto_polish::{polish, PolishOptions};
use sotto_stt::whisper::WhisperEngine;
use sotto_stt::{SttEngine, SttRequest};

const USAGE: &str = "\
sotto-cli - local voice dictation engine

USAGE:
  sotto-cli paths                                  Show data, model and journal locations
  sotto-cli devices                                List microphones
  sotto-cli transcribe <file.wav> [--model P]      Transcribe a WAV (nothing is stored)
  sotto-cli dictate <file.wav> [--realtime]        Full pipeline from a WAV, stored in history
  sotto-cli record [--seconds N]                   Full pipeline from the microphone (default 5 s)
  sotto-cli list [--search TEXT] [--limit N]       Show history
  sotto-cli show <id>                              Raw + polished text, revisions and events
  sotto-cli recover                                Run crash recovery and finish pending work

OPTIONS:
  --data DIR      Data directory (default: the desktop app's, or $SOTTO_DATA_DIR)
  --model PATH    whisper.cpp model (default: best model in <data>/models, or $SOTTO_MODEL)
  --mode MODE     Cleanup mode: verbatim | clean | polished
";

struct Args {
    positional: Vec<String>,
    data: Option<PathBuf>,
    model: Option<String>,
    mode: Option<CleanupMode>,
    search: Option<String>,
    limit: u32,
    seconds: f64,
    realtime: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        positional: Vec::new(),
        data: None,
        model: None,
        mode: None,
        search: None,
        limit: 20,
        seconds: 5.0,
        realtime: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().ok_or(format!("{name} needs a value"));
        match a.as_str() {
            "--data" => args.data = Some(PathBuf::from(value("--data")?)),
            "--model" => args.model = Some(value("--model")?),
            "--mode" => {
                let v = value("--mode")?;
                args.mode = Some(CleanupMode::parse(&v).ok_or(format!("unknown mode {v}"))?);
            }
            "--search" => args.search = Some(value("--search")?),
            "--limit" => args.limit = value("--limit")?.parse().map_err(|_| "--limit must be a number")?,
            "--seconds" => args.seconds = value("--seconds")?.parse().map_err(|_| "--seconds must be a number")?,
            "--realtime" => args.realtime = true,
            "-h" | "--help" => args.positional.insert(0, "help".into()),
            other if other.starts_with("--") => return Err(format!("unknown option {other}")),
            other => args.positional.push(other.to_string()),
        }
    }
    Ok(args)
}

/// Prints core events as they happen.
struct PrintHost;

impl Host for PrintHost {
    fn emit(&self, event: CoreEvent) {
        match event {
            CoreEvent::DictationUpdated { status, .. } => eprintln!("  · {}", status.as_str()),
            CoreEvent::Notice { level, message } => {
                let tag = match level {
                    NoticeLevel::Error => "error",
                    NoticeLevel::Warning => "warning",
                    _ => "note",
                };
                eprintln!("  {tag}: {message}");
            }
            CoreEvent::Delivered { .. } => eprintln!("  · copied (clipboard is not used by the CLI)"),
            _ => {}
        }
    }
    fn write_clipboard(&self, _text: &str) -> Result<(), String> {
        Ok(())
    }
}

fn load_engine(paths: &Paths, explicit: Option<&str>) -> Result<(Arc<WhisperEngine>, PathBuf), String> {
    let path = find_model(&paths.models, explicit).ok_or_else(|| {
        format!(
            "No speech model found in {}.\nDownload one with:  node scripts/download-model.mjs base.en",
            paths.models.display()
        )
    })?;
    eprintln!("Loading model {} …", path.display());
    let t = Instant::now();
    let engine = WhisperEngine::load(&path).map_err(|e| e.to_string())?;
    eprintln!("  loaded in {:.1} s", t.elapsed().as_secs_f32());
    Ok((Arc::new(engine), path))
}

fn open_core(args: &Args, with_model: bool) -> Result<Core, String> {
    let paths = Paths::new(args.data.clone().unwrap_or_else(default_data_dir));
    let core = Core::open(paths.clone(), Arc::new(PrintHost)).map_err(|e| e.to_string())?;
    if let Some(mode) = args.mode {
        let mut s = core.settings();
        s.cleanup_mode = mode;
        core.update_settings(s).map_err(|e| e.to_string())?;
    }
    if with_model {
        let (engine, path) = load_engine(&paths, args.model.as_deref().or(core.settings().model_path.as_deref()))?;
        let status = ModelStatus {
            state: ModelState::Ready,
            name: Some(engine.model_id().to_string()),
            path: Some(path.display().to_string()),
            error: None,
            models_dir: paths.models.display().to_string(),
        };
        core.set_engine(Some(engine), status);
    }
    Ok(core)
}

fn print_detail(core: &Core, id: &str) -> Result<(), String> {
    let d = core.detail(id).map_err(|e| e.to_string())?;
    println!("id:        {}", d.dictation.id);
    println!("status:    {}", d.dictation.status.as_str());
    if let Some(ms) = d.dictation.duration_ms {
        println!("duration:  {:.1} s", ms as f64 / 1000.0);
    }
    if !d.dictation.flags.is_empty() {
        println!("flags:     {:?}", d.dictation.flags);
    }
    if let Some(e) = &d.dictation.last_error {
        println!("error:     {e}");
    }
    println!("\nORIGINAL (raw transcription, immutable):\n  {}", d.raw_text.as_deref().unwrap_or("—"));
    println!("\nCURRENT (copied to clipboard):\n  {}", d.current_text.as_deref().unwrap_or("—"));
    println!("\nREVISIONS:");
    for r in &d.revisions {
        let note = r.validator.as_ref().map(|v| format!(" — validator: {}", v.decision)).unwrap_or_default();
        println!("  {:<10} {}{}", r.kind_label(), r.engine.as_deref().unwrap_or(""), note);
    }
    Ok(())
}

trait KindLabel {
    fn kind_label(&self) -> &'static str;
}

impl KindLabel for sotto_api::Revision {
    fn kind_label(&self) -> &'static str {
        match self.kind {
            sotto_api::RevisionKind::Raw => "raw",
            sotto_api::RevisionKind::Polished => "polished",
            sotto_api::RevisionKind::UserEdit => "edit",
            sotto_api::RevisionKind::Restore => "restore",
        }
    }
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let cmd = args.positional.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "help" => print!("{USAGE}"),
        "paths" => {
            let paths = Paths::new(args.data.clone().unwrap_or_else(default_data_dir));
            println!("data:     {}", paths.root.display());
            println!("database: {}", paths.db.display());
            println!("audio:    {}", paths.audio.display());
            println!("journals: {}", paths.journals.display());
            println!("models:   {}", paths.models.display());
            match find_model(&paths.models, args.model.as_deref()) {
                Some(m) => println!("model:    {}", m.display()),
                None => println!("model:    (none) - run: node scripts/download-model.mjs base.en"),
            }
        }
        "devices" => {
            let devices = list_input_devices();
            if devices.is_empty() {
                println!("No input devices found.");
            }
            for d in devices {
                println!("{} {}", if d.is_default { "*" } else { " " }, d.name);
            }
        }
        "transcribe" => {
            let file = args.positional.get(1).ok_or("transcribe needs a WAV file")?;
            let paths = Paths::new(args.data.clone().unwrap_or_else(default_data_dir));
            let (engine, _) = load_engine(&paths, args.model.as_deref())?;
            let audio = sotto_audio::wav::read_wav_mono_16k(file.as_ref()).map_err(|e| e.to_string())?;
            let t = Instant::now();
            let tr = engine
                .transcribe(&SttRequest { samples: &audio.samples, language: None, initial_prompt: None })
                .map_err(|e| e.to_string())?;
            let secs = audio.samples.len() as f32 / 16_000.0;
            eprintln!("  {secs:.1} s of audio in {:.2} s", t.elapsed().as_secs_f32());
            let out = polish(&tr.text, &PolishOptions { mode: args.mode.unwrap_or_default(), ..Default::default() });
            println!("raw:      {}", tr.text);
            println!("polished: {}", out.text);
            println!("language: {}", tr.language.unwrap_or_default());
            println!("validator: {}", out.report.decision);
        }
        "dictate" => {
            let file = args.positional.get(1).ok_or("dictate needs a WAV file")?;
            let core = open_core(&args, true)?;
            core.recover().map_err(|e| e.to_string())?;
            core.wait_idle(Duration::from_secs(600));
            let source = WavFileSource::new(file, args.realtime);
            let finished = source.finished();
            eprintln!("Recording from {file}{} …", if args.realtime { " (real time)" } else { "" });
            let id = core.start(Box::new(source)).map_err(|e| e.to_string())?;
            while !finished.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(20));
            }
            std::thread::sleep(Duration::from_millis(60));
            let t = Instant::now();
            core.stop().map_err(|e| e.to_string())?;
            core.wait_idle(Duration::from_secs(600));
            eprintln!("  processed {:.2} s after stop\n", t.elapsed().as_secs_f32());
            print_detail(&core, &id)?;
        }
        "record" => {
            let core = open_core(&args, true)?;
            eprintln!("Recording {:.0} s from the default microphone - speak now …", args.seconds);
            let id = core.start(Box::new(MicSource::new(core.settings().input_device))).map_err(|e| e.to_string())?;
            std::thread::sleep(Duration::from_secs_f64(args.seconds));
            core.stop().map_err(|e| e.to_string())?;
            core.wait_idle(Duration::from_secs(600));
            print_detail(&core, &id)?;
        }
        "list" => {
            let core = open_core(&args, false)?;
            let items = core
                .list(&ListQuery { search: args.search.clone(), limit: Some(args.limit), ..Default::default() })
                .map_err(|e| e.to_string())?;
            if items.is_empty() {
                println!("No dictations yet.");
            }
            for s in items {
                println!("{}  {:<12} {}", s.id, s.status.as_str(), s.preview);
            }
        }
        "show" => {
            let id = args.positional.get(1).ok_or("show needs an id")?;
            let core = open_core(&args, false)?;
            print_detail(&core, id)?;
        }
        "recover" => {
            let core = open_core(&args, true)?;
            let report = core.recover().map_err(|e| e.to_string())?;
            core.wait_idle(Duration::from_secs(600));
            println!("{}", serde_json::json!({
                "recovered": report.recovered,
                "journalsCleaned": report.journals_cleaned,
                "failed": report.failed,
                "resumed": report.resumed,
            }));
        }
        other => return Err(format!("unknown command '{other}'\n\n{USAGE}")),
    }
    Ok(())
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_env("SOTTO_LOG"))
        .with_writer(std::io::stderr)
        .init();
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
