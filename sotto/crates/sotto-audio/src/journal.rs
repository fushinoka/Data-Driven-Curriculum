//! Crash-safe recording journal (master prompt §3.2).
//!
//! File layout (little endian):
//!
//! ```text
//! header (92 bytes):
//!   magic "SOTTOJR1" [8] | version u16 | sample_rate u32 | channels u16
//!   dictation id, UTF-8, zero padded [64] | created_at_ms i64 | crc32(previous bytes) u32
//! frame (20-byte header + payload), repeated:
//!   magic "FRM1" u32 | seq u64 | sample_count u32 | crc32(seq | sample_count | payload) u32
//!   payload: sample_count × i16 PCM
//! ```
//!
//! The reader accepts the longest valid prefix of frames and stops at the
//! first torn, out-of-sequence or corrupt frame, so a crash at any byte offset
//! yields every frame that was fully written before it.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::{sync_dir, AudioError};

pub const HEADER_MAGIC: &[u8; 8] = b"SOTTOJR1";
pub const FRAME_MAGIC: u32 = u32::from_le_bytes(*b"FRM1");
pub const VERSION: u16 = 1;
pub const ID_FIELD_LEN: usize = 64;
pub const HEADER_LEN: usize = 8 + 2 + 4 + 2 + ID_FIELD_LEN + 8 + 4;
pub const FRAME_HEADER_LEN: usize = 4 + 8 + 4 + 4;
/// Sanity bound: no single frame holds more than 10 s at 48 kHz.
const MAX_FRAME_SAMPLES: u32 = 480_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalHeader {
    pub dictation_id: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub created_at_ms: i64,
}

impl JournalHeader {
    fn encode(&self) -> Result<[u8; HEADER_LEN], AudioError> {
        let id = self.dictation_id.as_bytes();
        if id.len() > ID_FIELD_LEN || id.contains(&0) {
            return Err(AudioError::BadJournal("dictation id too long".into()));
        }
        let mut buf = [0u8; HEADER_LEN];
        let mut o = 0;
        buf[o..o + 8].copy_from_slice(HEADER_MAGIC);
        o += 8;
        buf[o..o + 2].copy_from_slice(&VERSION.to_le_bytes());
        o += 2;
        buf[o..o + 4].copy_from_slice(&self.sample_rate.to_le_bytes());
        o += 4;
        buf[o..o + 2].copy_from_slice(&self.channels.to_le_bytes());
        o += 2;
        buf[o..o + id.len()].copy_from_slice(id);
        o += ID_FIELD_LEN;
        buf[o..o + 8].copy_from_slice(&self.created_at_ms.to_le_bytes());
        o += 8;
        let crc = crc32fast::hash(&buf[..o]);
        buf[o..o + 4].copy_from_slice(&crc.to_le_bytes());
        Ok(buf)
    }

    fn decode(buf: &[u8]) -> Result<Self, AudioError> {
        if buf.len() < HEADER_LEN {
            return Err(AudioError::BadJournal("truncated header".into()));
        }
        if &buf[..8] != HEADER_MAGIC {
            return Err(AudioError::BadJournal("bad magic".into()));
        }
        let crc_stored = u32::from_le_bytes(buf[HEADER_LEN - 4..HEADER_LEN].try_into().unwrap());
        if crc32fast::hash(&buf[..HEADER_LEN - 4]) != crc_stored {
            return Err(AudioError::BadJournal("header checksum mismatch".into()));
        }
        let version = u16::from_le_bytes(buf[8..10].try_into().unwrap());
        if version != VERSION {
            return Err(AudioError::BadJournal(format!("unsupported version {version}")));
        }
        let sample_rate = u32::from_le_bytes(buf[10..14].try_into().unwrap());
        let channels = u16::from_le_bytes(buf[14..16].try_into().unwrap());
        let id_raw = &buf[16..16 + ID_FIELD_LEN];
        let id_len = id_raw.iter().position(|b| *b == 0).unwrap_or(ID_FIELD_LEN);
        let dictation_id = std::str::from_utf8(&id_raw[..id_len])
            .map_err(|_| AudioError::BadJournal("id is not UTF-8".into()))?
            .to_string();
        let o = 16 + ID_FIELD_LEN;
        let created_at_ms = i64::from_le_bytes(buf[o..o + 8].try_into().unwrap());
        Ok(Self { dictation_id, sample_rate, channels, created_at_ms })
    }
}

