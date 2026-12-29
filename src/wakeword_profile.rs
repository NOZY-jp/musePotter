//! Personal wake-word recordings, quality checks, and saved detection data.
//!
//! Accepted recordings are converted to short 16 kHz mono WAV buffers in
//! memory, used to build a Rustpotter reference, and then dropped. Only the
//! resulting detection data is written under the app config directory; the
//! original recordings are never saved.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::audio::meter_level;
use crate::settings::write_atomic;
use crate::wakeword::{WakeWordAsset, WakeWordError};

pub const MIN_REFERENCE_SAMPLES: usize = 3;
pub const MAX_REFERENCE_SAMPLES: usize = 8;
pub const REFERENCE_MFCC_SIZE: u16 = 16;
pub const RECORD_CLIP_MS: u64 = 1_600;
pub const MIN_CLIP_MS: u32 = 500;

pub const CUSTOM_FILE_NAME: &str = "custom-wakeword.rpw";
pub const DEFAULT_FILE_NAME: &str = "hey-muse.rpw";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingVerdict {
    Good,
    TooShort,
    TooQuiet,
    TooLoud,
    TooNoisy,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordingQuality {
    pub verdict: RecordingVerdict,
    pub rms: f32,
    pub peak: f32,
    /// Normalized 0..=1 level for the on-screen level meter.
    pub level: f32,
    pub active_ratio: f32,
    pub clipping_ratio: f32,
}

/// Evaluates one short recording using simple, explainable rules.
///
/// The check never keeps audio: it only derives levels and frame activity so
/// the UI can ask for another take when the recording is too quiet, clipped,
/// too short, or dominated by steady background noise.
pub fn assess_recording(samples: &[f32], sample_rate: u32) -> RecordingQuality {
    let rate = sample_rate.max(1) as f32;
    let duration_ms = (samples.len() as f32 * 1000.0 / rate) as u32;
    let mut peak = 0.0f32;
    let mut sum_squares = 0.0f64;
    let mut clipped = 0usize;
    for &sample in samples {
        let abs = sample.abs();
        peak = peak.max(abs);
        sum_squares += (sample as f64) * (sample as f64);
        if abs >= 0.98 {
            clipped += 1;
        }
    }
    let rms = if samples.is_empty() {
        0.0
    } else {
        (sum_squares / samples.len() as f64).sqrt() as f32
    };
    let clipping_ratio = if samples.is_empty() {
        0.0
    } else {
        clipped as f32 / samples.len() as f32
    };

    let frame_len = ((sample_rate.max(1) as usize) * 20 / 1000).max(16);
    let mut frame_levels: Vec<f32> = samples
        .chunks(frame_len)
        .map(|frame| {
            let sum = frame.iter().map(|sample| sample * sample).sum::<f32>();
            (sum / frame.len() as f32).sqrt()
        })
        .collect();
    let active_threshold = (rms * 0.25).max(0.0015);
    let active_ratio = if frame_levels.is_empty() {
        0.0
    } else {
        frame_levels
            .iter()
            .filter(|level| **level > active_threshold)
            .count() as f32
            / frame_levels.len() as f32
    };
    let (noise_floor, signal_level) = if frame_levels.is_empty() {
        (0.0, 0.0)
    } else {
        frame_levels.sort_by(|a, b| a.total_cmp(b));
        let low = frame_levels[frame_levels.len() / 5];
        let high = frame_levels[(frame_levels.len() * 95 / 100).min(frame_levels.len() - 1)];
        (low, high)
    };

    // Thresholds are calibrated for normal windows microphone levels: quiet
    // speech around -40 dBFS peak is accepted, while near-silence and steady
    // room noise are still rejected.
    let verdict = if samples.is_empty() || duration_ms < MIN_CLIP_MS {
        RecordingVerdict::TooShort
    } else if clipping_ratio > 0.05 || (peak >= 0.995 && clipping_ratio > 0.02) {
        RecordingVerdict::TooLoud
    } else if noise_floor > 0.004 && signal_level < noise_floor * 1.5 {
        // Steady background noise has nearly flat frame levels, while
        // continuous speech without pauses still modulates enough to pass.
        RecordingVerdict::TooNoisy
    } else if peak < 0.010 || rms < 0.0025 || active_ratio < 0.08 {
        RecordingVerdict::TooQuiet
    } else {
        RecordingVerdict::Good
    };

    RecordingQuality {
        verdict,
        rms,
        peak,
        level: meter_level(peak),
        active_ratio,
        clipping_ratio,
    }
}

pub fn resample_to_16k(samples: &[f32], sample_rate: u32) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    if sample_rate == 16_000 || sample_rate == 0 {
        return samples.to_vec();
    }
    let ratio = sample_rate as f64 / 16_000.0;
    let out_len = ((samples.len() as f64) / ratio).round().max(1.0) as usize;
    let mut out = Vec::with_capacity(out_len);
    for index in 0..out_len {
        let pos = index as f64 * ratio;
        let left = pos.floor() as usize;
        let frac = (pos - left as f64) as f32;
        let a = samples.get(left).copied().unwrap_or(0.0);
        let b = samples.get(left + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Encodes mono float samples as a 16 kHz PCM16 WAV held in memory.
pub fn encode_reference_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let samples = resample_to_16k(samples, sample_rate);
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: 16_000,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec).expect("in-memory WAV writer");
        for sample in samples {
            let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
            let _ = writer.write_sample(value);
        }
        let _ = writer.finalize();
    }
    cursor.into_inner()
}

