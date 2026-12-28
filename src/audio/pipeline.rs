//! Shared single-stream audio pipeline.
//!
//! One capture stream feeds the wake-word detector and, once triggered, the
//! utterance recorder. The stream is never reopened after detection; a bounded
//! pre-roll keeps the latest audio in memory so the beginning of the utterance
//! is not lost while the detector makes up its mind. Waiting audio is only held
//! in memory and is never written to disk or sent anywhere.

use std::collections::VecDeque;

use crate::wakeword::{WakeDetector, WakeEvent};

use super::{downmix_to_mono, AudioFormat};

#[derive(Debug, Clone, PartialEq)]
pub enum PipelineEvent {
    Wake(WakeEvent),
    /// The bounded utterance buffer reached its limit and stopped growing.
    UtteranceFull,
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
    frame_len: usize,
    frame_buffer: Vec<f32>,
    pre_roll: VecDeque<f32>,
    pre_roll_capacity: usize,
    recorder: Option<UtteranceRecorder>,
    utterance_limit: usize,
}

impl<D: WakeDetector> WakeAudioPipeline<D> {
    pub fn new(
        detector: D,
        format: AudioFormat,
        pre_roll_secs: f32,
        max_utterance_secs: f32,
    ) -> Self {
        let frame_len = detector.frame_len().max(1);
        let pre_roll_capacity = (format.sample_rate as f32 * pre_roll_secs.max(0.0)) as usize;
        let utterance_limit = (format.sample_rate as f32 * max_utterance_secs.max(0.0)) as usize;
        Self {
            detector,
            format,
            frame_len,
            frame_buffer: Vec::with_capacity(frame_len),
            pre_roll: VecDeque::with_capacity(pre_roll_capacity),
            pre_roll_capacity,
            recorder: None,
            utterance_limit: utterance_limit.max(1),
        }
    }

    pub fn detector(&self) -> &D {
        &self.detector
    }

    pub fn detector_mut(&mut self) -> &mut D {
        &mut self.detector
    }

    pub fn push_interleaved(&mut self, interleaved: &[f32]) -> Vec<PipelineEvent> {
        let mut mono = Vec::new();
        downmix_to_mono(interleaved, self.format.channels, &mut mono);
        self.push_mono(&mono)
    }

    pub fn push_mono(&mut self, samples: &[f32]) -> Vec<PipelineEvent> {
        let mut events = Vec::new();
        for &sample in samples {
            if self.pre_roll_capacity > 0 {
                if self.pre_roll.len() >= self.pre_roll_capacity {
                    self.pre_roll.pop_front();
                }
                self.pre_roll.push_back(sample);
            }

            if let Some(recorder) = self.recorder.as_mut() {
                if !recorder.full && recorder.samples.len() < recorder.limit {
                    recorder.samples.push(sample);
                    if recorder.samples.len() >= recorder.limit {
                        recorder.full = true;
                        events.push(PipelineEvent::UtteranceFull);
                    }
                }
            }

            self.frame_buffer.push(sample);
            if self.frame_buffer.len() == self.frame_len {
                if let Some(wake) = self.detector.process_frame(&self.frame_buffer) {
                    // The detector has disarmed itself, so this call can only
                    // happen once until the session resumes it.
                    self.start_utterance();
                    events.push(PipelineEvent::Wake(wake));
                }
                self.frame_buffer.clear();
            }
        }
        events
    }

    fn start_utterance(&mut self) {
        let mut samples: Vec<f32> = self.pre_roll.iter().copied().collect();
        if samples.len() > self.utterance_limit {
            let excess = samples.len() - self.utterance_limit;
            samples.drain(0..excess);
        }
        let full = samples.len() >= self.utterance_limit;
        self.recorder = Some(UtteranceRecorder {
            samples,
            limit: self.utterance_limit,
            full,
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
        self.pre_roll.clear();
        self.recorder = None;
    }

    pub fn cancel_utterance(&mut self) {
        self.recorder = None;
        self.pre_roll.clear();
        self.frame_buffer.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct MockDetector {
        frame_len: usize,
        frames_seen: usize,
        paused: bool,
        armed: bool,
        pause_calls: Arc<Mutex<usize>>,
        resume_calls: Arc<Mutex<usize>>,
    }

    impl MockDetector {
        fn new(frame_len: usize) -> Self {
            Self {
                frame_len,
                frames_seen: 0,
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
            self.frames_seen += 1;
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

    fn format() -> AudioFormat {
        AudioFormat {
            sample_rate: 100,
            channels: 1,
        }
    }

    #[test]
    fn keeps_capture_stream_and_preserves_utterance_start() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(4), format(), 0.05, 1.0);
        // 5 pre-roll samples (0.05s at 100Hz), then trigger in frame 3.
        let mut stream = vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 1.0, 0.8, 0.9];
        let events = pipeline.push_mono(&stream);
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));

        // Pre-roll snapshot (last 5 before the triggering frame's samples were
        // appended) plus the triggering frame and any further samples share one
        // continuous in-memory buffer; no sample between detection and
        // recording is missing.
        let recorded = pipeline.recording_samples().unwrap().to_vec();
        let tail = &stream[stream.len() - recorded.len()..];
        assert_eq!(recorded, tail);

        // Continuing the same stream appends to the same utterance without
        // reopening the device or emitting a second wake event.
        stream = vec![0.95, 0.99, 0.01, 0.02];
        let events = pipeline.push_mono(&stream);
        assert!(events.is_empty());
        let recorded = pipeline.recording_samples().unwrap();
        assert!(recorded.ends_with(&[0.95, 0.99, 0.01, 0.02]));
    }

    #[test]
    fn interleaved_stereo_is_downmixed_for_shared_pipeline() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(4), format(), 0.0, 1.0);
        let events = pipeline.push_interleaved(&[0.1, 0.1, 0.2, 0.2, 0.3, 0.3, 1.0, 1.0]);
        assert_eq!(events.len(), 1);
    }

    #[test]
    fn utterance_buffer_is_bounded_and_reports_full_once() {
        let mut pipeline = WakeAudioPipeline::new(MockDetector::new(2), format(), 0.0, 0.04);
        // 4 samples limit at 100Hz.
        let events = pipeline.push_mono(&[1.0, 0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));
        let full_count = events
            .iter()
            .filter(|event| matches!(event, PipelineEvent::UtteranceFull))
            .count();
        assert_eq!(full_count, 1);
        let recorded = pipeline.recording_samples().unwrap();
        assert_eq!(recorded.len(), 4);
        assert!(pipeline.recorder.as_ref().unwrap().is_full());
    }

    #[test]
    fn pause_and_resume_control_detector_and_clear_buffers() {
        let detector = MockDetector::new(2);
        let pause_calls = detector.pause_calls.clone();
        let resume_calls = detector.resume_calls.clone();
        let mut pipeline = WakeAudioPipeline::new(detector, format(), 0.05, 1.0);
        pipeline.pause_detection();
        assert_eq!(*pause_calls.lock().unwrap(), 1);
        assert!(pipeline.push_mono(&[1.0, 1.0]).is_empty());
        pipeline.resume_detection();
        assert_eq!(*resume_calls.lock().unwrap(), 1);
        assert!(pipeline.recording_samples().is_none());
        let events = pipeline.push_mono(&[1.0, 1.0]);
        assert_eq!(events.len(), 1);
    }
}
