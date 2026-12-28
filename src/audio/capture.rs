//! Default microphone capture on a dedicated worker thread.
//!
//! The thread owns the cpal stream for its whole life. Control messages pause
//! or resume detection, cancel an utterance, or stop capture; stopping drops
//! the stream and releases the microphone. Waiting audio stays in the bounded
//! queue/pipeline memory only.

use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SizedSample};

use crate::wakeword::WakeWordDetector;

use super::pipeline::{PipelineEvent, WakeAudioPipeline};
use super::queue::{BoundedSampleQueue, PopResult};
use super::AudioFormat;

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
    UtteranceFull,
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
    pub pre_roll_secs: f32,
    pub max_utterance_secs: f32,
    pub queue_seconds: f32,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            pre_roll_secs: 1.5,
            max_utterance_secs: 60.0,
            queue_seconds: 5.0,
        }
    }
}

pub struct AudioCapture {
    info: AudioFormat,
    commands: Sender<CaptureCommand>,
    join: Option<JoinHandle<()>>,
}

/// Queries the default microphone format before constructing a detector.
pub fn default_input_format() -> Result<AudioFormat, AudioFault> {
    let host = cpal::default_host();
    let device = host
        .default_input_device()
        .ok_or(AudioFault::NoInputDevice)?;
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
        let (ready_tx, ready_rx) = mpsc::channel::<Result<AudioFormat, AudioFault>>();
        let (cmd_tx, cmd_rx) = mpsc::channel::<CaptureCommand>();

        let join = thread::Builder::new()
            .name("muse-potter-audio".to_string())
            .spawn(move || {
                run_capture_thread(detector, events, settings, cmd_rx, ready_tx);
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
    commands: Receiver<CaptureCommand>,
    ready: Sender<Result<AudioFormat, AudioFault>>,
) {
    let host = cpal::default_host();
    let Some(device) = host.default_input_device() else {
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

    let capacity = ((format.sample_rate as f64
        * format.channels as f64
        * settings.queue_seconds.max(0.5) as f64)
        .ceil() as usize)
        .max(256);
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

    let mut pipeline = WakeAudioPipeline::new(
        detector,
        format,
        settings.pre_roll_secs,
        settings.max_utterance_secs,
    );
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

        match queue.pop(4096, Duration::from_millis(20)) {
            PopResult::Samples(samples) => {
                let overflow = queue.overflow_count();
                if overflow > reported_overflow {
                    reported_overflow = overflow;
                    let _ = events.send(AudioEvent::Overflow);
                }
                for event in pipeline.push_mono(&samples) {
                    let outgoing = match event {
                        PipelineEvent::Wake(wake) => AudioEvent::Wake(wake),
                        PipelineEvent::UtteranceFull => AudioEvent::UtteranceFull,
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
    let err_fn = move |err: cpal::StreamError| {
        let fault = map_stream_error(err);
        let mut slot = fault_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            *slot = Some(fault);
        }
    };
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
