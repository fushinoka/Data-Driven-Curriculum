//! Streaming conversion of arbitrary device audio to 16 kHz mono f32.
//!
//! Downsampling applies a windowed-sinc low-pass (Blackman, 63 taps) at the
//! input rate before linear interpolation, which keeps aliasing well below
//! what affects speech recognition, without a heavyweight dependency.

const TAPS: usize = 63;

pub struct Resampler {
    in_rate: u32,
    out_rate: u32,
    step: f64,
    /// Position of the next output sample, measured from `prev`.
    t: f64,
    prev: Option<f32>,
    fir: Option<Vec<f32>>,
    history: Vec<f32>,
}

impl Resampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        let fir = (in_rate > out_rate).then(|| lowpass(0.45 * out_rate as f64 / in_rate as f64));
        Self {
            in_rate,
            out_rate,
            step: in_rate as f64 / out_rate as f64,
            t: 0.0,
            prev: None,
            fir,
            history: vec![0.0; TAPS - 1],
        }
    }

    pub fn in_rate(&self) -> u32 {
        self.in_rate
    }

    /// Feed interleaved samples with `channels` channels; appends mono output to `out`.
    pub fn process(&mut self, interleaved: &[f32], channels: u16, out: &mut Vec<f32>) {
        let channels = channels.max(1) as usize;
        for frame in interleaved.chunks(channels) {
            let mono = frame.iter().sum::<f32>() / frame.len() as f32;
            let x = self.filter(mono);
            if self.in_rate == self.out_rate {
                out.push(x);
                continue;
            }
            match self.prev {
                None => {
                    out.push(x);
                    self.t = self.step;
                }
                Some(prev) => {
                    while self.t <= 1.0 {
                        out.push(prev + (x - prev) * self.t as f32);
                        self.t += self.step;
                    }
                    self.t -= 1.0;
                }
            }
            self.prev = Some(x);
        }
    }

    fn filter(&mut self, x: f32) -> f32 {
        let Some(fir) = &self.fir else { return x };
        self.history.push(x);
        let start = self.history.len() - TAPS;
        let acc = self.history[start..]
            .iter()
            .zip(fir.iter())
            .map(|(a, b)| a * b)
            .sum();
        if self.history.len() > 4096 {
            self.history.drain(..self.history.len() - (TAPS - 1));
        }
        acc
    }
}

/// Windowed-sinc low-pass; `cutoff` is normalized to the sample rate (0..0.5).
fn lowpass(cutoff: f64) -> Vec<f32> {
    let m = (TAPS - 1) as f64;
    let mut taps: Vec<f64> = (0..TAPS)
        .map(|i| {
            let n = i as f64 - m / 2.0;
            let sinc = if n == 0.0 {
                2.0 * cutoff
            } else {
                (2.0 * std::f64::consts::PI * cutoff * n).sin() / (std::f64::consts::PI * n)
            };
            let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / m).cos()
                + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / m).cos();
            sinc * w
        })
        .collect();
    let sum: f64 = taps.iter().sum();
    taps.iter_mut().for_each(|t| *t /= sum);
    taps.into_iter().map(|t| t as f32).collect()
}

/// One-shot conversion helper.
pub fn to_mono_16k(interleaved: &[f32], sample_rate: u32, channels: u16) -> Vec<f32> {
    let mut r = Resampler::new(sample_rate, crate::TARGET_SAMPLE_RATE);
    let mut out = Vec::with_capacity(interleaved.len() * 16_000 / sample_rate.max(1) as usize + 16);
    r.process(interleaved, channels, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, secs: f32, channels: u16) -> Vec<f32> {
        let n = (rate as f32 * secs) as usize;
        let mut v = Vec::with_capacity(n * channels as usize);
        for i in 0..n {
            let s = (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * 0.5;
            for _ in 0..channels {
                v.push(s);
            }
        }
        v
    }

    #[test]
    fn output_length_matches_ratio() {
        for rate in [8_000, 16_000, 44_100, 48_000] {
            let out = to_mono_16k(&sine(440.0, rate, 1.0, 2), rate, 2);
            assert!((out.len() as i64 - 16_000).abs() <= 2, "rate {rate}: {}", out.len());
        }
    }

    #[test]
    fn streaming_equals_one_shot() {
        let input = sine(300.0, 48_000, 0.5, 1);
        let one = to_mono_16k(&input, 48_000, 1);
        let mut r = Resampler::new(48_000, 16_000);
        let mut streamed = Vec::new();
        for chunk in input.chunks(441) {
            r.process(chunk, 1, &mut streamed);
        }
        assert_eq!(one.len(), streamed.len());
        for (a, b) in one.iter().zip(streamed.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn speech_band_passes_and_alias_band_is_attenuated() {
        let pass = to_mono_16k(&sine(1_000.0, 48_000, 1.0, 1), 48_000, 1);
        let stop = to_mono_16k(&sine(14_000.0, 48_000, 1.0, 1), 48_000, 1);
        let p = crate::rms(&pass[200..]);
        let s = crate::rms(&stop[200..]);
        assert!(p > 0.3, "passband rms {p}");
        assert!(s < 0.01, "14 kHz must not alias into the output (rms {s})");
    }
}
