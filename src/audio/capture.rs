//! Default microphone capture on a dedicated worker thread.
//!
//! The thread owns the cpal stream for its whole life. Control messages pause
//! or resume detection, cancel an utterance, or stop capture; stopping drops
//! the stream and releases the microphone. Waiting audio stays in the bounded
//! queue/pipeline memory only.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};

use crate::wakeword::WakeWordDetector;

use super::pipeline::{PipelineEvent, WakeAudioPipeline};
use super::queue::{BoundedSampleQueue, PopResult};
use super::vad::VadConfig;
use super::{downmix_to_mono, AudioFormat};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioFault {
    NoInputDevice,
    PermissionDenied,
    Unavailable,
    Disconnected,
    UnsupportedFormat(String),
    Backend(String),
    StartupTimeout,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AudioEvent {
    Wake(crate::wakeword::WakeEvent),
    SpeechStarted,
    UtteranceReady { samples: Vec<f32>, sample_rate: u32 },
    NoSpeech,
    UtteranceTimeout,
    Overflow,
    Fault(AudioFault),
}

#[derive(Debug, Clone, Copy)]
pub enum CaptureCommand {
    PauseDetection,
    ResumeDetection,
    CancelUtterance,
    Stop,
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureSettings {
    pub vad: VadConfig,
    pub queue_seconds: f32,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            vad: VadConfig::default(),
            queue_seconds: 5.0,
        }
    }
}

pub struct AudioCapture {
    info: AudioFormat,
    commands: Sender<CaptureCommand>,
    join: Option<JoinHandle<()>>,
}

fn select_input_device(host: &cpal::Host, name: Option<&str>) -> Option<cpal::Device> {
    match name {
        None => host.default_input_device(),
        Some(wanted) => host
            .input_devices()
            .ok()?
            .find(|device| device.name().ok().as_deref() == Some(wanted)),
    }
}

/// Lists usable microphone names for the simple settings choice.
pub fn input_device_names() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    let mut names: Vec<String> = devices
        .filter_map(|device| device.name().ok())
        .filter(|name| !name.trim().is_empty())
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Queries a microphone format before constructing a detector.
pub fn default_input_format() -> Result<AudioFormat, AudioFault> {
    default_input_format_for(None)
}

pub fn default_input_format_for(device_name: Option<&str>) -> Result<AudioFormat, AudioFault> {
    let host = cpal::default_host();
    let device = select_input_device(&host, device_name).ok_or(AudioFault::NoInputDevice)?;
    let supported = device
        .default_input_config()
        .map_err(map_default_config_error)?;
    Ok(AudioFormat {
        sample_rate: supported.sample_rate().0,
        channels: supported.channels(),
    })
}

impl AudioCapture {
    pub fn start_default_input(
        detector: WakeWordDetector,
        events: Sender<AudioEvent>,
    ) -> Result<Self, AudioFault> {
        Self::start_default_input_with(detector, events, CaptureSettings::default())
    }

    pub fn start_default_input_with(
        detector: WakeWordDetector,
        events: Sender<AudioEvent>,
        settings: CaptureSettings,
    ) -> Result<Self, AudioFault> {
        Self::start_input_with_device(detector, events, settings, None)
    }

