//! Frame-based voice activity detection for the post-wake utterance.
//!
//! The detector starts on the same mono stream as the utterance recorder,
//! immediately after the wake-word frame. It waits for a sustained speech
//! onset (so clicks and low background noise do not count), keeps the
//! utterance open through short pauses, and ends it after a trailing silence.
//! No-speech and maximum-length outcomes are explicit and never produce a
//! finalized recording.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VadConfig {
    pub frame_ms: u32,
    pub start_timeout_ms: u32,
    pub silence_timeout_ms: u32,
    pub max_utterance_ms: u32,
    /// RMS above which a frame may be speech.
    pub speech_rms_threshold: f32,
    /// Consecutive voiced frames required before speech is considered started.
    pub onset_frames: u32,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            frame_ms: 30,
            start_timeout_ms: 6_000,
            silence_timeout_ms: 1_500,
            max_utterance_ms: 60_000,
            speech_rms_threshold: 0.012,
            onset_frames: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VadEvent {
    SpeechStarted,
    UtteranceComplete,
    NoSpeech,
    UtteranceTimeout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VadState {
    WaitingForSpeech,
    Speaking,
    Finished,
}

pub struct VoiceActivityDetector {
    sample_rate: u32,
    config: VadConfig,
    samples_per_frame: usize,
    frame_buffer: Vec<f32>,
    state: VadState,
    total_samples: u64,
    onset_count: u32,
    silence_samples: u64,
    speech_start_sample: Option<u64>,
    last_voice_end_sample: Option<u64>,
    noise_floor: f32,
}

impl VoiceActivityDetector {
    pub fn new(sample_rate: u32, config: VadConfig) -> Self {
        let sample_rate = sample_rate.max(1);
        let samples_per_frame =
            ((sample_rate as u64 * config.frame_ms.max(1) as u64) / 1000).max(1) as usize;
        Self {
            sample_rate,
            config,
            samples_per_frame,
            frame_buffer: Vec::with_capacity(samples_per_frame),
            state: VadState::WaitingForSpeech,
            total_samples: 0,
            onset_count: 0,
            silence_samples: 0,
            speech_start_sample: None,
            last_voice_end_sample: None,
            noise_floor: 0.001,
        }
    }

    pub fn config(&self) -> VadConfig {
        self.config
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn elapsed_samples(&self) -> u64 {
        self.total_samples
    }

    pub fn is_finished(&self) -> bool {
        self.state == VadState::Finished
    }

    pub fn speech_started(&self) -> bool {
        self.speech_start_sample.is_some()
    }

    /// Returns the retained utterance bounds `[start, end)` in samples from
    /// the start of post-wake capture. The trailing silence is trimmed.
    pub fn speech_bounds(&self) -> Option<(usize, usize)> {
        let start = self.speech_start_sample? as usize;
        let end = self.last_voice_end_sample? as usize;
        (end > start).then_some((start, end))
    }

    fn samples_for_ms(&self, ms: u32) -> u64 {
        ((self.sample_rate as u64 * ms as u64) / 1000).max(1)
    }

    fn finish(&mut self) -> Option<VadEvent> {
        self.state = VadState::Finished;
        None
    }

    /// Feeds one mono sample. Returns an event at frame boundaries when a
    /// threshold is crossed.
    pub fn push_sample(&mut self, sample: f32) -> Option<VadEvent> {
        if self.state == VadState::Finished {
            return None;
        }
        self.frame_buffer.push(sample);
        if self.frame_buffer.len() < self.samples_per_frame {
            return None;
        }

        let frame_len = self.frame_buffer.len() as u64;
        let frame_start = self.total_samples;
        self.total_samples += frame_len;
        let rms = frame_rms(&self.frame_buffer);
        self.frame_buffer.clear();

        let speech_threshold = self.config.speech_rms_threshold.max(self.noise_floor * 2.5);
        let voiced = rms >= speech_threshold;

        match self.state {
            VadState::WaitingForSpeech => {
                if !voiced {
                    // Quiet frames slowly raise the local noise estimate so a
                    // steady low-level room noise never becomes speech.
                    self.noise_floor = (self.noise_floor * 0.99 + rms * 0.01)
                        .min(self.config.speech_rms_threshold);
                }
                if voiced {
                    self.onset_count += 1;
                } else {
                    self.onset_count = 0;
                }
                if self.onset_count >= self.config.onset_frames.max(1) {
                    let onset_frames = self.onset_count as u64;
                    let speech_start = frame_start.saturating_sub((onset_frames - 1) * frame_len);
                    self.speech_start_sample = Some(speech_start);
                    self.last_voice_end_sample = Some(self.total_samples);
                    self.silence_samples = 0;
                    self.state = VadState::Speaking;
                    return Some(VadEvent::SpeechStarted);
                }
                if self.total_samples >= self.samples_for_ms(self.config.start_timeout_ms) {
                    self.state = VadState::Finished;
                    return Some(VadEvent::NoSpeech);
                }
                None
            }
            VadState::Speaking => {
                if self.total_samples >= self.samples_for_ms(self.config.max_utterance_ms) {
                    self.state = VadState::Finished;
                    return Some(VadEvent::UtteranceTimeout);
                }
                if voiced {
                    self.last_voice_end_sample = Some(self.total_samples);
                    self.silence_samples = 0;
                } else {
                    self.silence_samples += frame_len;
                    if self.silence_samples >= self.samples_for_ms(self.config.silence_timeout_ms) {
                        self.state = VadState::Finished;
                        return Some(VadEvent::UtteranceComplete);
                    }
                }
                None
            }
            VadState::Finished => self.finish(),
        }
    }
}

fn frame_rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    (sum / samples.len() as f32).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    // 1000 Hz keeps the time-based tests small and fast.
    const RATE: u32 = 1_000;

    fn fast_config() -> VadConfig {
        VadConfig {
            frame_ms: 20,
            start_timeout_ms: 500,
            silence_timeout_ms: 200,
            max_utterance_ms: 1_000,
            speech_rms_threshold: 0.02,
            onset_frames: 2,
        }
    }

    fn speech_samples(count: usize) -> Vec<f32> {
        (0..count)
            .map(|i| (i as f32 / RATE as f32 * 220.0 * TAU).sin() * 0.3)
            .collect()
    }

    fn noise_samples(count: usize, seed: u32) -> Vec<f32> {
        let mut state = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (0..count)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ((state >> 9) as f32 / (1u32 << 23) as f32 - 0.5) * 0.02
            })
            .collect()
    }

    fn run(detector: &mut VoiceActivityDetector, samples: &[f32]) -> Vec<VadEvent> {
        samples
            .iter()
            .filter_map(|sample| detector.push_sample(*sample))
            .collect()
    }

    #[test]
    fn silence_waits_then_reports_no_speech_without_speech_start() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let zeros = vec![0.0f32; 600];
        assert_eq!(run(&mut detector, &zeros), vec![VadEvent::NoSpeech]);
        assert!(!detector.speech_started());
        assert_eq!(detector.speech_bounds(), None);
    }

    #[test]
    fn steady_noise_is_not_treated_as_speech() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let noise = noise_samples(600, 7);
        assert_eq!(run(&mut detector, &noise), vec![VadEvent::NoSpeech]);
        assert_eq!(detector.speech_bounds(), None);
    }

    #[test]
    fn speech_then_trailing_silence_completes_with_speech_bounds() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let mut samples = vec![0.0f32; 100];
        samples.extend(speech_samples(200));
        samples.extend(vec![0.0f32; 240]);
        let events = run(&mut detector, &samples);
        assert_eq!(
            events,
            vec![VadEvent::SpeechStarted, VadEvent::UtteranceComplete]
        );
        let (start, end) = detector.speech_bounds().unwrap();
        assert!(start >= 100);
        assert!(end <= 300);
        assert!(end > start);
    }

    #[test]
    fn short_pause_does_not_end_the_utterance() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let mut samples = speech_samples(100);
        samples.extend(vec![0.0f32; 120]); // shorter than 200 ms silence timeout
        samples.extend(speech_samples(100));
        samples.extend(vec![0.0f32; 240]);
        let events = run(&mut detector, &samples);
        assert_eq!(
            events,
            vec![VadEvent::SpeechStarted, VadEvent::UtteranceComplete]
        );
        let (_, end) = detector.speech_bounds().unwrap();
        assert!(
            end > 280,
            "second speech segment must be inside the same utterance"
        );
    }

    #[test]
    fn long_speech_times_out_and_never_completes() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let long = speech_samples(1_200);
        let events = run(&mut detector, &long);
        assert_eq!(
            events,
            vec![VadEvent::SpeechStarted, VadEvent::UtteranceTimeout]
        );
    }

    #[test]
    fn single_loud_impulse_is_not_speech() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let mut samples = vec![0.0f32; 50];
        samples.push(0.8);
        samples.extend(vec![0.0f32; 550]);
        let events = run(&mut detector, &samples);
        assert!(!events.contains(&VadEvent::SpeechStarted));
        assert_eq!(events, vec![VadEvent::NoSpeech]);
    }

    #[test]
    fn default_threshold_detects_quiet_speech_but_not_room_noise() {
        let mut detector = VoiceActivityDetector::new(16_000, VadConfig::default());
        let mut samples: Vec<f32> = vec![0.0; 4_800];
        let quiet_speech: Vec<f32> = (0..6_400)
            .map(|i| (i as f32 / 16_000.0 * 220.0 * TAU).sin() * 0.018)
            .collect();
        samples.extend(quiet_speech);
        samples.extend(vec![0.0; 4_800]);
        let events = run(&mut detector, &samples);
        assert!(events.contains(&VadEvent::SpeechStarted));

        let mut noise_detector = VoiceActivityDetector::new(16_000, VadConfig::default());
        let room_noise: Vec<f32> = (0..16_000)
            .map(|i| {
                let t = i as f32 / 16_000.0;
                (t * 60.0 * TAU).sin() * 0.006
            })
            .collect();
        let events = run(&mut noise_detector, &room_noise);
        assert!(!events.contains(&VadEvent::SpeechStarted));
    }

    #[test]
    fn speech_after_start_timeout_is_not_accepted() {
        let mut detector = VoiceActivityDetector::new(RATE, fast_config());
        let mut samples = vec![0.0f32; 500];
        samples.extend(speech_samples(200));
        let events = run(&mut detector, &samples);
        assert_eq!(events, vec![VadEvent::NoSpeech]);
    }
}
