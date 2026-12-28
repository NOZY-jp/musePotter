//! Shared single-stream audio pipeline.
//!
//! One capture stream feeds the wake-word detector. Immediately after a wake
//! event the post-wake stream drives the utterance recorder and the voice
//! activity detector on the same mono samples; the wake phrase itself is not
//! part of the utterance. Waiting audio is held in memory only and is never
//! written to disk or sent anywhere.

use crate::wakeword::{WakeDetector, WakeEvent};

use super::vad::{VadConfig, VadEvent, VoiceActivityDetector};
use super::{downmix_to_mono, AudioFormat};

#[derive(Debug, Clone, PartialEq)]
pub enum PipelineEvent {
    Wake(WakeEvent),
    SpeechStarted,
    /// The utterance ended on silence; these mono samples are ready to be
    /// finalized as the session WAV.
    UtteranceReady {
        samples: Vec<f32>,
        sample_rate: u32,
    },
    NoSpeech,
    UtteranceTimeout,
}

pub struct UtteranceRecorder {
    samples: Vec<f32>,
    limit: usize,
    full: bool,
}

impl UtteranceRecorder {
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn into_samples(self) -> Vec<f32> {
        self.samples
    }

    pub fn is_full(&self) -> bool {
        self.full
    }
}

pub struct WakeAudioPipeline<D: WakeDetector> {
    detector: D,
    format: AudioFormat,
    vad_config: VadConfig,
    frame_len: usize,
    frame_buffer: Vec<f32>,
    interleaved_carry: Vec<f32>,
    vad: Option<VoiceActivityDetector>,
    recorder: Option<UtteranceRecorder>,
}

impl<D: WakeDetector> WakeAudioPipeline<D> {
    pub fn new(detector: D, format: AudioFormat, vad_config: VadConfig) -> Self {
        let frame_len = detector.frame_len().max(1);
        Self {
            detector,
            format,
            vad_config,
            frame_len,
            frame_buffer: Vec::with_capacity(frame_len),
            interleaved_carry: Vec::new(),
            vad: None,
            recorder: None,
        }
    }

    pub fn detector(&self) -> &D {
        &self.detector
    }

    pub fn detector_mut(&mut self) -> &mut D {
        &mut self.detector
    }

    pub fn is_capturing_utterance(&self) -> bool {
        self.vad.is_some()
    }

    pub fn push_interleaved(&mut self, interleaved: &[f32]) -> Vec<PipelineEvent> {
        let channels = self.format.channels as usize;
        if channels <= 1 {
            let mut mono = Vec::new();
            downmix_to_mono(interleaved, self.format.channels, &mut mono);
            return self.push_mono(&mono);
        }
        // Keep a trailing partial frame across calls so arbitrary pop sizes
        // (for example 4096 with 3/5/6/7-channel devices) never drop samples
        // or start the next call in the middle of a frame.
        self.interleaved_carry.extend_from_slice(interleaved);
        let complete = (self.interleaved_carry.len() / channels) * channels;
        if complete == 0 {
            return Vec::new();
        }
        let mut mono = Vec::with_capacity(complete / channels);
        downmix_to_mono(
            &self.interleaved_carry[..complete],
            self.format.channels,
            &mut mono,
        );
        self.interleaved_carry.drain(..complete);
        self.push_mono(&mono)
    }

    pub fn push_mono(&mut self, samples: &[f32]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        for &sample in samples {
            if self.vad.is_some() {
                self.capture_sample(sample, &mut events);
                continue;
            }

            self.frame_buffer.push(sample);
            if self.frame_buffer.len() == self.frame_len {
                if let Some(wake) = self.detector.process_frame(&self.frame_buffer) {
                    events.push(PipelineEvent::Wake(wake));
                    // The triggering frame belongs to the wake call, not the
                    // request. Start recording/VAD on the next sample.
                    self.start_conversation();
                    self.frame_buffer.clear();
                    continue;
                }
                self.frame_buffer.clear();
            }
        }
        events
    }

    fn capture_sample(&mut self, sample: f32, events: &mut Vec<PipelineEvent>) {
        if let Some(recorder) = self.recorder.as_mut() {
            if !recorder.full && recorder.samples.len() < recorder.limit {
                recorder.samples.push(sample);
                if recorder.samples.len() >= recorder.limit {
                    recorder.full = true;
                }
            }
        }

        let Some(event) = self.vad.as_mut().and_then(|vad| vad.push_sample(sample)) else {
            return;
        };

        match event {
            VadEvent::SpeechStarted => events.push(PipelineEvent::SpeechStarted),
            VadEvent::UtteranceComplete => {
                let bounds = self.vad.as_ref().and_then(|vad| vad.speech_bounds());
                let recorded = self
                    .recorder
                    .take()
                    .map(UtteranceRecorder::into_samples)
                    .unwrap_or_default();
                self.vad = None;
                let trimmed = match bounds {
                    Some((start, end)) if end <= recorded.len() && end > start => {
                        recorded[start..end].to_vec()
                    }
                    _ => Vec::new(),
                };
                if trimmed.is_empty() {
                    events.push(PipelineEvent::NoSpeech);
                } else {
                    events.push(PipelineEvent::UtteranceReady {
                        samples: trimmed,
                        sample_rate: self.format.sample_rate,
                    });
                }
            }
            VadEvent::NoSpeech => {
                self.recorder = None;
                self.vad = None;
                events.push(PipelineEvent::NoSpeech);
            }
            VadEvent::UtteranceTimeout => {
                self.recorder = None;
                self.vad = None;
                events.push(PipelineEvent::UtteranceTimeout);
            }
        }
    }