    pub fn start_input_with_device(
        detector: WakeWordDetector,
        events: Sender<AudioEvent>,
        settings: CaptureSettings,
        device_name: Option<&str>,
    ) -> Result<Self, AudioFault> {
        let device_name = device_name.map(str::to_string);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<AudioFormat, AudioFault>>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<CaptureCommand>();

        let join = thread::Builder::new()
            .name("muse-potter-audio".to_string())
            .spawn(move || {
                run_capture_thread(detector, events, settings, device_name, cmd_rx, ready_tx);
            })
            .map_err(|err| AudioFault::Backend(err.to_string()))?;

        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(info)) => Ok(Self {
                info,
                commands: cmd_tx,
                join: Some(join),
            }),
            Ok(Err(fault)) => {
                let _ = join.join();
                Err(fault)
            }
            Err(RecvTimeoutError::Timeout) => {
                let _ = cmd_tx.send(CaptureCommand::Stop);
                let _ = join.join();
                Err(AudioFault::StartupTimeout)
            }
            Err(RecvTimeoutError::Disconnected) => {
                let _ = join.join();
                Err(AudioFault::Backend(
                    "audio worker stopped before becoming ready".to_string(),
                ))
            }
        }
    }

    pub fn info(&self) -> AudioFormat {
        self.info
    }

    pub fn pause_detection(&self) {
        let _ = self.send(CaptureCommand::PauseDetection);
    }

    pub fn resume_detection(&self) {
        let _ = self.send(CaptureCommand::ResumeDetection);
    }

    pub fn cancel_utterance(&self) {
        let _ = self.send(CaptureCommand::CancelUtterance);
    }

    fn send(&self, command: CaptureCommand) -> Result<(), SendError<CaptureCommand>> {
        self.commands.send(command)
    }

    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if let Some(join) = self.join.take() {
            let _ = self.commands.send(CaptureCommand::Stop);
            let _ = join.join();
        }
    }
}

impl Drop for AudioCapture {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn run_capture_thread(
    detector: WakeWordDetector,
    events: Sender<AudioEvent>,
    settings: CaptureSettings,
    device_name: Option<String>,
    commands: Receiver<CaptureCommand>,
    ready: Sender<Result<AudioFormat, AudioFault>>,
) {
    let host = cpal::default_host();
    let Some(device) = select_input_device(&host, device_name.as_deref()) else {
        let _ = ready.send(Err(AudioFault::NoInputDevice));
        return;
    };
    let supported = match device.default_input_config() {
        Ok(config) => config,
        Err(err) => {
            let _ = ready.send(Err(map_default_config_error(err)));
            return;
        }
    };
    let format = AudioFormat {
        sample_rate: supported.sample_rate().0,
        channels: supported.channels(),
    };
    let config: cpal::StreamConfig = supported.config();

    let channels = format.channels.max(1);
    let raw_capacity =
        ((format.sample_rate as f64 * channels as f64 * settings.queue_seconds.max(0.5) as f64)
            .ceil() as usize)
            .max(256);
    let capacity = align_sample_count(raw_capacity, channels);
    let pop_limit = align_sample_count(4096, channels);
    let queue = Arc::new(BoundedSampleQueue::new(capacity));
    let fault_slot: Arc<Mutex<Option<AudioFault>>> = Arc::new(Mutex::new(None));

    let build_result = match supported.sample_format() {
        cpal::SampleFormat::F32 => {
            build_input_stream::<f32>(&device, &config, queue.clone(), fault_slot.clone())
        }
        cpal::SampleFormat::I16 => {
            build_input_stream::<i16>(&device, &config, queue.clone(), fault_slot.clone())
        }
        cpal::SampleFormat::U16 => {
            build_input_stream::<u16>(&device, &config, queue.clone(), fault_slot.clone())
        }
        cpal::SampleFormat::I32 => {
            build_input_stream::<i32>(&device, &config, queue.clone(), fault_slot.clone())
        }
        other => Err(AudioFault::UnsupportedFormat(other.to_string())),
    };

    let stream = match build_result {
        Ok(stream) => stream,
        Err(fault) => {
            let _ = ready.send(Err(fault));
            return;
        }
    };

    if let Err(err) = stream.play() {
        let _ = ready.send(Err(map_play_error(err)));
        return;
    }

    if ready.send(Ok(format)).is_err() {
        return;
    }

    let mut pipeline = WakeAudioPipeline::new(detector, format, settings.vad);
    let mut reported_overflow = 0u64;

    loop {
        loop {
            match commands.try_recv() {
                Ok(CaptureCommand::PauseDetection) => pipeline.pause_detection(),
                Ok(CaptureCommand::ResumeDetection) => pipeline.resume_detection(),
                Ok(CaptureCommand::CancelUtterance) => pipeline.cancel_utterance(),
                Ok(CaptureCommand::Stop) => {
                    drop(stream);
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    drop(stream);
                    return;
                }
            }
        }

        let fault = fault_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(fault) = fault {
            let _ = events.send(AudioEvent::Fault(fault));
            drop(stream);
            return;
        }

        match queue.pop(pop_limit, Duration::from_millis(20)) {
            PopResult::Samples(samples) => {
                let overflow = queue.overflow_count();
                if overflow > reported_overflow {
                    reported_overflow = overflow;
                    let _ = events.send(AudioEvent::Overflow);
                }
                for event in process_capture_samples(&mut pipeline, &samples) {
                    let outgoing = match event {
                        PipelineEvent::Wake(wake) => AudioEvent::Wake(wake),
                        PipelineEvent::SpeechStarted => AudioEvent::SpeechStarted,
                        PipelineEvent::UtteranceReady {
                            samples,
                            sample_rate,
                        } => AudioEvent::UtteranceReady {
                            samples,
                            sample_rate,
                        },
                        PipelineEvent::NoSpeech => AudioEvent::NoSpeech,
                        PipelineEvent::UtteranceTimeout => AudioEvent::UtteranceTimeout,
                    };
                    let _ = events.send(outgoing);
                }
            }
            PopResult::Timeout => {}
            PopResult::Closed => {
                drop(stream);
                return;
            }
        }
    }
}

/// Rounds a preferred sample count to a whole number of interleaved frames.
/// This keeps pops and queue capacity on channel boundaries for 3/5/6/7-channel
/// devices, while the pipeline also carries any partial frame across calls.
fn align_sample_count(preferred: usize, channels: u16) -> usize {
    let channels = channels.max(1) as usize;
    (preferred / channels).max(1) * channels
}

fn process_capture_samples<D: crate::wakeword::WakeDetector>(
    pipeline: &mut WakeAudioPipeline<D>,
    samples: &[f32],
) -> Vec<PipelineEvent> {
    // Capture callbacks deliver interleaved device samples; downmix in one
    // shared place before detection, recording, and VAD.
    pipeline.push_interleaved(samples)
}

fn build_input_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    queue: Arc<BoundedSampleQueue>,
    fault_slot: Arc<Mutex<Option<AudioFault>>>,
) -> Result<cpal::Stream, AudioFault>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let err_fn = stream_error_handler(fault_slot);
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                queue.push_iter(data.iter().map(|sample| f32::from_sample(*sample)));
            },
            err_fn,
            None,
        )
        .map_err(map_build_error)
}