#[derive(Debug, Clone, PartialEq)]
pub enum RecordingOutcome {
    Accepted {
        count: usize,
        quality: RecordingQuality,
    },
    Rejected {
        quality: RecordingQuality,
    },
    LimitReached,
}

#[derive(Debug, Clone, Default)]
pub struct RecordingSession {
    wavs: Vec<Vec<u8>>,
}

impl RecordingSession {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn valid_count(&self) -> usize {
        self.wavs.len()
    }

    pub fn is_full(&self) -> bool {
        self.wavs.len() >= MAX_REFERENCE_SAMPLES
    }

    pub fn can_finish(&self) -> bool {
        self.wavs.len() >= MIN_REFERENCE_SAMPLES
    }

    pub fn remaining_to_minimum(&self) -> usize {
        MIN_REFERENCE_SAMPLES.saturating_sub(self.wavs.len())
    }

    /// Checks and stores one take in memory. Rejected takes are never counted.
    pub fn add_recording(&mut self, samples: &[f32], sample_rate: u32) -> RecordingOutcome {
        if self.is_full() {
            return RecordingOutcome::LimitReached;
        }
        let quality = assess_recording(samples, sample_rate);
        if quality.verdict != RecordingVerdict::Good {
            return RecordingOutcome::Rejected { quality };
        }
        let wav = encode_reference_wav(samples, sample_rate);
        self.wavs.push(wav);
        RecordingOutcome::Accepted {
            count: self.wavs.len(),
            quality,
        }
    }

