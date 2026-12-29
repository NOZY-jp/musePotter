//! egui/eframe application shell.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Layout, RichText};

use crate::attach::{AttachmentConfig, AttachmentController};
use crate::audio::{
    default_input_format_for, input_device_names, record_clip, AudioCapture, AudioEvent,
    AudioFault, CaptureSettings, RecordedClip,
};
use crate::flow::{FlowConfig, FlowStage, FlowStatus, VoiceFlow};
use crate::fonts;
use crate::launcher::backend::{KeySender, SystemKeySender};
use crate::launcher::presence::{MusePreparation, MusePreparationConfig};
use crate::launcher::shortcuts::ShortcutStatus;
use crate::launcher::MuseLauncher;
use crate::onboarding::{SetupChoice, WakeSetup, WakeSetupOrigin, WakeSetupStage};
use crate::session::SessionState;
use crate::settings::{AppSettings, MicrophoneChoice, Sensitivity, SettingsStore, WakeWordChoice};
use crate::temp_audio::TempRecordingStore;
use crate::text;
use crate::tray::{TrayHost, TrayMenuAction, TrayModel, TrayStatus};
use crate::ui;
use crate::wakeword::{WakeWordAsset, WakeWordConfig, WakeWordDetector};
use crate::wakeword_profile::{WakeWordProfileStore, RECORD_CLIP_MS};