fn stream_error_handler(
    fault_slot: Arc<Mutex<Option<AudioFault>>>,
) -> impl FnMut(cpal::StreamError) + Send + 'static {
    move |err: cpal::StreamError| {
        let fault = map_stream_error(err);
        let mut slot = fault_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            *slot = Some(fault);
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecordedClip {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Records one short mono clip from the chosen microphone. The stream is
/// dropped before returning, releasing the microphone; nothing is written to
/// disk here.
pub fn record_clip(
    device_name: Option<&str>,
    duration: Duration,
    level: Option<Arc<AtomicU32>>,
) -> Result<RecordedClip, AudioFault> {
    let host = cpal::default_host();
    let device = select_input_device(&host, device_name).ok_or(AudioFault::NoInputDevice)?;
    let supported = device
        .default_input_config()
        .map_err(map_default_config_error)?;
    let format = AudioFormat {
        sample_rate: supported.sample_rate().0,
        channels: supported.channels().max(1),
    };
    let config: cpal::StreamConfig = supported.config();
    let collected: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::new()));
    let fault_slot: Arc<Mutex<Option<AudioFault>>> = Arc::new(Mutex::new(None));
    let level = level.unwrap_or_else(|| Arc::new(AtomicU32::new(0)));

    let build_result = match supported.sample_format() {
        cpal::SampleFormat::F32 => build_collect_stream::<f32>(
            &device,
            &config,
            collected.clone(),
            fault_slot.clone(),
            level,
        ),
        cpal::SampleFormat::I16 => build_collect_stream::<i16>(
            &device,
            &config,
            collected.clone(),
            fault_slot.clone(),
            level,
        ),
        cpal::SampleFormat::U16 => build_collect_stream::<u16>(
            &device,
            &config,
            collected.clone(),
            fault_slot.clone(),
            level,
        ),
        cpal::SampleFormat::I32 => build_collect_stream::<i32>(
            &device,
            &config,
            collected.clone(),
            fault_slot.clone(),
            level,
        ),
        other => Err(AudioFault::UnsupportedFormat(other.to_string())),
    };
    let stream = build_result?;
    stream.play().map_err(map_play_error)?;
    thread::sleep(duration);
    drop(stream);
    if let Some(fault) = fault_slot
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone()
    {
        return Err(fault);
    }
    let interleaved = collected
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    let mut mono = Vec::new();
    downmix_to_mono(&interleaved, format.channels, &mut mono);
    Ok(RecordedClip {
        samples: mono,
        sample_rate: format.sample_rate,
        channels: format.channels,
    })
}

