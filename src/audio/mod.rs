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
}
