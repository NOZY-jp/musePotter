//! egui/eframe application shell.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::attach::{AttachmentConfig, AttachmentController};
use crate::audio::{default_input_format, AudioCapture, AudioEvent, AudioFault};
use crate::flow::{FlowConfig, VoiceFlow};
use crate::fonts;
use crate::launcher::backend::{KeySender, SystemKeySender};
use crate::launcher::presence::{MusePreparation, MusePreparationConfig};
use crate::launcher::MuseLauncher;
use crate::session::SessionState;
use crate::temp_audio::TempRecordingStore;
use crate::text;
use crate::wakeword::{WakeWordAsset, WakeWordConfig, WakeWordDetector};

#[derive(Debug, Clone, Default)]
pub struct AppOptions {
    pub wakeword: Option<PathBuf>,
    pub dev_mode: bool,
    pub dev_auto_send: bool,
}

pub struct MusePotterApp {
    flow: VoiceFlow,
    capture: Option<AudioCapture>,
    events_rx: Receiver<AudioEvent>,
    _events_tx: Sender<AudioEvent>,
    last_shortcut_refresh: Instant,
    status_note: Option<String>,
    audio_fault: Option<AudioFault>,
    wakeword_configured: bool,
    wakeword_failed: bool,
    dev_mode: bool,
}

impl MusePotterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, options: AppOptions) -> Self {
        fonts::install_japanese_font(&cc.egui_ctx);

        // Remove only orphaned files from earlier runs (dead process or older
        // than a day); active files and unrelated files are left alone.
        let store = TempRecordingStore::in_system_temp()
            .unwrap_or_else(|_| TempRecordingStore::system_path());
        let _ = store.cleanup_stale(Duration::from_secs(24 * 60 * 60));

        let (events_tx, events_rx) = mpsc::channel();
        let wakeword_configured = options.wakeword.is_some();
        let (capture, audio_fault, wakeword_failed) = match options.wakeword.as_ref() {
            Some(path) => setup_audio(path, events_tx.clone()),
            None => (None, None, false),
        };

        let flow = VoiceFlow::new(
            MuseLauncher::system(),
            AttachmentController::system(AttachmentConfig::default()),
            Box::new(SystemKeySender) as Box<dyn KeySender>,
            MusePreparation::system(MusePreparationConfig::default()),
            store,
            FlowConfig {
                auto_send: options.dev_auto_send,
                post_send_retention: Duration::from_secs(30),
            },
        );