fn build_collect_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    collected: Arc<Mutex<Vec<f32>>>,
    fault_slot: Arc<Mutex<Option<AudioFault>>>,
    level: Arc<AtomicU32>,
) -> Result<cpal::Stream, AudioFault>
where
    T: SizedSample + Sample,
    f32: FromSample<T>,
{
    let err_fn = stream_error_handler(fault_slot);
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                let mut peak = 0.0f32;
                let mut buffer = collected
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                buffer.reserve(data.len());
                for sample in data {
                    let value = f32::from_sample(*sample);
                    peak = peak.max(value.abs());
                    buffer.push(value);
                }
                drop(buffer);
                let previous = f32::from_bits(level.load(Ordering::Relaxed));
                let smoothed = (previous * 0.65 + peak.clamp(0.0, 1.0) * 0.35).clamp(0.0, 1.0);
                level.store(smoothed.to_bits(), Ordering::Relaxed);
            },
            err_fn,
            None,
        )
        .map_err(map_build_error)
}

fn classify_backend_message(message: &str) -> AudioFault {
    let lower = message.to_ascii_lowercase();
    if lower.contains("permission")
        || lower.contains("access denied")
        || lower.contains("denied")
        || lower.contains("not allowed")
        || lower.contains("0x80070005")
        || lower.contains("e_accessdenied")
    {
        AudioFault::PermissionDenied
    } else {
        AudioFault::Backend(message.to_string())
    }
}

fn map_default_config_error(err: cpal::DefaultStreamConfigError) -> AudioFault {
    match err {
        cpal::DefaultStreamConfigError::DeviceNotAvailable => AudioFault::Unavailable,
        cpal::DefaultStreamConfigError::StreamTypeNotSupported => {
            AudioFault::UnsupportedFormat(err.to_string())
        }
        cpal::DefaultStreamConfigError::BackendSpecific { err } => {
            classify_backend_message(&err.to_string())
        }
    }
}

fn map_build_error(err: cpal::BuildStreamError) -> AudioFault {
    match err {
        cpal::BuildStreamError::DeviceNotAvailable => AudioFault::Unavailable,
        cpal::BuildStreamError::StreamConfigNotSupported
        | cpal::BuildStreamError::InvalidArgument
        | cpal::BuildStreamError::StreamIdOverflow => {
            AudioFault::UnsupportedFormat(err.to_string())
        }
        cpal::BuildStreamError::BackendSpecific { err } => {
            classify_backend_message(&err.to_string())
        }
    }
}

fn map_play_error(err: cpal::PlayStreamError) -> AudioFault {
    match err {
        cpal::PlayStreamError::DeviceNotAvailable => AudioFault::Unavailable,
        cpal::PlayStreamError::BackendSpecific { err } => {
            classify_backend_message(&err.to_string())
        }
    }
}

