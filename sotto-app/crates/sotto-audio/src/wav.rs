//! WAV output (atomic, fsynced) and input (any PCM/float WAV → 16 kHz mono).

use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::Path;

use crate::{sync_dir, AudioError};

/// Write 16-bit mono PCM to `path` atomically: write a temp file, fsync it,
/// rename over the destination, fsync the directory. Returns the byte size.
pub fn write_wav_atomic(path: &Path, samples: &[i16], sample_rate: u32) -> Result<u64, AudioError> {
    let dir = path
        .parent()
        .ok_or_else(|| AudioError::Io(std::io::Error::other("audio path has no parent")))?;
    let tmp = path.with_extension("wav.tmp");
    {
        let file = OpenOptions::new().write(true).create(true).truncate(true).open(&tmp)?;
        let mut w = BufWriter::new(file);
        let data_len = (samples.len() * 2) as u32;
        let channels: u16 = 1;
        let bits: u16 = 16;
        let byte_rate = sample_rate * channels as u32 * bits as u32 / 8;
        w.write_all(b"RIFF")?;
        w.write_all(&(36 + data_len).to_le_bytes())?;
        w.write_all(b"WAVEfmt ")?;
        w.write_all(&16u32.to_le_bytes())?;
        w.write_all(&1u16.to_le_bytes())?; // PCM
        w.write_all(&channels.to_le_bytes())?;
        w.write_all(&sample_rate.to_le_bytes())?;
        w.write_all(&byte_rate.to_le_bytes())?;
        w.write_all(&(channels * bits / 8).to_le_bytes())?;
        w.write_all(&bits.to_le_bytes())?;
        w.write_all(b"data")?;
        w.write_all(&data_len.to_le_bytes())?;
        for s in samples {
            w.write_all(&s.to_le_bytes())?;
        }
        let file = w.into_inner().map_err(|e| AudioError::Io(e.into_error()))?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    sync_dir(dir)?;
    Ok(fs::metadata(path)?.len())
}

/// Decoded WAV, already converted to 16 kHz mono f32.
pub struct DecodedAudio {
    pub samples: Vec<f32>,
    pub source_rate: u32,
    pub source_channels: u16,
}

pub fn read_wav_mono_16k(path: &Path) -> Result<DecodedAudio, AudioError> {
    let mut reader = hound::WavReader::open(path)?;
    let spec = reader.spec();
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let max = (1i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 / max))
                .collect::<Result<_, _>>()?
        }
    };
    let samples = if spec.sample_rate == crate::TARGET_SAMPLE_RATE && spec.channels == 1 {
        interleaved
    } else {
        crate::resample::to_mono_16k(&interleaved, spec.sample_rate, spec.channels)
    };
    Ok(DecodedAudio { samples, source_rate: spec.sample_rate, source_channels: spec.channels })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_round_trips_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let samples: Vec<i16> = (0..16_000).map(|i| ((i % 200) * 100 - 10_000) as i16).collect();
        let bytes = write_wav_atomic(&path, &samples, 16_000).unwrap();
        assert_eq!(bytes, 44 + 32_000);
        assert!(!path.with_extension("wav.tmp").exists());
        let decoded = read_wav_mono_16k(&path).unwrap();
        assert_eq!(decoded.samples.len(), samples.len());
        assert!((decoded.samples[5] - crate::i16_to_f32(samples[5])).abs() < 1e-4);
    }

    #[test]
    fn rewrite_replaces_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        write_wav_atomic(&path, &[1; 100], 16_000).unwrap();
        write_wav_atomic(&path, &[2; 50], 16_000).unwrap();
        assert_eq!(read_wav_mono_16k(&path).unwrap().samples.len(), 50);
    }
}