        Self {
            flow,
            capture,
            events_rx,
            _events_tx: events_tx,
            last_shortcut_refresh: Instant::now(),
            status_note: None,
            audio_fault,
            wakeword_configured,
            wakeword_failed,
            dev_mode: options.dev_mode || options.dev_auto_send,
        }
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
            match event {
                AudioEvent::Wake(_) => {
                    if self.flow.on_wake_detected() {
                        if let Some(capture) = &self.capture {
                            capture.pause_detection();
                        }
                        self.status_note = None;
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
                }
            }
            self.apply_detection_resume();
        }
    }

    fn refresh_shortcut_if_due(&mut self) {
        if self.last_shortcut_refresh.elapsed() >= Duration::from_secs(1) {
            self.last_shortcut_refresh = Instant::now();
            self.flow.launcher_mut().refresh();
        }
    }

    fn draw_status(&mut self, ui: &mut egui::Ui) {
        ui.heading(text::session_state_text(self.flow.session_state()));
        ui.add_space(6.0);
        ui.label(text::flow_status_text(self.flow.status()));
        if self.flow.attachment_may_remain() {
            ui.label(text::attachment_may_remain_text());
        }
        if self.flow.clipboard_conflict() {
            ui.label(text::clipboard_conflict_kept_text());
        }

        match self.flow.session_state() {
            SessionState::Listening => {
                ui.add_space(6.0);
                ui.label(text::listening_hint_text());
                if ui.button(text::cancel_button_text()).clicked() {
                    self.flow.cancel();
                    self.apply_detection_resume();
                    self.status_note = None;
                }
            }
            SessionState::Waiting => {
                ui.add_space(6.0);
                if ui.button(text::pause_button_text()).clicked() {
                    self.flow.pause();
                    if let Some(capture) = &self.capture {
                        capture.pause_detection();
                    }
                }
            }
            SessionState::Paused => {
                ui.add_space(6.0);
                if ui.button(text::resume_button_text()).clicked() {
                    self.flow.resume();
                    if let Some(capture) = &self.capture {
                        capture.resume_detection();
                    }
                }
            }
        }

        if self.wakeword_failed {
            ui.add_space(6.0);
            ui.label(text::wakeword_setup_failed_text());
        } else if !self.wakeword_configured {
            ui.add_space(6.0);
            ui.label(text::no_wakeword_text());
        }
        if let Some(fault) = &self.audio_fault {
            ui.add_space(6.0);
            ui.label(text::audio_fault_text(fault));
        }
        if let Some(note) = &self.status_note {
            ui.add_space(6.0);
            ui.label(note);
        }
    }

    fn draw_muse_section(&mut self, ui: &mut egui::Ui) {
        ui.separator();
        let status_text = text::shortcut_status_text(self.flow.launcher().status());
        let effective = self.flow.launcher().effective_access();
        let effective_line = text::effective_access_text(&effective);
        let guidance = text::shortcut_guidance_text(self.flow.launcher().status());
        ui.label(status_text);
        if let Some(line) = effective_line {
            ui.label(line);
        }
        ui.label(guidance);

        if self.dev_mode {
            ui.add_space(8.0);
            if self.flow.launcher().is_quick_access_open() {
                ui.label(text::quick_access_open_status_text());
                if ui.button(text::closing_quick_access_text()).clicked() {
                    self.flow.launcher_mut().mark_quick_access_closed();
                }
            } else if ui.button(text::dev_open_button_text()).clicked() {
                match self.flow.launcher_mut().open_quick_access() {
                    Ok(_) => self.status_note = Some(text::quick_access_opened_text().to_string()),
                    Err(_) => self.status_note = Some(text::quick_access_failed_text().to_string()),
                }
            }
        }
    }
}

impl eframe::App for MusePotterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_audio_events();
        self.flow.tick();
        self.apply_detection_resume();
        self.flow.maintenance(Instant::now());
        self.refresh_shortcut_if_due();
        ctx.request_repaint_after(Duration::from_millis(100));

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_space(8.0);
            ui.heading(text::APP_TITLE);
            ui.add_space(12.0);
            self.draw_status(ui);
            ui.add_space(12.0);
            self.draw_muse_section(ui);
            ui.add_space(12.0);
            ui.label(text::privacy_text());
        });
    }
}

fn setup_audio(
    wakeword_path: &Path,
    events: Sender<AudioEvent>,
) -> (Option<AudioCapture>, Option<AudioFault>, bool) {
    // Audio start is optional: failures are reported in plain language in the
    // UI instead of the technical details from the audio backend.
    let asset = match WakeWordAsset::from_file(wakeword_path) {
        Ok(asset) => asset,
        Err(_) => return (None, None, true),
    };
    let format = match default_input_format() {
        Ok(format) => format,
        Err(fault) => return (None, Some(fault), false),
    };
    let mut detector = match WakeWordDetector::new(&WakeWordConfig {
        sample_rate: format.sample_rate as usize,
        // The pipeline downmixes capture to mono before detection and recording.
        channels: 1,
        ..WakeWordConfig::default()
    }) {
        Ok(detector) => detector,
        Err(_) => return (None, None, true),
    };
    if detector.add_asset("hey muse", asset).is_err() {
        return (None, None, true);
    }
    match AudioCapture::start_default_input(detector, events) {
        Ok(capture) => (Some(capture), None, false),
        Err(fault) => (None, Some(fault), false),
    }
}

pub fn run(options: AppOptions) -> eframe::Result {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([480.0, 470.0])
            .with_title(text::APP_TITLE),
        ..Default::default()
    };
    eframe::run_native(
        text::APP_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(MusePotterApp::new(cc, options)))),
    )
}