#[derive(Debug, Clone, Default)]
pub struct AppOptions {
    pub wakeword: Option<PathBuf>,
    pub dev_mode: bool,
    pub dev_auto_send: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AudioMode {
    None,
    Wake,
    Trial,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum WakeRuntime {
    Ready,
    MissingDefault,
    MissingCustom,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsRow {
    Wake,
    Microphone,
    Sensitivity,
    AutoSend,
    SendDelay,
    Startup,
    Shortcut,
}

enum SettingsAction {
    Change { row: SettingsRow, next: AppSettings },
    OpenChangeWake,
    RerecordWake,
    TrialWake,
    StartDeleteConfirm,
    ConfirmDelete,
    CancelDelete,
    CaptureShortcut,
    Close,
}

enum SetupAction {
    ChooseDefault,
    ChooseCustom,
    StartClip,
    TryCustom,
    BackToRecording,
    BackToListening,
    StartUsing,
    Abandon,
    SelectMicrophone(MicrophoneChoice),
}

enum MainAction {
    Cancel,
    Pause,
    Resume,
    OpenSettings,
    OpenSettingsFromFault,
    DevOpenQuickAccess,
    DevMarkClosed,
}

#[derive(Debug, Clone)]
struct StatusSnapshot {
    tray: TrayStatus,
    title: String,
    detail: String,
    show_cancel: bool,
    show_pause: bool,
    show_resume: bool,
    show_settings_action: bool,
}

pub struct MusePotterApp {
    settings_store: SettingsStore,
    profile_store: WakeWordProfileStore,
    settings: AppSettings,
    flow: VoiceFlow,
    capture: Option<AudioCapture>,
    events_tx: Sender<AudioEvent>,
    events_rx: Receiver<AudioEvent>,
    audio_mode: AudioMode,
    wake_runtime: WakeRuntime,
    last_shortcut_refresh: Instant,
    status_note: Option<String>,
    audio_fault: Option<AudioFault>,
    dev_mode: bool,
    dev_auto_send: bool,
    cli_wakeword: Option<PathBuf>,
    setup: Option<WakeSetup>,
    setup_error: Option<String>,
    setup_clip_rx: Option<Receiver<Result<RecordedClip, AudioFault>>>,
    setup_clip_active: bool,
    setup_clip_started: Option<Instant>,
    setup_level: Arc<AtomicU32>,
    recording_started: Option<Instant>,
    show_settings: bool,
    settings_error_row: Option<SettingsRow>,
    settings_error_text: Option<String>,
    delete_confirm: bool,
    capturing_shortcut: bool,
    shortcut_note: Option<String>,
    input_devices: Vec<String>,
    tray: TrayModel,
    tray_host: TrayHost,
    theme_dark: bool,
    show_tray_hint: bool,
    hidden_to_tray: bool,
    quit_requested: bool,
    restore_pause_after_setup: bool,
}

impl MusePotterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, options: AppOptions) -> Self {
        fonts::install_japanese_font(&cc.egui_ctx);
        let theme_dark = ui::apply_theme(&cc.egui_ctx);

        // Remove only orphaned files from earlier runs (dead process or older
        // than a day); active files and unrelated files are left alone.
        let store = TempRecordingStore::in_system_temp()
            .unwrap_or_else(|_| TempRecordingStore::system_path());
        let _ = store.cleanup_stale(Duration::from_secs(24 * 60 * 60));

        let settings_store = SettingsStore::system();
        let settings = settings_store.load();
        let profile_store = WakeWordProfileStore::new(settings_store.dir().to_path_buf());
        let (events_tx, events_rx) = mpsc::channel();

        let flow = VoiceFlow::new(
            MuseLauncher::system(),
            AttachmentController::system(AttachmentConfig::default()),
            Box::new(SystemKeySender) as Box<dyn KeySender>,
            MusePreparation::system(MusePreparationConfig::default()),
            store,
            FlowConfig {
                auto_send: options.dev_auto_send || settings.auto_send,
                send_delay: Duration::from_secs(settings.send_delay_secs as u64),
                post_send_retention: Duration::from_secs(30),
            },
        );

        let input_devices = input_device_names();
        let first_run = !settings.onboarding_completed;
        let mut app = Self {
            settings_store,
            profile_store,
            settings: settings.clone(),
            flow,
            capture: None,
            events_tx,
            events_rx,
            audio_mode: AudioMode::None,
            wake_runtime: WakeRuntime::Ready,
            last_shortcut_refresh: Instant::now(),
            status_note: None,
            audio_fault: None,
            dev_mode: options.dev_mode || options.dev_auto_send,
            dev_auto_send: options.dev_auto_send,
            cli_wakeword: options.wakeword,
            setup: if first_run {
                Some(WakeSetup::new(WakeSetupOrigin::FirstRun))
            } else {
                None
            },
            setup_error: None,
            setup_clip_rx: None,
            setup_clip_active: false,
            setup_clip_started: None,
            setup_level: Arc::new(AtomicU32::new(0)),
            recording_started: None,
            show_settings: false,
            settings_error_row: None,
            settings_error_text: None,
            delete_confirm: false,
            capturing_shortcut: false,
            shortcut_note: None,
            input_devices,
            tray: TrayModel::new(),
            tray_host: TrayHost::start(),
            theme_dark,
            show_tray_hint: settings.onboarding_completed,
            hidden_to_tray: false,
            quit_requested: false,
            restore_pause_after_setup: false,
        };
        if app.setup.is_none() {
            app.restart_main_audio();
        }
        app
    }

    fn stop_audio(&mut self) {
        if let Some(capture) = self.capture.take() {
            capture.stop();
        }
        self.audio_mode = AudioMode::None;
        while self.events_rx.try_recv().is_ok() {}
    }

    fn start_audio_bytes(&mut self, bytes: &[u8], mode: AudioMode) -> bool {
        self.stop_audio();
        self.audio_fault = None;
        let format = match default_input_format_for(self.settings.microphone.selected_name()) {
            Ok(format) => format,
            Err(fault) => {
                self.audio_fault = Some(fault);
                return false;
            }
        };
        let tuning = self.settings.sensitivity.tuning();
        let mut detector = match WakeWordDetector::new(&WakeWordConfig {
            sample_rate: format.sample_rate as usize,
            channels: 1,
            threshold: tuning.threshold,
            avg_threshold: tuning.avg_threshold,
            ..WakeWordConfig::default()
        }) {
            Ok(detector) => detector,
            Err(_) => {
                self.wake_runtime = WakeRuntime::Failed;
                return false;
            }
        };
        let asset = match WakeWordAsset::from_buffer(bytes) {
            Ok(asset) => asset,
            Err(_) => {
                self.wake_runtime = WakeRuntime::Failed;
                return false;
            }
        };
        if detector.add_asset("wake", asset).is_err() {
            self.wake_runtime = WakeRuntime::Failed;
            return false;
        }
        match AudioCapture::start_input_with_device(
            detector,
            self.events_tx.clone(),
            CaptureSettings::default(),
            self.settings.microphone.selected_name(),
        ) {
            Ok(capture) => {
                self.capture = Some(capture);
                self.audio_mode = mode;
                self.audio_fault = None;
                self.wake_runtime = WakeRuntime::Ready;
                true
            }
            Err(fault) => {
                self.audio_fault = Some(fault);
                false
            }
        }
    }

    fn start_audio_for_choice(
        &mut self,
        choice: WakeWordChoice,
        override_bytes: Option<Vec<u8>>,
        mode: AudioMode,
    ) -> bool {
        self.stop_audio();
        let bytes = match override_bytes {
            Some(bytes) => Ok(bytes),
            None => self
                .profile_store
                .load_asset_bytes(choice, self.cli_wakeword.as_deref()),
        };
        match bytes {
            Ok(bytes) => self.start_audio_bytes(&bytes, mode),
            Err(err) => {
                self.wake_runtime = match err {
                    crate::wakeword_profile::WakeWordProfileError::MissingDefault => {
                        WakeRuntime::MissingDefault
                    }
                    crate::wakeword_profile::WakeWordProfileError::Read(_)
                        if choice == WakeWordChoice::Custom =>
                    {
                        WakeRuntime::MissingCustom
                    }
                    _ => WakeRuntime::Failed,
                };
                self.audio_fault = None;
                false
            }
        }
    }

    fn restart_main_audio(&mut self) {
        if !main_audio_allowed(self.setup.is_some(), self.flow.session_state()) {
            return;
        }
        if self.flow.session_state() == SessionState::Listening {
            // A microphone or wake-word change replaces the detector; do not
            // leave an old listening session active across that restart.
            self.flow.abort_session_for_setup();
        }
        let choice = self.settings.wake_word;
        self.start_audio_for_choice(choice, None, AudioMode::Wake);
    }

    fn begin_setup_from_settings(&mut self, setup: WakeSetup) {
        let was_paused = self.flow.session_state() == SessionState::Paused;
        self.flow.abort_session_for_setup();
        self.restore_pause_after_setup = was_paused;
        self.stop_audio();
        self.audio_fault = None;
        self.reset_clip();
        self.setup = Some(setup);
        self.setup_error = None;
        self.show_settings = false;
        self.delete_confirm = false;
        self.capturing_shortcut = false;
    }

    fn reset_clip(&mut self) {
        self.setup_clip_rx = None;
        self.setup_clip_active = false;
        self.setup_clip_started = None;
        self.setup_level.store(0, Ordering::Relaxed);
    }

    fn apply_detection_resume(&mut self) {
        if self.flow.take_detection_resume() {
            if let Some(capture) = &self.capture {
                capture.resume_detection();
            }
        }
    }

    fn drain_audio_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            match self.audio_mode {
                AudioMode::Trial => self.handle_trial_event(event),
                AudioMode::Wake => self.handle_wake_event(event),
                AudioMode::None => {}
            }
        }
    }

    fn handle_trial_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::Wake(_) => {
                if let Some(setup) = &mut self.setup {
                    if setup.on_trial_wake() {
                        if let Some(capture) = &self.capture {
                            capture.pause_detection();
                        }
                    }
                }
            }
            AudioEvent::Fault(fault) => {
                self.setup_error = Some(text::audio_fault_text(&fault).to_string());
                self.audio_fault = Some(fault);
                self.stop_audio();
            }
            _ => {}
        }
    }

    fn handle_wake_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::Wake(_) => {
                if self.flow.on_wake_detected() {
                    if let Some(capture) = &self.capture {
                        capture.pause_detection();
                    }
                    self.status_note = None;
                    self.recording_started = Some(Instant::now());
                }
            }
            AudioEvent::SpeechStarted => {
                self.flow.on_speech_started();
            }
            AudioEvent::UtteranceReady {
                samples,
                sample_rate,
            } => {
                self.flow.on_utterance_ready(&samples, sample_rate);
            }
            AudioEvent::NoSpeech => {
                self.flow.on_no_speech();
            }
            AudioEvent::UtteranceTimeout => {
                self.flow.on_utterance_timeout();
            }
            AudioEvent::Overflow => {
                self.status_note = Some(text::audio_overflow_text().to_string());
            }
            AudioEvent::Fault(fault) => {
                self.audio_fault = Some(fault);
                self.flow.on_audio_stopped();
                if let Some(capture) = self.capture.take() {
                    capture.stop();
                }
                self.audio_mode = AudioMode::None;
            }
        }
        self.apply_detection_resume();
    }

    fn drain_clip_event(&mut self) {
        let result = match &self.setup_clip_rx {
            Some(rx) => match rx.try_recv() {
                Ok(result) => Some(Ok(result)),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => None,
        };
        match result {
            Some(Ok(Ok(clip))) => {
                self.setup_clip_rx = None;
                self.setup_clip_active = false;
                self.setup_level.store(0, Ordering::Relaxed);
                if let Some(setup) = &mut self.setup {
                    if setup
                        .add_recording(&clip.samples, clip.sample_rate)
                        .is_some()
                    {
                        self.setup_error = None;
                    }
                }
            }
            Some(Ok(Err(fault))) => {
                self.setup_clip_rx = None;
                self.setup_clip_active = false;
                self.setup_level.store(0, Ordering::Relaxed);
                self.setup_error = Some(text::audio_fault_text(&fault).to_string());
            }
            Some(Err(())) => {
                self.setup_clip_rx = None;
                self.setup_clip_active = false;
                self.setup_level.store(0, Ordering::Relaxed);
                self.setup_error = Some(text::recording_failed_text().to_string());
            }
            None => {}
        }
    }

    fn start_setup_clip(&mut self) {
        if self.setup_clip_active {
            return;
        }
        self.stop_audio();
        self.setup_error = None;
        self.setup_level.store(0, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.setup_clip_rx = Some(rx);
        self.setup_clip_active = true;
        self.setup_clip_started = Some(Instant::now());
        let device = self.settings.microphone.selected_name().map(str::to_string);
        let level = self.setup_level.clone();
        std::thread::spawn(move || {
            let _ = tx.send(record_clip(
                device.as_deref(),
                Duration::from_millis(RECORD_CLIP_MS),
                Some(level),
            ));
        });
    }

    fn refresh_shortcut_if_due(&mut self) {
        if self.last_shortcut_refresh.elapsed() >= Duration::from_secs(1) {
            self.last_shortcut_refresh = Instant::now();
            self.flow.launcher_mut().refresh();
        }
    }

    fn status_snapshot(&self) -> StatusSnapshot {
        let mut snap = StatusSnapshot {
            tray: TrayStatus::Waiting,
            title: text::status_waiting_title().to_string(),
            detail: text::privacy_text().to_string(),
            show_cancel: false,
            show_pause: false,
            show_resume: false,
            show_settings_action: false,
        };

        if let Some(fault) = &self.audio_fault {
            snap.tray = match fault {
                AudioFault::PermissionDenied | AudioFault::NoInputDevice => {
                    TrayStatus::NeedsAttention
                }
                _ => TrayStatus::Error,
            };
            snap.title = match fault {
                AudioFault::PermissionDenied => text::microphone_permission_text().to_string(),
                AudioFault::NoInputDevice => text::microphone_not_connected_text().to_string(),
                _ => text::audio_fault_text(fault).to_string(),
            };
            snap.detail = text::audio_fault_text(fault).to_string();
            snap.show_settings_action = true;
            return snap;
        }

        match self.flow.session_state() {
            SessionState::Waiting => match self.flow.status() {
                FlowStatus::Idle => {
                    if self.wake_runtime != WakeRuntime::Ready {
                        snap.tray = TrayStatus::NeedsAttention;
                        snap.title = match self.wake_runtime {
                            WakeRuntime::MissingDefault => {
                                text::default_unavailable_text().to_string()
                            }
                            WakeRuntime::MissingCustom => {
                                text::custom_unavailable_text().to_string()
                            }
                            WakeRuntime::Failed => text::wakeword_setup_failed_text().to_string(),
                            WakeRuntime::Ready => unreachable!(),
                        };
                        snap.detail.clear();
                        snap.show_settings_action = true;
                    } else {
                        snap.tray = TrayStatus::Waiting;
                    }
                }
                FlowStatus::Sent => {
                    snap.tray = TrayStatus::Waiting;
                    snap.title = text::status_sent_now().to_string();
                    snap.detail = text::flow_status_text(FlowStatus::Sent).to_string();
                }
                FlowStatus::Cancelled => {
                    snap.tray = TrayStatus::Waiting;
                    snap.title = text::status_cancelled_now().to_string();
                    snap.detail.clear();
                }
                FlowStatus::SendUncertain => {
                    snap.tray = TrayStatus::Error;
                    snap.title = text::status_send_uncertain().to_string();
                    snap.detail = text::flow_status_text(FlowStatus::SendUncertain).to_string();
                }
                FlowStatus::TargetHasContent
                | FlowStatus::ClipboardConflict
                | FlowStatus::NoSpeech
                | FlowStatus::UtteranceTimeout
                | FlowStatus::AutoSendDisabled => {
                    snap.tray = TrayStatus::NeedsAttention;
                    snap.title = text::flow_status_text(self.flow.status()).to_string();
                    snap.detail.clear();
                }
                status => {
                    snap.tray = TrayStatus::Error;
                    snap.title = text::flow_status_text(status).to_string();
                    snap.detail.clear();
                    snap.show_settings_action = matches!(
                        status,
                        FlowStatus::MuseLaunchFailed
                            | FlowStatus::MuseLaunchTimedOut
                            | FlowStatus::MusePresenceUnavailable
                            | FlowStatus::QuickAccessFailed
                            | FlowStatus::TempWriteFailed
                            | FlowStatus::PasteFailed
                            | FlowStatus::AttachmentNotConfirmed
                            | FlowStatus::UnsupportedPlatform
                            | FlowStatus::AudioStopped
                            | FlowStatus::TargetChanged
                            | FlowStatus::TargetUnverified
                            | FlowStatus::ClipboardUnsafe
                            | FlowStatus::ClipboardFailed
                    );
                }
            },
            SessionState::Paused => {
                snap.tray = TrayStatus::Paused;
                snap.title = text::status_paused_title().to_string();
                snap.detail = text::status_paused_detail().to_string();
                snap.show_resume = true;
            }
            SessionState::Listening => match self.flow.stage() {
                FlowStage::Recording => {
                    snap.tray = TrayStatus::Recording;
                    snap.title = text::status_recording_title().to_string();
                    let elapsed = self
                        .recording_started
                        .map(|started| started.elapsed().as_secs() as u32)
                        .unwrap_or(0);
                    snap.detail = if self.flow.is_muse_ready() {
                        text::status_recording_elapsed(elapsed)
                    } else {
                        format!(
                            "{} ・ {}",
                            text::status_recording_elapsed(elapsed),
                            text::status_muse_opening()
                        )
                    };
                    snap.show_cancel = true;
                }
                FlowStage::WaitingForMuse => {
                    snap.tray = TrayStatus::Waiting;
                    snap.title = text::status_waiting_for_muse().to_string();
                    snap.detail = text::flow_status_text(FlowStatus::WaitingForMuse).to_string();
                    snap.show_cancel = true;
                }
                FlowStage::WaitingToSend => {
                    snap.tray = TrayStatus::Sending;
                    let seconds = self
                        .flow
                        .send_delay_remaining()
                        .map(|left| left.as_secs_f32().ceil() as u32)
                        .unwrap_or(1);
                    snap.title = text::send_countdown_text(seconds);
                    snap.detail.clear();
                    snap.show_cancel = true;
                }
                FlowStage::Delivering | FlowStage::ReadyToSend | FlowStage::WaitingAfterSend => {
                    snap.tray = TrayStatus::Sending;
                    snap.title = text::status_sending_now().to_string();
                    snap.detail = text::flow_status_text(self.flow.status()).to_string();
                    snap.show_cancel = self.flow.status() != FlowStatus::Sending;
                }
                FlowStage::WaitingForWake => {}
            },
        }
        snap
    }

    fn open_settings(&mut self) {
        self.show_settings = true;
        self.show_tray_hint = false;
        self.delete_confirm = false;
        self.capturing_shortcut = false;
        self.settings_error_row = None;
        self.settings_error_text = None;
        self.input_devices = input_device_names();
    }

    fn apply_settings_change(&mut self, row: SettingsRow, next: AppSettings) {
        if row == SettingsRow::Startup {
            let enabled = next.launch_on_startup;
            if crate::autostart::set_enabled(enabled).is_err() {
                self.settings_error_row = Some(row);
                self.settings_error_text = Some(text::settings_save_failed_text().to_string());
                return;
            }
        }
        if self
            .settings_store
            .try_update(&mut self.settings, |settings| *settings = next)
            .is_err()
        {
            if row == SettingsRow::Startup {
                let _ = crate::autostart::set_enabled(self.settings.launch_on_startup);
            }
            self.settings_error_row = Some(row);
            self.settings_error_text = Some(text::settings_save_failed_text().to_string());
            return;
        }
        self.settings_error_row = None;
        self.settings_error_text = None;
        match row {
            SettingsRow::Microphone | SettingsRow::Sensitivity => {
                if self.setup.is_none() {
                    self.restart_main_audio();
                }
            }
            SettingsRow::AutoSend => {
                self.flow
                    .set_auto_send(self.dev_auto_send || self.settings.auto_send);
            }
            SettingsRow::SendDelay => {
                self.flow
                    .set_send_delay(Duration::from_secs(self.settings.send_delay_secs as u64));
            }
            SettingsRow::Wake | SettingsRow::Startup | SettingsRow::Shortcut => {}
        }
    }

    fn confirm_delete_custom(&mut self) {
        let backup = self.profile_store.load_custom_bytes().ok();
        if self.profile_store.delete_custom().is_err() {
            self.delete_confirm = false;
            self.settings_error_row = Some(SettingsRow::Wake);
            self.settings_error_text = Some(text::custom_delete_failed_text().to_string());
            return;
        }
        if self
            .settings_store
            .try_update(&mut self.settings, |settings| {
                settings.wake_word = WakeWordChoice::Default;
            })
            .is_err()
        {
            if let Some(bytes) = backup {
                let _ = self.profile_store.save_custom(&bytes);
            }
            self.delete_confirm = false;
            self.settings_error_row = Some(SettingsRow::Wake);
            self.settings_error_text = Some(text::settings_save_failed_text().to_string());
            return;
        }
        self.delete_confirm = false;
        self.settings_error_row = None;
        self.settings_error_text = None;
        if self.setup.is_none() {
            self.restart_main_audio();
        }
    }

    fn start_trial_from_settings(&mut self) {
        let choice = self.settings.wake_word;
        match self
            .profile_store
            .load_asset_bytes(choice, self.cli_wakeword.as_deref())
        {
            Ok(bytes) => {
                let setup_choice = match choice {
                    WakeWordChoice::Default => SetupChoice::Default,
                    WakeWordChoice::Custom => SetupChoice::Custom,
                };
                self.begin_setup_from_settings(WakeSetup::for_trial(
                    WakeSetupOrigin::Settings,
                    setup_choice,
                    bytes.clone(),
                ));
                if !self.start_audio_bytes(&bytes, AudioMode::Trial) {
                    self.setup_error = Some(match &self.audio_fault {
                        Some(fault) => text::audio_fault_text(fault).to_string(),
                        None => text::wakeword_setup_failed_text().to_string(),
                    });
                }
            }
            Err(err) => {
                self.settings_error_row = Some(SettingsRow::Wake);
                self.settings_error_text = Some(match err {
                    crate::wakeword_profile::WakeWordProfileError::MissingDefault => {
                        text::default_unavailable_text().to_string()
                    }
                    _ => text::custom_unavailable_text().to_string(),
                });
            }
        }
    }

    fn handle_setup_action(&mut self, action: SetupAction) {
        match action {
            SetupAction::ChooseDefault => {
                self.stop_audio();
                self.audio_fault = None;
                self.reset_clip();
                self.setup_error = None;
                if let Some(setup) = &mut self.setup {
                    setup.choose_default_for_trial();
                }
                match self
                    .profile_store
                    .load_asset_bytes(WakeWordChoice::Default, self.cli_wakeword.as_deref())
                {
                    Ok(bytes) => {
                        if let Some(setup) = &mut self.setup {
                            setup.trial_bytes = Some(bytes.clone());
                        }
                        if !self.start_audio_bytes(&bytes, AudioMode::Trial) {
                            self.setup_error = Some(match &self.audio_fault {
                                Some(fault) => text::audio_fault_text(fault).to_string(),
                                None => text::wakeword_setup_failed_text().to_string(),
                            });
                        }
                    }
                    Err(err) => {
                        self.wake_runtime = match err {
                            crate::wakeword_profile::WakeWordProfileError::MissingDefault => {
                                WakeRuntime::MissingDefault
                            }
                            _ => WakeRuntime::Failed,
                        };
                        self.setup_error = Some(text::default_unavailable_text().to_string());
                    }
                }
            }
            SetupAction::ChooseCustom => {
                self.stop_audio();
                self.audio_fault = None;
                self.reset_clip();
                self.setup_error = None;
                self.input_devices = input_device_names();
                if let Some(setup) = &mut self.setup {
                    setup.start_recording();
                }
            }
            SetupAction::StartClip => {
                self.audio_fault = None;
                self.start_setup_clip();
            }
            SetupAction::TryCustom => {
                self.setup_error = None;
                let result = self.setup.as_mut().map(WakeSetup::prepare_custom_trial);
                match result {
                    Some(Ok(bytes)) => {
                        if !self.start_audio_bytes(&bytes, AudioMode::Trial) {
                            self.setup_error = Some(match &self.audio_fault {
                                Some(fault) => text::audio_fault_text(fault).to_string(),
                                None => text::wakeword_setup_failed_text().to_string(),
                            });
                        }
                    }
                    Some(Err(_)) => {
                        self.setup_error = Some(text::custom_build_failed_text().to_string());
                    }
                    None => {}
                }
            }
            SetupAction::BackToRecording => {
                self.stop_audio();
                self.audio_fault = None;
                self.reset_clip();
                self.setup_error = None;
                self.input_devices = input_device_names();
                if let Some(setup) = &mut self.setup {
                    setup.back_to_recording();
                }
            }
            SetupAction::BackToListening => {
                self.stop_audio();
                self.audio_fault = None;
                self.reset_clip();
                self.setup_error = None;
                if let Some(setup) = &mut self.setup {
                    if setup.trial_choice() == Some(SetupChoice::Custom)
                        && setup.session.valid_count() > 0
                    {
                        setup.back_to_recording();
                    } else {
                        setup.back_to_choice();
                    }
                }
            }
            SetupAction::StartUsing => self.commit_setup(),
            SetupAction::Abandon => self.abandon_setup(),
            SetupAction::SelectMicrophone(choice) => {
                if self.setup_clip_active || choice == self.settings.microphone {
                    return;
                }
                let result = self
                    .settings_store
                    .try_update(&mut self.settings, |settings| {
                        settings.microphone = choice;
                    });
                if result.is_ok() {
                    self.setup_error = None;
                    self.reset_clip();
                    if let Some(setup) = &mut self.setup {
                        setup.start_recording();
                    }
                } else {
                    self.setup_error = Some(text::settings_save_failed_text().to_string());
                }
            }
        }
    }

    fn commit_setup(&mut self) {
        let Some(setup) = self.setup.as_ref() else {
            return;
        };
        let origin = setup.origin;
        let choice = match setup.trial_choice() {
            Some(choice) => choice,
            None => return,
        };
        let bytes = setup.trial_bytes.clone();
        let had_custom = self.profile_store.has_custom();
        let mut backup_custom = None;
        if choice == SetupChoice::Custom {
            let Some(bytes) = bytes else {
                self.setup_error = Some(text::custom_unavailable_text().to_string());
                return;
            };
            if had_custom {
                match self.profile_store.load_custom_bytes() {
                    Ok(old) => backup_custom = Some(old),
                    Err(_) => {
                        self.setup_error = Some(text::custom_save_failed_text().to_string());
                        return;
                    }
                }
            }
            if self.profile_store.save_custom(&bytes).is_err() {
                let _ = self
                    .profile_store
                    .restore_custom(backup_custom.as_deref(), had_custom);
                self.setup_error = Some(text::custom_save_failed_text().to_string());
                return;
            }
        }
        let wake_choice = match choice {
            SetupChoice::Default => WakeWordChoice::Default,
            SetupChoice::Custom => WakeWordChoice::Custom,
        };
        if self
            .settings_store
            .try_update(&mut self.settings, |settings| {
                settings.wake_word = wake_choice;
                settings.onboarding_completed = true;
            })
            .is_err()
        {
            if choice == SetupChoice::Custom {
                let _ = self
                    .profile_store
                    .restore_custom(backup_custom.as_deref(), had_custom);
            }
            self.setup_error = Some(text::settings_save_failed_text().to_string());
            return;
        }
        let restore_pause = self.restore_pause_after_setup;
        self.restore_pause_after_setup = false;
        self.setup = None;
        self.setup_error = None;
        self.stop_audio();
        self.reset_clip();
        if origin == WakeSetupOrigin::FirstRun {
            self.show_settings = false;
            self.show_tray_hint = true;
        } else {
            self.show_settings = true;
            self.delete_confirm = false;
        }
        if restore_pause {
            let _ = self.flow.pause();
        }
        self.restart_main_audio();
    }

    fn abandon_setup(&mut self) {
        let origin = self.setup.as_ref().map(|setup| setup.origin);
        self.stop_audio();
        self.reset_clip();
        self.setup_error = None;
        self.audio_fault = None;
        match origin {
            Some(WakeSetupOrigin::FirstRun) => {
                self.restore_pause_after_setup = false;
                self.setup = Some(WakeSetup::new(WakeSetupOrigin::FirstRun));
            }
            _ => {
                let restore_pause = self.restore_pause_after_setup;
                self.restore_pause_after_setup = false;
                self.setup = None;
                self.show_settings = true;
                if restore_pause {
                    let _ = self.flow.pause();
                }
                self.restart_main_audio();
            }
        }
    }

    fn handle_capturing_shortcut(&mut self, ctx: &egui::Context) {
        if !self.capturing_shortcut {
            return;
        }
        let captured = ctx.input(|input| {
            if input.key_pressed(egui::Key::Escape) {
                return Some(String::new());
            }
            for event in &input.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    ..
                } = event
                {
                    let name = shortcut_key_name(*key)?;
                    let mut parts = Vec::new();
                    if input.modifiers.ctrl {
                        parts.push("ctrl".to_string());
                    }
                    if input.modifiers.alt {
                        parts.push("alt".to_string());
                    }
                    if input.modifiers.shift {
                        parts.push("shift".to_string());
                    }
                    if input.modifiers.mac_cmd {
                        parts.push("meta".to_string());
                    }
                    parts.push(name.to_string());
                    return Some(parts.join("+"));
                }
            }
            None
        });
        if let Some(raw) = captured {
            self.capturing_shortcut = false;
            if raw.is_empty() {
                self.shortcut_note = None;
            } else if let Ok(chord) = self.flow.launcher_mut().remember_shortcut(&raw) {
                self.shortcut_note =
                    Some(text::settings_shortcut_remembered_text(&chord.display()));
            } else {
                self.shortcut_note = Some(text::settings_shortcut_capture_prompt().to_string());
            }
        }
    }

    fn draw_setup(&mut self, ctx: &egui::Context) {
        let Some(setup) = self.setup.as_ref() else {
            return;
        };
        let stage_id = match setup.stage {
            WakeSetupStage::Choice => 0u64,
            WakeSetupStage::Recording => 1,
            WakeSetupStage::Trial { choice, .. } => match choice {
                SetupChoice::Default => 2,
                SetupChoice::Custom => 3,
            },
        };
        let stage = setup.stage.clone();
        let session_count = setup.session.valid_count();
        let can_add_more = setup.can_add_more();
        let can_return_to_recording = setup.can_return_to_custom_recording();
        let last_quality = setup.last_quality;
        let detected = setup.trial_detected();
        let has_trial_bytes = setup.trial_bytes.is_some();
        let current_microphone = self.settings.microphone.clone();
        let input_devices = self.input_devices.clone();
        let setup_error = self.setup_error.clone();
        let clip_active = self.setup_clip_active;
        let level = f32::from_bits(self.setup_level.load(Ordering::Relaxed));
        let elapsed = self
            .setup_clip_started
            .map(|started| started.elapsed().as_secs() as u32)
            .unwrap_or(0);
        let mut action: Option<SetupAction> = None;

        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = ui::current_palette(ui.ctx());
            let (dy, opacity) = ui::appear(ui.ctx(), egui::Id::new(("setup", stage_id)), true, 6.0);
            ui.add_space(24.0 + dy.max(0.0));
            let width = ui.available_width().min(440.0);
            ui.vertical_centered(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.multiply_opacity(opacity.max(0.01));
                        ui.set_width(width);
                        match stage {
                            WakeSetupStage::Choice => {
                                ui::onboarding_illustration(ui);
                                ui.add_space(8.0);
                                ui.label(RichText::new(text::onboarding_heading_text()).heading());
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text::onboarding_explainer_text())
                                            .color(palette.muted),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(16.0);
                                if ui::primary_button(ui, text::default_choice_button_text())
                                    .clicked()
                                {
                                    action = Some(SetupAction::ChooseDefault);
                                }
                                ui.add_space(12.0);
                                if ui::secondary_button(ui, text::custom_choice_button_text())
                                    .clicked()
                                {
                                    action = Some(SetupAction::ChooseCustom);
                                }
                            }
                            WakeSetupStage::Recording => {
                                ui.label(
                                    RichText::new(text::custom_recording_heading_text()).heading(),
                                );
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text::recording_progress_text(session_count))
                                            .color(palette.text),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(8.0);
                                ui.add_enabled_ui(!clip_active, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(text::settings_microphone_label())
                                                .color(palette.muted),
                                        );
                                        egui::ComboBox::from_id_salt("setup-mic")
                                            .selected_text(microphone_choice_label(
                                                &current_microphone,
                                            ))
                                            .width(260.0)
                                            .show_ui(ui, |ui| {
                                                if ui
                                                    .selectable_label(
                                                        matches!(
                                                            current_microphone,
                                                            MicrophoneChoice::SystemDefault
                                                        ),
                                                        text::microphone_default_choice(),
                                                    )
                                                    .clicked()
                                                {
                                                    action = Some(
                                                        SetupAction::SelectMicrophone(
                                                            MicrophoneChoice::SystemDefault,
                                                        ),
                                                    );
                                                }
                                                for name in &input_devices {
                                                    let selected = matches!(
                                                        &current_microphone,
                                                        MicrophoneChoice::Named(current)
                                                            if current == name
                                                    );
                                                    if ui
                                                        .selectable_label(selected, name)
                                                        .clicked()
                                                    {
                                                        action = Some(
                                                            SetupAction::SelectMicrophone(
                                                                MicrophoneChoice::Named(
                                                                    name.clone(),
                                                                ),
                                                            ),
                                                        );
                                                    }
                                                }
                                            });
                                    });
                                });
                                ui.add_space(12.0);
                                if clip_active {
                                    ui::live_waveform(ui, &palette, level, true);
                                    ui.label(
                                        RichText::new(text::status_recording_elapsed(elapsed))
                                            .color(palette.muted),
                                    );
                                } else {
                                    ui::live_waveform(ui, &palette, 0.0, false);
                                    if let Some(quality) = last_quality {
                                        ui.add_space(4.0);
                                        let color = if quality.verdict
                                            == crate::wakeword_profile::RecordingVerdict::Good
                                        {
                                            palette.accent
                                        } else {
                                            palette.danger
                                        };
                                        let quality_text = if quality.peak < 0.001
                                            && quality.verdict
                                                == crate::wakeword_profile::RecordingVerdict::TooQuiet
                                        {
                                            text::no_microphone_signal_text()
                                        } else {
                                            text::recording_quality_text(quality.verdict)
                                        };
                                        ui.label(
                                            RichText::new(quality_text).color(color),
                                        );
                                    }
                                }
                                if let Some(error) = &setup_error {
                                    ui.add_space(4.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(error).color(palette.danger),
                                        )
                                        .wrap(),
                                    );
                                }
                                ui.add_space(16.0);
                                if !clip_active {
                                    if session_count >= 3 {
                                        if ui::primary_button(ui, text::try_button_text()).clicked()
                                        {
                                            action = Some(SetupAction::TryCustom);
                                        }
                                        if can_add_more {
                                            ui.add_space(12.0);
                                            if ui::secondary_button(
                                                ui,
                                                text::record_again_button_text(),
                                            )
                                            .clicked()
                                            {
                                                action = Some(SetupAction::StartClip);
                                            }
                                        }
                                    } else {
                                        let label = if session_count == 0 {
                                            text::record_button_text()
                                        } else {
                                            text::record_again_button_text()
                                        };
                                        if ui::primary_button(ui, label).clicked() {
                                            action = Some(SetupAction::StartClip);
                                        }
                                    }
                                    ui.add_space(12.0);
                                    if ui::secondary_button(ui, text::stop_button_text()).clicked()
                                    {
                                        action = Some(SetupAction::Abandon);
                                    }
                                }
                            }
                            WakeSetupStage::Trial { choice, .. } => {
                                ui::onboarding_illustration(ui);
                                ui.add_space(8.0);
                                let heading = match choice {
                                    SetupChoice::Default => text::trial_default_heading_text(),
                                    SetupChoice::Custom => text::trial_custom_heading_text(),
                                };
                                ui.label(RichText::new(heading).heading());
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new(text::trial_not_sent_text()).color(palette.muted),
                                );
                                ui.add_space(12.0);
                                if detected {
                                    ui.label(
                                        RichText::new(text::trial_heard_text())
                                            .size(17.0)
                                            .strong()
                                            .color(palette.accent),
                                    );
                                } else if let Some(error) = &setup_error {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(error).color(palette.danger),
                                        )
                                        .wrap(),
                                    );
                                } else if has_trial_bytes {
                                    ui::live_waveform(ui, &palette, 0.35, true);
                                    ui.label(
                                        RichText::new(text::trial_waiting_text())
                                            .color(palette.muted),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new(text::trial_waiting_text())
                                            .color(palette.muted),
                                    );
                                }
                                ui.add_space(16.0);
                                if detected {
                                    if ui::primary_button(ui, text::start_using_button_text())
                                        .clicked()
                                    {
                                        action = Some(SetupAction::StartUsing);
                                    }
                                    ui.add_space(12.0);
                                    if ui::secondary_button(ui, text::back_button_text()).clicked()
                                    {
                                        action = Some(if choice == SetupChoice::Custom {
                                            SetupAction::BackToRecording
                                        } else {
                                            SetupAction::BackToListening
                                        });
                                    }
                                    ui.add_space(12.0);
                                    if ui::secondary_button(ui, text::stop_button_text()).clicked()
                                    {
                                        action = Some(SetupAction::Abandon);
                                    }
                                } else if choice == SetupChoice::Custom && can_return_to_recording {
                                    if ui::secondary_button(ui, text::back_button_text()).clicked()
                                    {
                                        action = Some(SetupAction::BackToRecording);
                                    }
                                    ui.add_space(12.0);
                                    if ui::secondary_button(ui, text::stop_button_text()).clicked()
                                    {
                                        action = Some(SetupAction::Abandon);
                                    }
                                } else {
                                    if ui::primary_button(ui, text::custom_choice_button_text())
                                        .clicked()
                                    {
                                        action = Some(SetupAction::ChooseCustom);
                                    }
                                    ui.add_space(12.0);
                                    if ui::secondary_button(ui, text::stop_button_text()).clicked()
                                    {
                                        action = Some(SetupAction::Abandon);
                                    }
                                }
                            }
                        }
                    },
                );
            });
        });
        if let Some(action) = action {
            self.handle_setup_action(action);
        }
    }

    fn draw_main(&mut self, ctx: &egui::Context) {
        let snapshot = self.status_snapshot();
        let mut action: Option<MainAction> = None;
        let dev_mode = self.dev_mode;
        let status_note = self.status_note.clone();
        let attachment_may_remain = self.flow.attachment_may_remain();
        let clipboard_conflict = self.flow.clipboard_conflict();
        let hint_visible = self.show_tray_hint;
        let shortcut_status = self.flow.launcher().status().clone();
        let effective_line = text::effective_access_text(&self.flow.launcher().effective_access());
        let guidance = text::shortcut_guidance_text(&shortcut_status).to_string();
        let status_text = text::shortcut_status_text(&shortcut_status).to_string();
        let quick_access_open = self.flow.launcher().is_quick_access_open();
        let privacy = text::privacy_text();

        egui::CentralPanel::default().show(ctx, |ui| {
            let palette = ui::current_palette(ui.ctx());
            let (dy, opacity) = ui::appear(ui.ctx(), egui::Id::new("main"), true, 6.0);
            ui.add_space(24.0 + dy.max(0.0));
            ui.vertical_centered(|ui| {
                let width = ui.available_width().min(520.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.multiply_opacity(opacity.max(0.01));
                        ui.set_width(width);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(text::APP_TITLE).heading());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui::secondary_button_sized(ui, text::settings_title_text(), 88.0)
                                    .clicked()
                                {
                                    action = Some(MainAction::OpenSettings);
                                }
                            });
                        });
                        ui.add_space(24.0);
                        ui.with_layout(Layout::top_down(Align::Max), |ui| {
                            let frame = ui::card_frame(&palette);
                            frame.show(ui, |ui| {
                                ui.set_min_width(332.0);
                                ui.set_max_width(332.0);
                                ui.set_min_height(64.0);
                                ui.horizontal(|ui| {
                                    ui::status_icon(ui, &palette, snapshot.tray, 36.0);
                                    ui.vertical(|ui| {
                                        ui.set_width(170.0);
                                        ui.label(
                                            RichText::new(&snapshot.title)
                                                .strong()
                                                .color(palette.text),
                                        );
                                        if !snapshot.detail.is_empty() {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(&snapshot.detail)
                                                        .size(13.0)
                                                        .color(palette.muted),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if snapshot.show_cancel
                                            && ui::secondary_button_sized(
                                                ui,
                                                text::cancel_button_text(),
                                                82.0,
                                            )
                                            .clicked()
                                        {
                                            action = Some(MainAction::Cancel);
                                        }
                                        if snapshot.show_pause
                                            && ui::secondary_button_sized(
                                                ui,
                                                text::pause_button_text(),
                                                82.0,
                                            )
                                            .clicked()
                                        {
                                            action = Some(MainAction::Pause);
                                        }
                                        if snapshot.show_resume
                                            && ui::primary_button_sized(
                                                ui,
                                                text::resume_button_text(),
                                                82.0,
                                            )
                                            .clicked()
                                        {
                                            action = Some(MainAction::Resume);
                                        }
                                        if snapshot.show_settings_action
                                            && ui::secondary_button_sized(
                                                ui,
                                                text::open_settings_button_text(),
                                                108.0,
                                            )
                                            .clicked()
                                        {
                                            action = Some(MainAction::OpenSettingsFromFault);
                                        }
                                    });
                                });
                            });
                        });
                        if attachment_may_remain {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(text::attachment_may_remain_text())
                                    .color(palette.warning),
                            );
                        }
                        if clipboard_conflict {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(text::clipboard_conflict_kept_text())
                                    .color(palette.warning),
                            );
                        }
                        if let Some(note) = &status_note {
                            ui.add_space(8.0);
                            ui.label(RichText::new(note).color(palette.muted));
                        }
                        if hint_visible {
                            ui.add_space(16.0);
                            ui.label(
                                RichText::new(text::settings_first_run_hint_text())
                                    .size(13.0)
                                    .color(palette.muted),
                            );
                        }
                        if dev_mode || !shortcut_is_ready(&shortcut_status) {
                            ui.add_space(24.0);
                            let frame = ui::card_frame(&palette);
                            frame.show(ui, |ui| {
                                ui.set_min_width(472.0);
                                ui.set_max_width(472.0);
                                ui.label(RichText::new(status_text).color(palette.muted));
                                if let Some(line) = &effective_line {
                                    ui.label(RichText::new(line).color(palette.text));
                                }
                                ui.label(RichText::new(guidance).color(palette.muted));
                                if dev_mode {
                                    ui.add_space(8.0);
                                    if quick_access_open {
                                        ui.label(text::quick_access_open_status_text());
                                        if ui::secondary_button_sized(
                                            ui,
                                            text::closing_quick_access_text(),
                                            240.0,
                                        )
                                        .clicked()
                                        {
                                            action = Some(MainAction::DevMarkClosed);
                                        }
                                    } else if ui::secondary_button_sized(
                                        ui,
                                        text::dev_open_button_text(),
                                        240.0,
                                    )
                                    .clicked()
                                    {
                                        action = Some(MainAction::DevOpenQuickAccess);
                                    }
                                }
                            });
                        }
                        ui.add_space(24.0);
                        ui.label(RichText::new(privacy).size(13.0).color(palette.muted));
                    },
                );
            });
        });

        let Some(action) = action else {
            return;
        };
        match action {
            MainAction::Cancel => {
                self.flow.cancel();
                self.apply_detection_resume();
                self.status_note = None;
                self.recording_started = None;
            }
            MainAction::Pause => {
                if self.flow.pause() {
                    // Pausing releases the microphone until the user resumes.
                    self.stop_audio();
                }
            }
            MainAction::Resume => {
                if self.flow.resume() && self.setup.is_none() {
                    self.restart_main_audio();
                }
            }
            MainAction::OpenSettings | MainAction::OpenSettingsFromFault => self.open_settings(),
            MainAction::DevOpenQuickAccess => match self.flow.launcher_mut().open_quick_access() {
                Ok(_) => self.status_note = Some(text::quick_access_opened_text().to_string()),
                Err(_) => self.status_note = Some(text::quick_access_failed_text().to_string()),
            },
            MainAction::DevMarkClosed => {
                self.flow.launcher_mut().mark_quick_access_closed();
            }
        }
    }

    fn draw_settings(&mut self, ctx: &egui::Context) {
        let mut open = self.show_settings;
        let mut action: Option<SettingsAction> = None;
        let mut next = self.settings.clone();
        let mut dirty_row: Option<SettingsRow> = None;
        let settings_snapshot = self.settings.clone();
        let error_row = self.settings_error_row;
        let error_text = self.settings_error_text.clone();
        let has_custom = self.profile_store.has_custom();
        let devices = self.input_devices.clone();
        let status = self.flow.launcher().status().clone();
        let effective = self.flow.launcher().effective_access();
        let capturing = self.capturing_shortcut;
        let shortcut_note = self.shortcut_note.clone();
        let delete_confirm = self.delete_confirm;

        egui::Window::new(text::settings_title_text())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                let palette = ui::current_palette(ui.ctx());
                ui.set_min_width(472.0);
                ui.set_max_width(472.0);
                egui::ScrollArea::vertical()
                    .max_height(560.0)
                    .show(ui, |ui| {
                        ui.add_space(4.0);
                        // 呼びかけ
                        section_header(ui, &palette, text::settings_wake_section_text());
                        let current_wake = match settings_snapshot.wake_word {
                            WakeWordChoice::Default => text::wake_name_default(),
                            WakeWordChoice::Custom => text::wake_name_custom(),
                        };
                        settings_row(
                            ui,
                            &palette,
                            text::settings_current_wake_label(),
                            Some(current_wake),
                            error_row == Some(SettingsRow::Wake),
                            error_text.as_deref(),
                            |ui| {
                                ui.vertical(|ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        if ui::secondary_button_sized(
                                            ui,
                                            text::change_button_text(),
                                            92.0,
                                        )
                                        .clicked()
                                        {
                                            action = Some(SettingsAction::OpenChangeWake);
                                        }
                                        if ui::secondary_button_sized(
                                            ui,
                                            text::try_button_text(),
                                            92.0,
                                        )
                                        .clicked()
                                        {
                                            action = Some(SettingsAction::TrialWake);
                                        }
                                        if settings_snapshot.wake_word == WakeWordChoice::Custom
                                            && has_custom
                                        {
                                            if ui::secondary_button_sized(
                                                ui,
                                                text::rerecord_button_text(),
                                                92.0,
                                            )
                                            .clicked()
                                            {
                                                action = Some(SettingsAction::RerecordWake);
                                            }
                                            if ui::secondary_button_sized(
                                                ui,
                                                text::delete_button_text(),
                                                92.0,
                                            )
                                            .clicked()
                                            {
                                                action = Some(SettingsAction::StartDeleteConfirm);
                                            }
                                        }
                                    });
                                });
                            },
                        );
                        if delete_confirm {
                            ui.add_space(8.0);
                            let frame = ui::card_frame(&palette);
                            frame.show(ui, |ui| {
                                ui.label(text::custom_delete_confirm_text());
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    if ui::primary_button_sized(
                                        ui,
                                        text::confirm_return_button_text(),
                                        96.0,
                                    )
                                    .clicked()
                                    {
                                        action = Some(SettingsAction::ConfirmDelete);
                                    }
                                    if ui::secondary_button_sized(
                                        ui,
                                        text::stop_button_text(),
                                        96.0,
                                    )
                                    .clicked()
                                    {
                                        action = Some(SettingsAction::CancelDelete);
                                    }
                                });
                            });
                        }

                        ui.add_space(24.0);
                        // 聞き取り
                        section_header(ui, &palette, text::settings_listen_section_text());
                        let current_mic = microphone_choice_label(&settings_snapshot.microphone);
                        settings_row(
                            ui,
                            &palette,
                            text::settings_microphone_label(),
                            Some(&current_mic),
                            error_row == Some(SettingsRow::Microphone),
                            error_text.as_deref(),
                            |ui| {
                                egui::ComboBox::from_id_salt("settings-mic")
                                    .selected_text(&current_mic)
                                    .width(220.0)
                                    .show_ui(ui, |ui| {
                                        if ui
                                            .selectable_label(
                                                matches!(
                                                    next.microphone,
                                                    MicrophoneChoice::SystemDefault
                                                ),
                                                text::microphone_default_choice(),
                                            )
                                            .clicked()
                                        {
                                            next.microphone = MicrophoneChoice::SystemDefault;
                                            dirty_row = Some(SettingsRow::Microphone);
                                        }
                                        for name in &devices {
                                            let selected = matches!(
                                                &next.microphone,
                                                MicrophoneChoice::Named(current) if current == name
                                            );
                                            if ui.selectable_label(selected, name).clicked() {
                                                next.microphone =
                                                    MicrophoneChoice::Named(name.clone());
                                                dirty_row = Some(SettingsRow::Microphone);
                                            }
                                        }
                                    });
                            },
                        );
                        let current_sensitivity =
                            text::sensitivity_text(settings_snapshot.sensitivity);
                        settings_row(
                            ui,
                            &palette,
                            text::settings_sensitivity_label(),
                            Some(current_sensitivity),
                            error_row == Some(SettingsRow::Sensitivity),
                            error_text.as_deref(),
                            |ui| {
                                egui::ComboBox::from_id_salt("settings-sensitivity")
                                    .selected_text(current_sensitivity)
                                    .width(180.0)
                                    .show_ui(ui, |ui| {
                                        for sensitivity in Sensitivity::ALL {
                                            if ui
                                                .selectable_label(
                                                    next.sensitivity == *sensitivity,
                                                    text::sensitivity_text(*sensitivity),
                                                )
                                                .clicked()
                                            {
                                                next.sensitivity = *sensitivity;
                                                dirty_row = Some(SettingsRow::Sensitivity);
                                            }
                                        }
                                    });
                            },
                        );
                        if !shortcut_is_ready(&status)
                            && !matches!(status, ShortcutStatus::Disabled)
                        {
                            let value = if capturing {
                                text::settings_shortcut_capture_prompt().to_string()
                            } else if let Some(note) = &shortcut_note {
                                note.clone()
                            } else {
                                text::shortcut_guidance_text(&status).to_string()
                            };
                            settings_row(
                                ui,
                                &palette,
                                text::settings_shortcut_label(),
                                Some(&value),
                                error_row == Some(SettingsRow::Shortcut),
                                error_text.as_deref(),
                                |ui| {
                                    if ui::secondary_button_sized(
                                        ui,
                                        text::settings_shortcut_capture_button(),
                                        124.0,
                                    )
                                    .clicked()
                                    {
                                        action = Some(SettingsAction::CaptureShortcut);
                                    }
                                },
                            );
                        }
                        if let Some(line) = text::effective_access_text(&effective) {
                            ui.add_space(4.0);
                            ui.label(RichText::new(line).size(13.0).color(palette.muted));
                        }

                        ui.add_space(24.0);
                        // 送信
                        section_header(ui, &palette, text::settings_send_section_text());
                        settings_row(
                            ui,
                            &palette,
                            text::settings_auto_send_label(),
                            None,
                            error_row == Some(SettingsRow::AutoSend),
                            error_text.as_deref(),
                            |ui| {
                                if ui::toggle_switch(
                                    ui,
                                    egui::Id::new("settings-auto-send"),
                                    &mut next.auto_send,
                                )
                                .changed()
                                {
                                    dirty_row = Some(SettingsRow::AutoSend);
                                }
                            },
                        );
                        if next.auto_send {
                            let delay = text::settings_send_delay_value(next.send_delay_secs);
                            settings_row(
                                ui,
                                &palette,
                                text::settings_send_delay_label(),
                                Some(&delay),
                                error_row == Some(SettingsRow::SendDelay),
                                error_text.as_deref(),
                                |ui| {
                                    egui::ComboBox::from_id_salt("settings-delay")
                                        .selected_text(&delay)
                                        .width(120.0)
                                        .show_ui(ui, |ui| {
                                            for seconds in 1..=crate::settings::MAX_SEND_DELAY_SECS
                                            {
                                                if ui
                                                    .selectable_label(
                                                        next.send_delay_secs == seconds,
                                                        text::settings_send_delay_value(seconds),
                                                    )
                                                    .clicked()
                                                {
                                                    next.send_delay_secs = seconds;
                                                    dirty_row = Some(SettingsRow::SendDelay);
                                                }
                                            }
                                        });
                                },
                            );
                        } else {
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(text::settings_auto_send_off_text())
                                    .size(13.0)
                                    .color(palette.muted),
                            );
                        }

                        ui.add_space(24.0);
                        // 起動
                        section_header(ui, &palette, text::settings_startup_section_text());
                        settings_row(
                            ui,
                            &palette,
                            text::settings_launch_at_startup_label(),
                            None,
                            error_row == Some(SettingsRow::Startup),
                            error_text.as_deref(),
                            |ui| {
                                if ui::toggle_switch(
                                    ui,
                                    egui::Id::new("settings-startup"),
                                    &mut next.launch_on_startup,
                                )
                                .changed()
                                {
                                    dirty_row = Some(SettingsRow::Startup);
                                }
                            },
                        );
                        ui.add_space(16.0);
                        if ui::secondary_button_sized(ui, text::settings_close_button_text(), 120.0)
                            .clicked()
                        {
                            action = Some(SettingsAction::Close);
                        }
                    });
            });
        if !open {
            self.show_settings = false;
        }
        if let Some(row) = dirty_row {
            action = Some(SettingsAction::Change { row, next });
        }
        let Some(action) = action else {
            return;
        };
        match action {
            SettingsAction::Change { row, next } => self.apply_settings_change(row, next),
            SettingsAction::OpenChangeWake => {
                self.begin_setup_from_settings(WakeSetup::new(WakeSetupOrigin::Settings));
            }
            SettingsAction::RerecordWake => {
                self.begin_setup_from_settings(WakeSetup::for_rerecord(WakeSetupOrigin::Settings));
            }
            SettingsAction::TrialWake => self.start_trial_from_settings(),
            SettingsAction::StartDeleteConfirm => self.delete_confirm = true,
            SettingsAction::ConfirmDelete => self.confirm_delete_custom(),
            SettingsAction::CancelDelete => self.delete_confirm = false,
            SettingsAction::CaptureShortcut => {
                self.capturing_shortcut = true;
                self.shortcut_note = None;
            }
            SettingsAction::Close => {
                self.show_settings = false;
                self.capturing_shortcut = false;
            }
        }
    }
}