fn map_stream_error(err: cpal::StreamError) -> AudioFault {
    match err {
        cpal::StreamError::DeviceNotAvailable => AudioFault::Disconnected,
        cpal::StreamError::BackendSpecific { err } => {
            let message = err.to_string();
            match classify_backend_message(&message) {
                AudioFault::PermissionDenied => AudioFault::PermissionDenied,
                _ => AudioFault::Disconnected,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_permission_failures() {
        assert_eq!(
            classify_backend_message("Permission denied while opening microphone"),
            AudioFault::PermissionDenied
        );
        assert_eq!(
            classify_backend_message("HRESULT 0x80070005"),
            AudioFault::PermissionDenied
        );
        assert!(matches!(
            classify_backend_message("device busy"),
            AudioFault::Backend(_)
        ));
    }

    #[test]
    fn capture_chunk_and_queue_sizes_stay_on_channel_boundaries() {
        for channels in [1u16, 2, 3, 5, 6, 7] {
            let pop_limit = align_sample_count(4096, channels);
            assert_eq!(pop_limit % channels as usize, 0, "channels={channels}");
            assert!(pop_limit <= 4096, "channels={channels}");
            assert!(pop_limit > 4096 - channels as usize, "channels={channels}");
            let capacity = align_sample_count(1000, channels);
            assert_eq!(capacity % channels as usize, 0, "channels={channels}");
            assert!(capacity <= 1000, "channels={channels}");
            assert!(capacity > 1000 - channels as usize, "channels={channels}");
        }
    }

    #[test]
    fn capture_path_downmixes_stereo_into_mono_utterance() {
        use crate::audio::vad::VadConfig;
        use crate::wakeword::{WakeDetector, WakeEvent};
        struct MockDetector;
        impl WakeDetector for MockDetector {
            fn frame_len(&self) -> usize {
                2
            }
            fn process_frame(&mut self, frame: &[f32]) -> Option<WakeEvent> {
                frame.iter().any(|sample| *sample > 0.9).then(|| WakeEvent {
                    name: "mock".to_string(),
                    score: 1.0,
                })
            }
            fn pause(&mut self) {}
            fn resume(&mut self) {}
        }
        let mut pipeline = WakeAudioPipeline::new(
            MockDetector,
            AudioFormat {
                sample_rate: 100,
                channels: 2,
            },
            VadConfig {
                frame_ms: 10,
                start_timeout_ms: 500,
                silence_timeout_ms: 20,
                max_utterance_ms: 1_000,
                speech_rms_threshold: 0.02,
                onset_frames: 1,
            },
        );
        let events = process_capture_samples(&mut pipeline, &[0.2, 0.2, 1.0, 1.0]);
        assert!(matches!(events[0], PipelineEvent::Wake(_)));
        let events = process_capture_samples(&mut pipeline, &[0.4, 0.6, 0.4, 0.6]);
        assert!(matches!(events[0], PipelineEvent::SpeechStarted));
        let events = process_capture_samples(&mut pipeline, &[0.0, 0.0, 0.0, 0.0]);
        let ready = events
            .iter()
            .find_map(|event| match event {
                PipelineEvent::UtteranceReady { samples, .. } => Some(samples.clone()),
                _ => None,
            })
            .expect("utterance ready");
        assert_eq!(ready, vec![0.5, 0.5]);
    }

    #[test]
    fn maps_disconnect_errors() {
        assert_eq!(
            map_stream_error(cpal::StreamError::DeviceNotAvailable),
            AudioFault::Disconnected
        );
        assert_eq!(
            map_play_error(cpal::PlayStreamError::DeviceNotAvailable),
            AudioFault::Unavailable
        );
        assert_eq!(
            map_build_error(cpal::BuildStreamError::DeviceNotAvailable),
            AudioFault::Unavailable
        );
    }
}