    /// Builds detection data from the accepted takes. The WAV buffers remain
    /// private to this session and are never written to disk.
    pub fn build_reference_bytes(&self) -> Result<Vec<u8>, WakeWordProfileError> {
        if self.wavs.len() < MIN_REFERENCE_SAMPLES {
            return Err(WakeWordProfileError::TooFewSamples {
                count: self.wavs.len(),
            });
        }
        if self.wavs.len() > MAX_REFERENCE_SAMPLES {
            return Err(WakeWordProfileError::TooManySamples {
                count: self.wavs.len(),
            });
        }
        let asset =
            WakeWordAsset::from_reference_samples("custom", self.wavs.clone(), REFERENCE_MFCC_SIZE)
                .map_err(|err| WakeWordProfileError::Build(err.to_string()))?;
        asset
            .to_buffer()
            .map_err(|err| WakeWordProfileError::Build(err.to_string()))
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum WakeWordProfileError {
    #[error("not enough recordings: {count}")]
    TooFewSamples { count: usize },
    #[error("too many recordings: {count}")]
    TooManySamples { count: usize },
    #[error("could not build personal wake-word: {0}")]
    Build(String),
    #[error("could not read saved wake-word: {0}")]
    Read(String),
    #[error("could not save personal wake-word: {0}")]
    Save(String),
    #[error("could not delete saved wake-word: {0}")]
    Delete(String),
    #[error("saved wake-word is not valid: {0}")]
    InvalidAsset(String),
    #[error("the standard wake-word is not available yet")]
    MissingDefault,
}

impl From<WakeWordError> for WakeWordProfileError {
    fn from(err: WakeWordError) -> Self {
        WakeWordProfileError::Build(err.to_string())
    }
}

#[derive(Debug, Clone)]
pub struct WakeWordProfileStore {
    dir: PathBuf,
}

impl WakeWordProfileStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn custom_path(&self) -> PathBuf {
        self.dir.join(CUSTOM_FILE_NAME)
    }

    pub fn default_model_path(&self) -> PathBuf {
        self.dir.join(DEFAULT_FILE_NAME)
    }

    pub fn has_custom(&self) -> bool {
        self.custom_path().is_file()
    }

    pub fn save_custom(&self, bytes: &[u8]) -> Result<(), WakeWordProfileError> {
        WakeWordAsset::from_buffer(bytes)
            .map_err(|err| WakeWordProfileError::InvalidAsset(err.to_string()))?;
        write_atomic(&self.custom_path(), bytes)
            .map_err(|err| WakeWordProfileError::Save(err.to_string()))
    }

    pub fn load_custom_bytes(&self) -> Result<Vec<u8>, WakeWordProfileError> {
        std::fs::read(self.custom_path()).map_err(|err| WakeWordProfileError::Read(err.to_string()))
    }

    /// Deletes the saved personal detection data. Returns whether a file
    /// existed. Original recordings were never written here in the first place.
    pub fn delete_custom(&self) -> Result<bool, WakeWordProfileError> {
        match std::fs::remove_file(self.custom_path()) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(WakeWordProfileError::Delete(err.to_string())),
        }
    }

    /// Returns the saved slot to the state it had before a failed commit:
    /// restore the backed-up file when there was one, remove a new file when
    /// there was none, and otherwise leave the existing file untouched.
    pub fn restore_custom(
        &self,
        backup: Option<&[u8]>,
        had_custom: bool,
    ) -> Result<(), WakeWordProfileError> {
        match backup {
            Some(old) => self.save_custom(old),
            None if !had_custom => self.delete_custom().map(|_| ()),
            None => Ok(()),
        }
    }

