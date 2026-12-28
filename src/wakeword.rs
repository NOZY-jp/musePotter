//! Wake-word detection boundary around Rustpotter.
//!
//! Both the standard trained model and a personal reference recording are
//! loaded into the same [`WakeWordDetector`] interface. Detection disarms after
//! one event so the same call never produces duplicate events; the session
//! resumes it after the conversation (or a cancelled utterance) ends.

use std::collections::HashMap;
use std::path::Path;

use rustpotter::{
    AudioFmt, Endianness, Rustpotter, RustpotterConfig, SampleFormat, WakewordLoad, WakewordModel,
    WakewordRef, WakewordRefBuildFromBuffers, WakewordSave,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum WakeWordError {
    #[error("could not read wake-word file: {0}")]
    Read(String),
    #[error("unsupported wake-word file")]
    UnsupportedFormat,
    #[error("could not build personal wake-word reference: {0}")]
    ReferenceBuild(String),
    #[error("could not save wake-word file: {0}")]
    Save(String),
    #[error("could not load wake-word into detector: {0}")]
    Load(String),
    #[error("could not create detector: {0}")]
    DetectorCreate(String),
}

/// A wake-word asset loaded either from a trained model or from a personal
/// reference. Callers add both through [`WakeWordDetector::add_asset`].
pub enum WakeWordAsset {
    Model(WakewordModel),
    Reference(WakewordRef),
}

impl WakeWordAsset {
    pub fn from_file(path: &Path) -> Result<Self, WakeWordError> {
        let bytes = std::fs::read(path).map_err(|err| WakeWordError::Read(err.to_string()))?;
        Self::from_buffer(&bytes)
    }

    pub fn from_buffer(buffer: &[u8]) -> Result<Self, WakeWordError> {
        if let Ok(model) = WakewordModel::load_from_buffer(buffer) {
            return Ok(Self::Model(model));
        }
        if let Ok(reference) = WakewordRef::load_from_buffer(buffer) {
            return Ok(Self::Reference(reference));
        }
        Err(WakeWordError::UnsupportedFormat)
    }

    /// Builds a personal reference from 3-8 WAV recordings.
    pub fn from_reference_samples(
        name: impl Into<String>,
        samples: Vec<Vec<u8>>,
        mfcc_size: u16,
    ) -> Result<Self, WakeWordError> {
        let sample_map: HashMap<String, Vec<u8>> = samples
            .into_iter()
            .enumerate()
            .map(|(index, bytes)| (format!("sample_{index}.wav"), bytes))
            .collect();
        let reference =
            WakewordRef::new_from_sample_buffers(name.into(), None, None, sample_map, mfcc_size)
                .map_err(WakeWordError::ReferenceBuild)?;
        Ok(Self::Reference(reference))
    }

    /// Serializes a personal reference to detection-only bytes. A trained
    /// model is already an opaque asset and is not re-saved from memory.
    pub fn to_buffer(&self) -> Result<Vec<u8>, WakeWordError> {
        match self {
            Self::Reference(reference) => reference
                .save_to_buffer()
                .map_err(WakeWordError::ReferenceBuild),
            Self::Model(_) => Err(WakeWordError::Save(
                "standard model cannot be saved from memory".to_string(),
            )),
        }
    }
}

#[derive(Debug, Clone)]
pub struct WakeWordConfig {
    pub sample_rate: usize,
    pub channels: u16,
    /// Optional override for the detector score threshold.
    pub threshold: Option<f32>,
    pub avg_threshold: Option<f32>,
    pub min_scores: Option<usize>,
    pub eager: bool,
}

impl Default for WakeWordConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            channels: 1,
            threshold: None,
            avg_threshold: None,
            min_scores: None,
            eager: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WakeEvent {
    pub name: String,
    pub score: f32,
}

/// Common detection interface used by the audio pipeline for both models and
/// personal references.
pub trait WakeDetector {
    fn frame_len(&self) -> usize;
    fn process_frame(&mut self, frame: &[f32]) -> Option<WakeEvent>;
    fn pause(&mut self);
    fn resume(&mut self);
}

pub struct WakeWordDetector {
    rustpotter: Rustpotter,
    armed: bool,
    paused: bool,
    frame_len: usize,
}

impl WakeWordDetector {
    pub fn new(config: &WakeWordConfig) -> Result<Self, WakeWordError> {
        let mut rustpotter_config = RustpotterConfig {
            fmt: AudioFmt {
                sample_rate: config.sample_rate,
                sample_format: SampleFormat::F32,
                channels: config.channels,
                endianness: Endianness::Little,
            },
            ..RustpotterConfig::default()
        };
        if let Some(threshold) = config.threshold {
            rustpotter_config.detector.threshold = threshold;
        }
        if let Some(avg_threshold) = config.avg_threshold {
            rustpotter_config.detector.avg_threshold = avg_threshold;
        }
        if let Some(min_scores) = config.min_scores {
            rustpotter_config.detector.min_scores = min_scores;
        }
        rustpotter_config.detector.eager = config.eager;

        let rustpotter =
            Rustpotter::new(&rustpotter_config).map_err(WakeWordError::DetectorCreate)?;
        let frame_len = rustpotter.get_samples_per_frame();
        Ok(Self {
            rustpotter,
            armed: true,
            paused: false,
            frame_len,
        })
    }

    pub fn add_asset(&mut self, key: &str, asset: WakeWordAsset) -> Result<(), WakeWordError> {
        let result = match asset {
            WakeWordAsset::Model(model) => self.rustpotter.add_wakeword_model(key, model),
            WakeWordAsset::Reference(reference) => self.rustpotter.add_wakeword_ref(key, reference),
        };
        result.map_err(WakeWordError::Load)
    }

    pub fn frame_len(&self) -> usize {
        self.frame_len
    }

    pub fn is_armed(&self) -> bool {
        self.armed
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses detection while a conversation is in progress.
    pub fn pause(&mut self) {
        self.paused = true;
        self.armed = false;
    }

    /// Ends the conversation and re-arms detection from a clean audio window.
    pub fn resume(&mut self) {
        self.paused = false;
        self.armed = true;
        self.rustpotter.reset();
    }

    /// Feeds exactly one detector frame. A successful detection disarms the
    /// detector until [`Self::resume`] is called.
    pub fn process_frame(&mut self, frame: &[f32]) -> Option<WakeEvent> {
        if self.paused || !self.armed || frame.len() != self.frame_len {
            return None;
        }
        let detection = self.rustpotter.process_samples(frame.to_vec())?;
        self.armed = false;
        Some(WakeEvent {
            name: detection.name,
            score: detection.score,
        })
    }
}

impl WakeDetector for WakeWordDetector {
    fn frame_len(&self) -> usize {
        self.frame_len
    }

    fn process_frame(&mut self, frame: &[f32]) -> Option<WakeEvent> {
        WakeWordDetector::process_frame(self, frame)
    }

    fn pause(&mut self) {
        WakeWordDetector::pause(self);
    }

    fn resume(&mut self) {
        WakeWordDetector::resume(self);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const RATE: u32 = 16_000;
    const MFCC_SIZE: u16 = 16;

    fn synth_wav(frequencies: &[f32], segment_secs: f32, seed: u32) -> Vec<u8> {
        let mut samples = Vec::new();
        let mut state = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        for &freq in frequencies {
            let count = (RATE as f32 * segment_secs) as usize;
            for i in 0..count {
                let t = i as f32 / RATE as f32;
                let fade = {
                    let edge = 0.01;
                    let pos = t / segment_secs;
                    let env_in = (pos / edge).min(1.0);
                    let env_out = ((1.0 - pos) / edge).min(1.0);
                    env_in.min(env_out).max(0.0)
                };
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let jitter = ((state >> 16) as f32 / 65536.0 - 0.5) * 0.002;
                let value = ((t * (freq + jitter) * std::f32::consts::TAU).sin()) * 0.6 * fade;
                samples.push(value);
            }
        }
        encode_wav(&samples)
    }

    fn encode_wav(samples: &[f32]) -> Vec<u8> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
            for &sample in samples {
                let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
                writer.write_sample(value).unwrap();
            }
            writer.finalize().unwrap();
        }
        cursor.into_inner()
    }

    fn build_detector() -> WakeWordDetector {
        // A distinct "wake phrase" pattern with slight variation per sample.
        let samples = vec![
            synth_wav(&[520.0, 910.0, 1380.0], 0.14, 1),
            synth_wav(&[530.0, 930.0, 1350.0], 0.14, 2),
            synth_wav(&[510.0, 900.0, 1400.0], 0.14, 3),
            synth_wav(&[525.0, 920.0, 1370.0], 0.14, 4),
        ];
        let asset = WakeWordAsset::from_reference_samples("hey muse", samples, MFCC_SIZE).unwrap();
        let mut detector = WakeWordDetector::new(&WakeWordConfig {
            threshold: Some(0.45),
            avg_threshold: Some(0.15),
            min_scores: Some(3),
            ..WakeWordConfig::default()
        })
        .unwrap();
        detector.add_asset("hey muse", asset).unwrap();
        detector
    }

    fn feed_frames(detector: &mut WakeWordDetector, samples: &[f32]) -> Vec<WakeEvent> {
        let frame_len = detector.frame_len();
        let mut events = Vec::new();
        for chunk in samples.chunks_exact(frame_len) {
            if let Some(event) = detector.process_frame(chunk) {
                events.push(event);
            }
        }
        events
    }

    fn wav_to_f32(bytes: &[u8]) -> Vec<f32> {
        let mut reader = hound::WavReader::new(Cursor::new(bytes)).unwrap();
        reader
            .samples::<i16>()
            .map(|sample| sample.unwrap() as f32 / i16::MAX as f32)
            .collect()
    }

    #[test]
    fn detects_positive_phrase_and_ignores_negatives() {
        let mut detector = build_detector();
        let positive = wav_to_f32(&synth_wav(&[520.0, 915.0, 1370.0], 0.14, 99));
        let mut stream = vec![0.0f32; RATE as usize / 2];
        stream.extend_from_slice(&positive);
        stream.extend_from_slice(&vec![0.0f32; RATE as usize / 2]);

        let events = feed_frames(&mut detector, &stream);
        assert_eq!(events.len(), 1, "expected one detection");
        assert_eq!(events[0].name, "hey muse");
        assert!(events[0].score > 0.45);

        // Negative samples: silence, deterministic noise, and other tones.
        let mut negative = vec![0.0f32; RATE as usize];
        let mut state = 123_456_789u32;
        for _ in 0..RATE {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let value = ((state >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.2;
            negative.push(value);
        }
        negative.extend(wav_to_f32(&synth_wav(&[300.0, 660.0, 2100.0], 0.14, 7)));

        let mut clean = build_detector();
        let events = feed_frames(&mut clean, &negative);
        assert!(
            events.is_empty(),
            "negative stream false-triggered: {events:?}"
        );
    }

    #[test]
    fn same_call_never_emits_twice_until_resumed() {
        let mut detector = build_detector();
        let positive = wav_to_f32(&synth_wav(&[520.0, 915.0, 1370.0], 0.14, 42));
        let mut stream = vec![0.0f32; RATE as usize / 2];
        stream.extend_from_slice(&positive);
        stream.extend_from_slice(&vec![0.0f32; RATE as usize / 2]);

        let first = feed_frames(&mut detector, &stream);
        assert_eq!(first.len(), 1);
        assert!(!detector.is_armed());

        // Feeding the same audio again without resuming must not re-emit.
        let again = feed_frames(&mut detector, &stream);
        assert!(again.is_empty());

        detector.resume();
        assert!(detector.is_armed());
        let resumed = feed_frames(&mut detector, &stream);
        assert_eq!(resumed.len(), 1);
    }

    #[test]
    fn pause_stops_detection_until_resume() {
        let mut detector = build_detector();
        let positive = wav_to_f32(&synth_wav(&[520.0, 915.0, 1370.0], 0.14, 55));
        let mut stream = vec![0.0f32; RATE as usize / 2];
        stream.extend_from_slice(&positive);
        stream.extend_from_slice(&vec![0.0f32; RATE as usize / 2]);

        detector.pause();
        assert!(detector.is_paused());
        assert!(feed_frames(&mut detector, &stream).is_empty());

        detector.resume();
        let events = feed_frames(&mut detector, &stream);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn unsupported_asset_is_rejected() {
        assert!(matches!(
            WakeWordAsset::from_buffer(b"not a wakeword"),
            Err(WakeWordError::UnsupportedFormat)
        ));
    }
}
