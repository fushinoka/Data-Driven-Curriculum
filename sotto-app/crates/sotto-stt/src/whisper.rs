//! Local speech recognition with whisper.cpp (via whisper-rs).

use std::path::Path;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::{assemble, Segment, SttEngine, SttError, SttRequest, Transcript};

pub struct WhisperEngine {
    ctx: WhisperContext,
    model_id: String,
    threads: i32,
}

impl WhisperEngine {
    pub fn load(model_path: &Path) -> Result<Self, SttError> {
        if !model_path.is_file() {
            return Err(SttError::Load(format!("model file not found: {}", model_path.display())));
        }
        // Route whisper.cpp/ggml logging through whisper-rs (silent unless a
        // logging backend feature is enabled) instead of spamming stderr.
        whisper_rs::install_logging_hooks();
        let ctx = WhisperContext::new_with_params(model_path, WhisperContextParameters::default())
            .map_err(|e| SttError::Load(e.to_string()))?;
        let model_id = model_path
            .file_stem()
            .map(|s| s.to_string_lossy().trim_start_matches("ggml-").to_string())
            .unwrap_or_else(|| "whisper".into());
        let threads = std::thread::available_parallelism().map(|n| n.get().min(8) as i32).unwrap_or(4);
        Ok(Self { ctx, model_id, threads })
    }
}

impl SttEngine for WhisperEngine {
    fn engine_id(&self) -> &str {
        "whisper.cpp"
    }

    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn transcribe(&self, req: &SttRequest<'_>) -> Result<Transcript, SttError> {
        // whisper.cpp needs at least ~1 s of input; pad short clips with silence.
        let mut padded;
        let samples = if req.samples.len() < 17_000 {
            padded = req.samples.to_vec();
            padded.resize(17_000, 0.0);
            &padded[..]
        } else {
            req.samples
        };

        let mut state = self.ctx.create_state().map_err(|e| SttError::Transcribe(e.to_string()))?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(self.threads);
        params.set_translate(false);
        // English-only models (`*.en`) cannot detect language; asking them to
        // yields a meaningless language id.
        let english_only = self.model_id.ends_with(".en");
        let language = if english_only { "en" } else { req.language.unwrap_or("auto") };
        params.set_language(Some(language));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_no_speech_thold(0.6);
        params.set_no_context(true);
        if let Some(prompt) = req.initial_prompt.filter(|p| !p.is_empty()) {
            params.set_initial_prompt(prompt);
        }

        state.full(params, samples).map_err(|e| SttError::Transcribe(e.to_string()))?;

        let mut segments = Vec::new();
        for seg in state.as_iter() {
            let text = seg.to_str_lossy().map_err(|e| SttError::Transcribe(e.to_string()))?.to_string();
            segments.push(Segment {
                start_ms: seg.start_timestamp() * 10,
                end_ms: seg.end_timestamp() * 10,
                text,
                no_speech_prob: seg.no_speech_probability(),
            });
        }
        let language = if english_only {
            Some("en".to_string())
        } else {
            whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_string)
        };
        let (text, segments) = assemble(segments);
        Ok(Transcript { text, language, segments })
    }
}
