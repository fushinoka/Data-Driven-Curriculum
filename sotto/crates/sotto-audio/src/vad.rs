//! Conservative energy-based voice activity detection.
//!
//! Used to trim leading/trailing silence and to avoid running speech
//! recognition on silence (Whisper hallucinates on silent input). It errs on
//! the side of "speech present": a false "no speech" would hide words.
//! Silero VAD replaces this in a later milestone.

const FRAME_MS: usize = 30;
const PAD_BEFORE_MS: usize = 250;
const PAD_AFTER_MS: usize = 400;
/// Below this (≈ -50 dBFS) a frame never counts as speech.
const ABS_FLOOR: f32 = 0.003;
const MIN_SPEECH_FRAMES: usize = 4;
/// Frames louder than this (≈ -34 dBFS) always count as speech.
const SPEECH_CAP: f32 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeechBounds {
    pub start: usize,
    pub end: usize,
}

/// Returns the sample range that contains speech, or `None` for silence.
pub fn speech_bounds(samples: &[f32], sample_rate: u32) -> Option<SpeechBounds> {
    let frame = (sample_rate as usize * FRAME_MS / 1000).max(1);
    let energies: Vec<f32> = samples.chunks(frame).map(crate::rms).collect();
    if energies.is_empty() {
        return None;
    }
    let mut sorted = energies.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let noise_floor = sorted[sorted.len() / 10];
    // Cap the adaptive threshold: with continuous speech (no pauses) the
    // "noise floor" *is* speech, and an uncapped threshold would discard it.
    let threshold = (noise_floor * 3.0).clamp(ABS_FLOOR, SPEECH_CAP);

    let speech: Vec<usize> = energies
        .iter()
        .enumerate()
        .filter(|(_, e)| **e > threshold)
        .map(|(i, _)| i)
        .collect();
    if speech.len() < MIN_SPEECH_FRAMES {
        return None;
    }
    let pad_before = sample_rate as usize * PAD_BEFORE_MS / 1000;
    let pad_after = sample_rate as usize * PAD_AFTER_MS / 1000;
    let start = (speech[0] * frame).saturating_sub(pad_before);
    let end = ((speech[speech.len() - 1] + 1) * frame + pad_after).min(samples.len());
    Some(SpeechBounds { start, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        (0..(16_000.0 * secs) as usize)
            .map(|i| (i as f32 * 0.2).sin() * amp)
            .collect()
    }

    #[test]
    fn silence_has_no_speech() {
        assert_eq!(speech_bounds(&vec![0.0; 32_000], 16_000), None);
        assert_eq!(speech_bounds(&tone(2.0, 0.001), 16_000), None);
        assert_eq!(speech_bounds(&[], 16_000), None);
    }

    #[test]
    fn trims_surrounding_silence_with_padding() {
        let mut s = vec![0.0; 16_000];
        s.extend(tone(1.0, 0.2));
        s.extend(vec![0.0; 16_000]);
        let b = speech_bounds(&s, 16_000).unwrap();
        assert!(b.start <= 16_000 && b.start >= 16_000 - 4_800, "{b:?}");
        assert!(b.end >= 32_000 && b.end <= 32_000 + 7_000, "{b:?}");
    }

    #[test]
    fn continuous_speech_is_kept_whole() {
        let s = tone(1.0, 0.1);
        let b = speech_bounds(&s, 16_000).unwrap();
        assert_eq!(b.start, 0);
        assert_eq!(b.end, s.len());
    }
}
