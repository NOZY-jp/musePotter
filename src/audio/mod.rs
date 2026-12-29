//! Audio capture, shared frame pipeline, and bounded queue.

pub mod capture;
pub mod pipeline;
pub mod queue;
pub mod vad;

pub use capture::{
    default_input_format, default_input_format_for, input_device_names, record_clip, AudioCapture,
    AudioEvent, AudioFault, CaptureCommand, CaptureSettings, RecordedClip,
};
pub use pipeline::{PipelineEvent, UtteranceRecorder, WakeAudioPipeline};
pub use queue::{BoundedSampleQueue, PopResult};
pub use vad::{VadConfig, VadEvent, VoiceActivityDetector};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

impl AudioFormat {
    pub fn mono16k() -> Self {
        Self {
            sample_rate: 16_000,
            channels: 1,
        }
    }
}

/// Lowest input amplitude shown on the 0..=1 recording meter (-48 dBFS).
pub const METER_FLOOR_DB: f32 = -48.0;
/// Amplitude that fills the meter; leaves headroom below full scale.
pub const METER_CEILING_DB: f32 = -6.0;

/// Maps a normalized sample amplitude to a 0..=1 meter level using a
/// logarithmic dBFS scale so typical microphone speech is clearly visible.
pub fn meter_level(amplitude: f32) -> f32 {
    if amplitude <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * amplitude.clamp(0.0, 1.0).log10();
    ((db - METER_FLOOR_DB) / (METER_CEILING_DB - METER_FLOOR_DB)).clamp(0.0, 1.0)
}

/// Smooths a live meter reading in the normalized 0..=1 domain with a quick
/// attack and a short decay, so steady speech keeps the indicator alive.
pub fn smooth_meter_level(previous: f32, peak: f32) -> f32 {
    let previous = previous.clamp(0.0, 1.0);
    let target = meter_level(peak);
    if target >= previous {
        previous + (target - previous) * 0.55
    } else {
        previous * 0.82
    }
}

/// Downmixes interleaved samples to mono by averaging each frame.
pub fn downmix_to_mono(interleaved: &[f32], channels: u16, out: &mut Vec<f32>) {
    if channels <= 1 {
        out.extend_from_slice(interleaved);
        return;
    }
    let channels = channels as usize;
    out.extend(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().copied().sum::<f32>() / channels as f32),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn downmixes_stereo_to_mono() {
        let mut out = Vec::new();
        downmix_to_mono(&[1.0, 3.0, 2.0, 4.0, -1.0, 1.0], 2, &mut out);
        assert_eq!(out, vec![2.0, 3.0, 0.0]);
    }

    #[test]
    fn mono_passthrough() {
        let mut out = Vec::new();
        downmix_to_mono(&[0.25, -0.5], 1, &mut out);
        assert_eq!(out, vec![0.25, -0.5]);
    }

    #[test]
    fn meter_level_uses_audible_dbfs_range() {
        assert_eq!(meter_level(0.0), 0.0);
        assert_eq!(meter_level(0.001), 0.0);
        assert!(meter_level(0.005) > 0.0);
        assert!(meter_level(0.02) > 0.25);
        assert!(meter_level(0.05) > 0.45);
        assert!(meter_level(0.1) > 0.6);
        assert!(meter_level(0.5) > 0.9);
        assert_eq!(meter_level(1.0), 1.0);
        assert!(meter_level(0.05) > meter_level(0.01));
        assert!(meter_level(0.02) > meter_level(0.005));
    }

    #[test]
    fn meter_smoothing_attacks_fast_and_decays_steadily() {
        let attacked = smooth_meter_level(0.0, 0.05);
        assert!(attacked > 0.2);
        assert!(smooth_meter_level(0.0, 0.0) == 0.0);
        let decayed = smooth_meter_level(attacked, 0.0);
        assert!(decayed < attacked);
        assert!(decayed > 0.0);
    }
}