/// Appends checksummed PCM frames to a journal file.
pub struct JournalWriter {
    file: File,
    path: PathBuf,
    next_seq: u64,
    samples_written: u64,
    sample_rate: u32,
    last_sync: Instant,
    dirty: bool,
}

impl JournalWriter {
    /// Create a new journal. The header and the directory entry are fsynced
    /// before this returns, so the journal is discoverable after any crash.
    pub fn create(path: &Path, header: &JournalHeader) -> Result<Self, AudioError> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(&header.encode()?)?;
        file.sync_all()?;
        if let Some(dir) = path.parent() {
            sync_dir(dir)?;
        }
        Ok(Self {
            file,
            path: path.to_path_buf(),
            next_seq: 0,
            samples_written: 0,
            sample_rate: header.sample_rate,
            last_sync: Instant::now(),
            dirty: false,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn samples_written(&self) -> u64 {
        self.samples_written
    }

    pub fn duration_ms(&self) -> i64 {
        (self.samples_written as i64 * 1000) / self.sample_rate.max(1) as i64
    }

    /// Write one frame with a single `write_all` so it reaches the OS page
    /// cache (and survives a process crash) before this returns.
    pub fn append(&mut self, samples: &[i16]) -> Result<(), AudioError> {
        if samples.is_empty() {
            return Ok(());
        }
        let count = samples.len() as u32;
        let mut frame = Vec::with_capacity(FRAME_HEADER_LEN + samples.len() * 2);
        frame.extend_from_slice(&FRAME_MAGIC.to_le_bytes());
        frame.extend_from_slice(&self.next_seq.to_le_bytes());
        frame.extend_from_slice(&count.to_le_bytes());
        frame.extend_from_slice(&[0u8; 4]); // crc placeholder
        for s in samples {
            frame.extend_from_slice(&s.to_le_bytes());
        }
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&frame[4..16]);
        hasher.update(&frame[FRAME_HEADER_LEN..]);
        let crc = hasher.finalize();
        frame[16..20].copy_from_slice(&crc.to_le_bytes());
        self.file.write_all(&frame)?;
        self.next_seq += 1;
        self.samples_written += count as u64;
        self.dirty = true;
        Ok(())
    }

    /// `fdatasync` if `interval` has elapsed since the last sync.
    pub fn maybe_sync(&mut self, interval: Duration) -> Result<(), AudioError> {
        if self.dirty && self.last_sync.elapsed() >= interval {
            self.sync()?;
        }
        Ok(())
    }

    pub fn sync(&mut self) -> Result<(), AudioError> {
        self.file.sync_data()?;
        self.last_sync = Instant::now();
        self.dirty = false;
        Ok(())
    }
}

/// Everything that could be recovered from a journal.
#[derive(Debug, Clone)]
pub struct RecoveredJournal {
    pub header: JournalHeader,
    pub samples: Vec<i16>,
    pub frames: u64,
    pub valid_bytes: u64,
    pub total_bytes: u64,
}

impl RecoveredJournal {
    /// True when trailing bytes were discarded (torn or corrupt frame).
    pub fn truncated(&self) -> bool {
        self.valid_bytes < self.total_bytes
    }