    fn start_conversation(&mut self) {
        let max_samples = ((self.format.sample_rate as u64
            * self.vad_config.max_utterance_ms.max(1) as u64)
            / 1000)
            .max(1) as usize;
        self.vad = Some(VoiceActivityDetector::new(
            self.format.sample_rate,
            self.vad_config,
        ));
        self.recorder = Some(UtteranceRecorder {
            samples: Vec::new(),
            limit: max_samples,
            full: false,
        });
    }

    pub fn recording_samples(&self) -> Option<&[f32]> {
        self.recorder.as_ref().map(|r| r.samples.as_slice())
    }

    pub fn take_recording(&mut self) -> Option<Vec<f32>> {
        self.recorder.take().map(|r| r.samples)
    }

    pub fn pause_detection(&mut self) {
        self.detector.pause();
    }

    /// Ends a conversation and arms detection again with a clean buffer.
    pub fn resume_detection(&mut self) {
        self.detector.resume();
        self.frame_buffer.clear();
        self.interleaved_carry.clear();
        self.recorder = None;
        self.vad = None;
    }

    pub fn cancel_utterance(&mut self) {
        self.recorder = None;
        self.vad = None;
        self.frame_buffer.clear();
        self.interleaved_carry.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wakeword::{WakeDetector, WakeEvent};
    use std::sync::{Arc, Mutex};

    struct MockDetector {
        frame_len: usize,
        paused: bool,
        armed: bool,
        pause_calls: Arc<Mutex<usize>>,
        resume_calls: Arc<Mutex<usize>>,
    }

    impl MockDetector {
        fn new(frame_len: usize) -> Self {
            Self {
                frame_len,
                paused: false,
                armed: true,
                pause_calls: Arc::new(Mutex::new(0)),
                resume_calls: Arc::new(Mutex::new(0)),
            }
        }
    }

    impl WakeDetector for MockDetector {
        fn frame_len(&self) -> usize {
            self.frame_len
        }

        fn process_frame(&mut self, frame: &[f32]) -> Option<WakeEvent> {
            if self.paused || !self.armed {
                return None;
            }
            // Trigger once when the frame contains a loud value.
            if frame.iter().any(|sample| *sample > 0.9) {
                self.armed = false;
                return Some(WakeEvent {
                    name: "mock".to_string(),
                    score: 1.0,
                });
            }
            None
        }

        fn pause(&mut self) {
            self.paused = true;
            self.armed = false;
            *self.pause_calls.lock().unwrap() += 1;
        }

        fn resume(&mut self) {
            self.paused = false;
            self.armed = true;
            *self.resume_calls.lock().unwrap() += 1;
        }
    }

    fn format(channels: u16) -> AudioFormat {
        AudioFormat {
            sample_rate: 100,
            channels,
        }
    }

    fn fast_vad() -> VadConfig {
        VadConfig {
            frame_ms: 10,
            start_timeout_ms: 500,
            silence_timeout_ms: 20,
            max_utterance_ms: 1_000,
            speech_rms_threshold: 0.02,
            onset_frames: 1,
        }
    }

    #[test]
    fn starts_utterance_after_wake_without_wake_phrase() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(4), format(1), fast_vad());
        // The detector frame starts with the wake call; the loud sample is
        // inside the triggering frame and must not enter the utterance.
        let events = pipeline.push_mono(&[0.1, 0.2, 0.3, 1.0]);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));
        assert!(pipeline.is_capturing_utterance());
        assert_eq!(pipeline.recording_samples().unwrap(), &[] as &[f32]);

        // Speech immediately after the wake frame, then trailing silence.
        let events = pipeline.push_mono(&[0.4, 0.4, 0.4, 0.0, 0.0]);
        assert_eq!(events.len(), 2);
        assert!(matches!(events[0], PipelineEvent::SpeechStarted));
        match &events[1] {
            PipelineEvent::UtteranceReady {
                samples,
                sample_rate,
            } => {
                assert_eq!(*sample_rate, 100);
                assert_eq!(samples, &vec![0.4, 0.4, 0.4]);
            }
            other => panic!("unexpected {other:?}"),
        }
        assert!(!pipeline.is_capturing_utterance());
    }

    #[test]
    fn interleaved_stereo_is_downmixed_and_recorded_as_mono() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(2), format(2), fast_vad());
        // Two stereo frames (4 interleaved samples) produce two mono frames;
        // the second mono frame is loud enough to trigger the mock detector.
        let events = pipeline.push_interleaved(&[0.1, 0.1, 0.2, 0.2]);
        assert_eq!(events.len(), 0);
        let events = pipeline.push_interleaved(&[0.2, 0.2, 1.0, 1.0]);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));

        // Two more stereo speech frames, then trailing silence.
        let events = pipeline.push_interleaved(&[0.4, 0.6, 0.2, 0.4, 0.4, 0.6]);
        assert!(matches!(events[0], PipelineEvent::SpeechStarted));
        let events = pipeline.push_interleaved(&[0.0, 0.0, 0.0, 0.0]);
        let ready = events
            .iter()
            .find_map(|event| match event {
                PipelineEvent::UtteranceReady {
                    samples,
                    sample_rate,
                } => Some((samples.clone(), *sample_rate)),
                _ => None,
            })
            .expect("stereo speech complete");
        assert_eq!(ready.1, 100);
        // 0.4/0.6 -> 0.5, 0.2/0.4 -> 0.3, 0.4/0.6 -> 0.5, all mono samples.
        assert_eq!(ready.0, vec![0.5, 0.3, 0.5]);
    }

    #[test]
    fn multichannel_arbitrary_chunks_keep_frame_alignment() {
        for channels in [3u16, 5, 6, 7] {
            let mut pipeline =
                WakeAudioPipeline::new(MockDetector::new(2), format(channels), fast_vad());
            // Mono frame values: quiet/detector frames, wake frame, speech
            // frames, and two trailing silent frames.
            let frame_values = [0.1f32, 0.2, 0.2, 1.0, 0.4, 0.4, 0.4, 0.0, 0.0];
            let mut interleaved = Vec::new();
            for value in frame_values {
                for _ in 0..channels {
                    interleaved.push(value);
                }
            }
            let chunk_sizes = [1usize, 2, 5, 7, 13];
            let mut offset = 0usize;
            let mut events = Vec::new();
            let mut chunk_index = 0usize;
            while offset < interleaved.len() {
                let size = chunk_sizes[chunk_index % chunk_sizes.len()];
                chunk_index += 1;
                let end = (offset + size).min(interleaved.len());
                events.extend(pipeline.push_interleaved(&interleaved[offset..end]));
                offset = end;
            }
            assert!(
                events
                    .iter()
                    .any(|event| matches!(event, PipelineEvent::Wake(_))),
                "channels={channels} events={events:?}"
            );
            let ready = events
                .iter()
                .find_map(|event| match event {
                    PipelineEvent::UtteranceReady { samples, .. } => Some(samples.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("channels={channels} events={events:?}"));
            assert_eq!(ready.len(), 3, "channels={channels}");
            assert!(
                ready.iter().all(|sample| (*sample - 0.4).abs() < 1e-5),
                "channels={channels} ready={ready:?}"
            );
            assert!(pipeline.interleaved_carry.is_empty());
        }
    }

    #[test]
    fn no_speech_timeout_discards_recording() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(2), format(1), fast_vad());
        let events = pipeline.push_mono(&[1.0, 1.0]);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));
        let mut events = Vec::new();
        for _ in 0..60 {
            events.extend(pipeline.push_mono(&[0.0]));
        }
        assert!(events.iter().any(|e| matches!(e, PipelineEvent::NoSpeech)));
        assert!(pipeline.recording_samples().is_none());
    }

    #[test]
    fn max_length_timeout_never_produces_final_wav() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(2), format(1), fast_vad());
        pipeline.push_mono(&[1.0, 1.0]);
        let mut events = Vec::new();
        for _ in 0..1_100 {
            events.extend(pipeline.push_mono(&[0.4]));
        }
        assert!(events
            .iter()
            .any(|e| matches!(e, PipelineEvent::UtteranceTimeout)));
        assert!(!events
            .iter()
            .any(|e| matches!(e, PipelineEvent::UtteranceReady { .. })));
        assert!(pipeline.recording_samples().is_none());
    }

    #[test]
    fn pause_and_resume_control_detector_and_clear_buffers() {
        let detector = MockDetector::new(2);
        let pause_calls = detector.pause_calls.clone();
        let resume_calls = detector.resume_calls.clone();
        let mut pipeline = WakeAudioPipeline::new(detector, format(1), fast_vad());
        pipeline.pause_detection();
        assert_eq!(*pause_calls.lock().unwrap(), 1);
        assert!(pipeline.push_mono(&[1.0, 1.0]).is_empty());
        pipeline.resume_detection();
        assert_eq!(*resume_calls.lock().unwrap(), 1);
        assert!(pipeline.recording_samples().is_none());
        let events = pipeline.push_mono(&[1.0, 1.0]);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));
    }
}