    /// Loads the detection data for the selected slot. An explicit CLI
    /// override is used for the standard slot during development.
    pub fn load_asset_bytes(
        &self,
        choice: crate::settings::WakeWordChoice,
        cli_override: Option<&Path>,
    ) -> Result<Vec<u8>, WakeWordProfileError> {
        match choice {
            crate::settings::WakeWordChoice::Custom => self.load_custom_bytes(),
            crate::settings::WakeWordChoice::Default => {
                if let Some(path) = cli_override {
                    if let Ok(bytes) = std::fs::read(path) {
                        return Ok(bytes);
                    }
                }
                match std::fs::read(self.default_model_path()) {
                    Ok(bytes) => Ok(bytes),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        Err(WakeWordProfileError::MissingDefault)
                    }
                    Err(err) => Err(WakeWordProfileError::Read(err.to_string())),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::WakeWordChoice;
    use crate::wakeword::WakeWordConfig;
    use crate::wakeword::WakeWordDetector;
    use tempfile::tempdir;

    const RATE: u32 = 16_000;

    fn tone_burst(amplitude: f32, tone_secs: f32, pad_secs: f32) -> Vec<f32> {
        let pad = (RATE as f32 * pad_secs) as usize;
        let count = (RATE as f32 * tone_secs) as usize;
        let mut samples = vec![0.0f32; pad];
        for i in 0..count {
            let t = i as f32 / RATE as f32;
            samples.push((t * 520.0 * std::f32::consts::TAU).sin() * amplitude);
        }
        samples.extend(vec![0.0f32; pad]);
        samples
    }

    #[test]
    fn accepts_typical_quiet_and_normal_windows_microphone_levels() {
        for amplitude in [0.012, 0.018, 0.03, 0.06, 0.12] {
            let take = tone_burst(amplitude, 0.35, 0.25);
            let quality = assess_recording(&take, RATE);
            assert_eq!(
                quality.verdict,
                RecordingVerdict::Good,
                "amplitude {amplitude} should be accepted: {quality:?}"
            );
            assert!(
                quality.level > 0.15,
                "amplitude {amplitude} should move the meter clearly: {quality:?}"
            );
        }
    }

    #[test]
    fn rejects_silence_and_very_low_microphone_input() {
        let zeros = vec![0.0f32; RATE as usize];
        let silence = assess_recording(&zeros, RATE);
        assert_eq!(silence.verdict, RecordingVerdict::TooQuiet);
        assert_eq!(silence.peak, 0.0);
        assert_eq!(silence.level, 0.0);

        let very_quiet = tone_burst(0.004, 0.35, 0.25);
        assert_eq!(
            assess_recording(&very_quiet, RATE).verdict,
            RecordingVerdict::TooQuiet
        );
    }

    #[test]
    fn accepts_quiet_speech_over_low_room_noise() {
        let mut state = 55_555u32;
        let mut samples: Vec<f32> = (0..RATE / 4)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (((state >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0) * 0.0015
            })
            .collect();
        let speech = tone_burst(0.022, 0.4, 0.0);
        samples.extend(speech);
        samples.extend((0..RATE / 4).map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (((state >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0) * 0.0015
        }));
        let quality = assess_recording(&samples, RATE);
        assert_eq!(quality.verdict, RecordingVerdict::Good, "{quality:?}");
    }

    #[test]
    fn accepts_continuous_speech_without_silent_gaps() {
        // A low-modulation, continuous speech-like signal has its 20th/95th
        // percentile frames fairly close together, but it still modulates
        // more than steady background noise.
        let samples: Vec<f32> = (0..RATE as usize)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let envelope = 0.78 + 0.22 * (t * 3.7 * std::f32::consts::TAU).sin();
                (t * 180.0 * std::f32::consts::TAU).sin() * 0.022 * envelope
            })
            .collect();
        let quality = assess_recording(&samples, RATE);
        assert_eq!(quality.verdict, RecordingVerdict::Good, "{quality:?}");
    }

    #[test]
    fn classifies_quiet_loud_noisy_short_and_good_takes() {
        let good = tone_burst(0.2, 0.35, 0.25);
        assert_eq!(
            assess_recording(&good, RATE).verdict,
            RecordingVerdict::Good
        );

        let quiet = tone_burst(0.005, 0.35, 0.25);
        assert_eq!(
            assess_recording(&quiet, RATE).verdict,
            RecordingVerdict::TooQuiet
        );

        let loud: Vec<f32> = tone_burst(1.0, 0.35, 0.25)
            .into_iter()
            .map(|value| value.clamp(-1.0, 1.0))
            .collect();
        assert_eq!(
            assess_recording(&loud, RATE).verdict,
            RecordingVerdict::TooLoud
        );

        let mut state = 123_456u32;
        let noisy: Vec<f32> = (0..RATE)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let unit = ((state >> 8) as f32 / 16_777_216.0) * 2.0 - 1.0;
                unit * 0.15
            })
            .collect();
        assert_eq!(
            assess_recording(&noisy, RATE).verdict,
            RecordingVerdict::TooNoisy
        );