    pub fn duration_ms(&self) -> i64 {
        (self.samples.len() as i64 * 1000) / self.header.sample_rate.max(1) as i64
    }
}

/// Read the longest valid prefix of a journal.
pub fn read_journal(path: &Path) -> Result<RecoveredJournal, AudioError> {
    let mut buf = Vec::new();
    File::open(path)?.read_to_end(&mut buf)?;
    parse_journal(&buf)
}

pub fn parse_journal(buf: &[u8]) -> Result<RecoveredJournal, AudioError> {
    let header = JournalHeader::decode(buf)?;
    let mut samples = Vec::new();
    let mut offset = HEADER_LEN;
    let mut expected_seq = 0u64;
    loop {
        let rest = &buf[offset..];
        if rest.len() < FRAME_HEADER_LEN {
            break;
        }
        let magic = u32::from_le_bytes(rest[0..4].try_into().unwrap());
        let seq = u64::from_le_bytes(rest[4..12].try_into().unwrap());
        let count = u32::from_le_bytes(rest[12..16].try_into().unwrap());
        let crc = u32::from_le_bytes(rest[16..20].try_into().unwrap());
        if magic != FRAME_MAGIC || seq != expected_seq || count == 0 || count > MAX_FRAME_SAMPLES {
            break;
        }
        let payload_len = count as usize * 2;
        if rest.len() < FRAME_HEADER_LEN + payload_len {
            break; // torn write
        }
        let payload = &rest[FRAME_HEADER_LEN..FRAME_HEADER_LEN + payload_len];
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&rest[4..16]);
        hasher.update(payload);
        if hasher.finalize() != crc {
            break;
        }
        samples.extend(
            payload
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]])),
        );
        offset += FRAME_HEADER_LEN + payload_len;
        expected_seq += 1;
    }
    Ok(RecoveredJournal {
        header,
        samples,
        frames: expected_seq,
        valid_bytes: offset as u64,
        total_bytes: buf.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> JournalHeader {
        JournalHeader {
            dictation_id: "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b".into(),
            sample_rate: 16_000,
            channels: 1,
            created_at_ms: 1_700_000_000_000,
        }
    }

    fn frames() -> Vec<Vec<i16>> {
        (0..5)
            .map(|f| (0..400).map(|i| ((f * 400 + i) % 3000) as i16 - 1500).collect())
            .collect()
    }

    fn write_journal(dir: &Path) -> (PathBuf, Vec<i16>) {
        let path = dir.join("j.sjr");
        let mut w = JournalWriter::create(&path, &header()).unwrap();
        let mut all = Vec::new();
        for f in frames() {
            w.append(&f).unwrap();
            all.extend(f);
        }
        w.sync().unwrap();
        (path, all)
    }

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let (path, all) = write_journal(dir.path());
        let rec = read_journal(&path).unwrap();
        assert_eq!(rec.header, header());
        assert_eq!(rec.samples, all);
        assert_eq!(rec.frames, 5);
        assert!(!rec.truncated());
    }

    /// Simulates a crash at every possible byte offset: the reader must never
    /// panic and must return exactly the frames fully written before the cut.
    #[test]
    fn truncation_at_every_offset_yields_complete_frames_only() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = write_journal(dir.path());
        let bytes = std::fs::read(&path).unwrap();
        let frame_len = FRAME_HEADER_LEN + 400 * 2;
        for cut in 0..=bytes.len() {
            let result = parse_journal(&bytes[..cut]);
            if cut < HEADER_LEN {
                assert!(result.is_err(), "cut {cut} should fail on header");
                continue;
            }
            let rec = result.unwrap();
            let complete = (cut - HEADER_LEN) / frame_len;
            assert_eq!(rec.frames as usize, complete, "cut at {cut}");
            assert_eq!(rec.samples.len(), complete * 400);
        }
    }

    #[test]
    fn corrupt_frame_stops_recovery_at_previous_frame() {
        let dir = tempfile::tempdir().unwrap();
        let (path, all) = write_journal(dir.path());
        let mut bytes = std::fs::read(&path).unwrap();
        let frame_len = FRAME_HEADER_LEN + 400 * 2;
        // Flip one payload byte inside the 3rd frame.
        let pos = HEADER_LEN + 2 * frame_len + FRAME_HEADER_LEN + 10;
        bytes[pos] ^= 0xFF;
        let rec = parse_journal(&bytes).unwrap();
        assert_eq!(rec.frames, 2);
        assert_eq!(rec.samples, all[..800]);
        assert!(rec.truncated());
    }

    #[test]
    fn corrupt_header_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = write_journal(dir.path());
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[20] ^= 0x01;
        assert!(matches!(parse_journal(&bytes), Err(AudioError::BadJournal(_))));
    }

    #[test]
    fn create_refuses_to_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = write_journal(dir.path());
        assert!(JournalWriter::create(&path, &header()).is_err());
    }
}