impl MusePotterApp {
    fn process_tray_actions(&mut self, ctx: &egui::Context) {
        while let Some(action) = self.tray_host.next_action() {
            match action {
                TrayMenuAction::OpenWindow => {
                    self.hidden_to_tray = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                TrayMenuAction::Pause => {
                    if self.flow.pause() {
                        self.stop_audio();
                    }
                }
                TrayMenuAction::Resume => {
                    if self.flow.resume() && self.setup.is_none() {
                        self.restart_main_audio();
                    }
                }
                TrayMenuAction::Settings => {
                    self.hidden_to_tray = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    self.open_settings();
                }
                TrayMenuAction::Quit => {
                    self.quit_requested = true;
                    self.stop_audio();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

impl eframe::App for MusePotterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.style().visuals.dark_mode != self.theme_dark {
            self.theme_dark = ui::apply_theme(ctx);
        }
        self.process_tray_actions(ctx);
        if ctx.input(|input| input.viewport().close_requested())
            && !self.quit_requested
            && self.tray_host.available()
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.hidden_to_tray = true;
        }
        self.handle_capturing_shortcut(ctx);
        self.drain_audio_events();
        self.drain_clip_event();
        self.flow.tick();
        self.apply_detection_resume();
        self.flow.maintenance(Instant::now());
        self.refresh_shortcut_if_due();
        if self.flow.session_state() != SessionState::Listening {
            self.recording_started = None;
        }
        let snapshot = self.status_snapshot();
        self.tray.update(
            snapshot.tray,
            self.flow.session_state() == SessionState::Paused,
        );
        self.tray_host.update(&self.tray);
        let repaint =
            if self.setup_clip_active || self.flow.session_state() == SessionState::Listening {
                Duration::from_millis(33)
            } else {
                Duration::from_millis(100)
            };
        ctx.request_repaint_after(repaint);
        if self.hidden_to_tray {
            return;
        }

        if self.setup.is_some() {
            self.draw_setup(ctx);
        } else {
            self.draw_main(ctx);
        }
        if self.show_settings && self.setup.is_none() {
            self.draw_settings(ctx);
        }
    }
}

fn main_audio_allowed(has_setup: bool, state: SessionState) -> bool {
    !has_setup && state != SessionState::Paused
}

fn shortcut_is_ready(status: &ShortcutStatus) -> bool {
    matches!(status, ShortcutStatus::Detected { .. })
}

fn shortcut_key_name(key: egui::Key) -> Option<&'static str> {
    match key {
        egui::Key::OpenBracket => Some("["),
        egui::Key::CloseBracket => Some("]"),
        egui::Key::Colon
        | egui::Key::Pipe
        | egui::Key::Questionmark
        | egui::Key::Insert
        | egui::Key::Copy
        | egui::Key::Cut
        | egui::Key::Paste => None,
        other => Some(other.name()),
    }
}

fn section_header(ui: &mut egui::Ui, palette: &ui::Palette, title: &str) {
    ui.label(RichText::new(title).size(17.0).strong().color(palette.text));
    ui.add_space(8.0);
}

fn microphone_choice_label(choice: &MicrophoneChoice) -> String {
    match choice {
        MicrophoneChoice::SystemDefault => text::microphone_default_choice().to_string(),
        MicrophoneChoice::Named(name) => name.clone(),
    }
}

fn settings_row(
    ui: &mut egui::Ui,
    palette: &ui::Palette,
    label: &str,
    value: Option<&str>,
    has_error: bool,
    error_text: Option<&str>,
    add_control: impl FnOnce(&mut egui::Ui),
) {
    let wide = ui.available_width() >= 400.0;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 0.0),
        Layout::top_down(Align::Min),
        |ui| {
            ui.set_min_height(56.0);
            if wide {
                ui.horizontal(|ui| {
                    ui.set_min_height(56.0);
                    ui.vertical(|ui| {
                        ui.label(RichText::new(label).color(palette.text));
                        if let Some(value) = value {
                            ui.label(RichText::new(value).size(13.0).color(palette.muted));
                        }
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        add_control(ui);
                    });
                });
            } else {
                ui.vertical(|ui| {
                    ui.label(RichText::new(label).color(palette.text));
                    if let Some(value) = value {
                        ui.label(RichText::new(value).size(13.0).color(palette.muted));
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        add_control(ui);
                    });
                });
            }
            if has_error {
                if let Some(error) = error_text {
                    ui.label(RichText::new(error).size(13.0).color(palette.danger));
                }
            }
            ui.add_space(8.0);
            ui.separator();
        },
    );
}

pub fn run(options: AppOptions) -> eframe::Result {
    let icon = egui::IconData {
        rgba: crate::tray::render_tray_icon(TrayStatus::Waiting),
        width: crate::tray::TRAY_ICON_SIZE as u32,
        height: crate::tray::TRAY_ICON_SIZE as u32,
    };
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([520.0, 660.0])
            .with_min_inner_size([420.0, 560.0])
            .with_icon(icon)
            .with_title(text::APP_TITLE),
        ..Default::default()
    };
    eframe::run_native(
        text::APP_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(MusePotterApp::new(cc, options)))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_state_keeps_main_audio_closed_until_resume() {
        assert!(!main_audio_allowed(false, SessionState::Paused));
        assert!(!main_audio_allowed(true, SessionState::Waiting));
        assert!(main_audio_allowed(false, SessionState::Waiting));
        assert!(main_audio_allowed(false, SessionState::Listening));
    }
}