        assert_eq!(
            assess_recording(&[0.2; 100], RATE).verdict,
            RecordingVerdict::TooShort
        );
    }

    #[test]
    fn rejects_uncounted_takes_and_builds_only_from_three_to_eight() {
        let good = tone_burst(0.2, 0.35, 0.25);
        let quiet = tone_burst(0.005, 0.35, 0.25);
        let mut session = RecordingSession::new();
        assert!(matches!(
            session.add_recording(&quiet, RATE),
            RecordingOutcome::Rejected { .. }
        ));
        assert_eq!(session.valid_count(), 0);
        assert!(session.build_reference_bytes().is_err());

        for expected in 1..=MAX_REFERENCE_SAMPLES {
            let outcome = session.add_recording(&good, RATE);
            match outcome {
                RecordingOutcome::Accepted { count, .. } => assert_eq!(count, expected),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(session.is_full());
        assert_eq!(
            session.add_recording(&good, RATE),
            RecordingOutcome::LimitReached
        );
        let bytes = session.build_reference_bytes().unwrap();
        assert!(matches!(
            WakeWordAsset::from_buffer(&bytes).unwrap(),
            WakeWordAsset::Reference(_)
        ));
    }

    #[test]
    fn saved_custom_detection_data_reloads_and_deletes_without_wav_files() {
        let dir = tempdir().unwrap();
        let store = WakeWordProfileStore::new(dir.path().join("profile"));
        let good = tone_burst(0.2, 0.35, 0.25);
        let mut session = RecordingSession::new();
        for _ in 0..3 {
            session.add_recording(&good, RATE);
        }
        let bytes = session.build_reference_bytes().unwrap();
        store.save_custom(&bytes).unwrap();
        assert!(store.has_custom());
        let loaded = store
            .load_asset_bytes(WakeWordChoice::Custom, None)
            .unwrap();
        assert_eq!(loaded, bytes);
        assert!(WakeWordAsset::from_buffer(&loaded).is_ok());

        let entries: Vec<String> = std::fs::read_dir(store.dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec![CUSTOM_FILE_NAME.to_string()]);

        // Invalid replacements never touch the saved file, and a failed
        // commit can restore the previous backup or remove a brand-new file.
        assert!(store.save_custom(b"not detection data").is_err());
        assert_eq!(store.load_custom_bytes().unwrap(), bytes);
        store.delete_custom().unwrap();
        store.restore_custom(Some(&bytes), true).unwrap();
        assert_eq!(store.load_custom_bytes().unwrap(), bytes);
        store.restore_custom(None, false).unwrap();
        assert!(!store.has_custom());
        store.save_custom(&bytes).unwrap();

        assert!(store.delete_custom().unwrap());
        assert!(!store.has_custom());
        assert!(!store.delete_custom().unwrap());
        assert!(matches!(
            store.load_asset_bytes(WakeWordChoice::Custom, None),
            Err(WakeWordProfileError::Read(_))
        ));
        assert!(matches!(
            store.load_asset_bytes(WakeWordChoice::Default, None),
            Err(WakeWordProfileError::MissingDefault)
        ));
    }

    #[test]
    fn rejects_corrupt_data_and_resamples_wav_length() {
        let dir = tempdir().unwrap();
        let store = WakeWordProfileStore::new(dir.path().to_path_buf());
        assert!(matches!(
            store.save_custom(b"not detection data"),
            Err(WakeWordProfileError::InvalidAsset(_))
        ));
        let resampled = resample_to_16k(&vec![0.1f32; 48_000], 48_000);
        assert_eq!(resampled.len(), 16_000);
        let asset = WakeWordAsset::from_buffer(&encode_reference_wav(&vec![0.1; 100], RATE));
        assert!(asset.is_err(), "silence cannot become a reference alone");
        // A detector still constructs with normal settings.
        assert!(WakeWordDetector::new(&WakeWordConfig::default()).is_ok());
    }
}
