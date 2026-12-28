//! egui/eframe application shell.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use eframe::egui;

use crate::audio::{default_input_format, AudioCapture, AudioEvent, AudioFault};
use crate::fonts;
use crate::launcher::MuseLauncher;
use crate::session::{SessionController, SessionState, WakeOutcome};
use crate::temp_audio::TempRecordingStore;
use crate::text;
use crate::wakeword::{WakeWordAsset, WakeWordConfig, WakeWordDetector};

#[derive(Debug, Clone, Default)]
pub struct AppOptions {
    pub wakeword: Option<PathBuf>,
    pub dev_mode: bool,
}

pub struct MusePotterApp {
    session: SessionController,
    launcher: MuseLauncher,
    capture: Option<AudioCapture>,
    events_rx: Receiver<AudioEvent>,
    _events_tx: Sender<AudioEvent>,
    last_shortcut_refresh: Instant,
    status_note: Option<String>,
    audio_fault: Option<AudioFault>,
    wakeword_configured: bool,
    dev_mode: bool,
}

impl MusePotterApp {
    pub fn new(cc: &eframe::CreationContext<'_>, options: AppOptions) -> Self {
        fonts::install_japanese_font(&cc.egui_ctx);

        // Remove stale files left by earlier runs; active files from this
        // process and unrelated files are never touched.
        if let Ok(store) = TempRecordingStore::in_system_temp() {
            let _ = store.cleanup_stale(Duration::from_secs(24 * 60 * 60));
        }

        let (events_tx, events_rx) = mpsc::channel();
        let launcher = MuseLauncher::system();
        let wakeword_configured = options.wakeword.is_some();
        let (capture, audio_fault) = match options.wakeword.as_ref() {
            Some(path) => setup_audio(path, events_tx.clone()),
            None => (None, None),
        };

        Self {
            session: SessionController::new(),
            launcher,
            capture,
            events_rx,
            _events_tx: events_tx,
            last_shortcut_refresh: Instant::now(),
            status_note: None,
            audio_fault,
            wakeword_configured,
            dev_mode: options.dev_mode,
        }
    }

    fn drain_audio_events(&mut self) {
        while let Ok(event) = self.events_rx.try_recv() {
            match event {
                AudioEvent::Wake(_) => {
                    if self.session.on_wake_detected() == WakeOutcome::EnteredListening {
                        if let Some(capture) = &self.capture {
                            capture.pause_detection();
                        }
                        self.status_note = None;
                    }
                }
                AudioEvent::UtteranceFull => {
                    self.status_note = Some(text::utterance_full_text().to_string());
                }
                AudioEvent::Overflow => {
                    self.status_note = Some(text::audio_overflow_text().to_string());
                }
                AudioEvent::Fault(fault) => {
                    self.audio_fault = Some(fault);
                    if let Some(capture) = self.capture.take() {
                        capture.stop();
                    }
                    if matches!(self.session.state(), SessionState::Listening) {
                        self.session.cancel_listening();
                    }
                }
            }
        }
    }

    fn refresh_shortcut_if_due(&mut self) {
        if self.last_shortcut_refresh.elapsed() >= Duration::from_secs(1) {
            self.last_shortcut_refresh = Instant::now();
            self.launcher.refresh();
        }
    }

    fn draw_status(&mut self, ui: &mut egui::Ui) {
        ui.heading(text::session_state_text(self.session.state()));
        ui.add_space(6.0);

        match self.session.state() {
            SessionState::Listening => {
                ui.label(text::listening_hint_text());
                if ui.button(text::cancel_button_text()).clicked() {
                    self.session.cancel_listening();
                    if let Some(capture) = &self.capture {
                        capture.resume_detection();
                    }
                    self.status_note = None;
                }
            }
            SessionState::Waiting => {
                if ui.button(text::pause_button_text()).clicked() {
                    self.session.pause();
                    if let Some(capture) = &self.capture {
                        capture.pause_detection();
                    }
                }
            }
            SessionState::Paused => {
                if ui.button(text::resume_button_text()).clicked() {
                    self.session.resume();
                    if let Some(capture) = &self.capture {
                        capture.resume_detection();
                    }
                }
            }
        }

        if !self.wakeword_configured {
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
        ui.label(text::shortcut_status_text(self.launcher.status()));
        if let Some(line) = text::effective_access_text(&self.launcher.effective_access()) {
            ui.label(line);
        }
        ui.label(text::shortcut_guidance_text(self.launcher.status()));

        if self.dev_mode {
            ui.add_space(8.0);
            if self.launcher.is_quick_access_open() {
                ui.label(text::quick_access_open_status_text());
                if ui.button(text::closing_quick_access_text()).clicked() {
                    self.launcher.mark_quick_access_closed();
                }
            } else if ui.button(text::dev_open_button_text()).clicked() {
                match self.launcher.open_quick_access() {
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
) -> (Option<AudioCapture>, Option<AudioFault>) {
    // Audio start is optional: a failure is reported in plain language in the
    // UI instead of the technical details from the audio backend.
    let asset = match WakeWordAsset::from_file(wakeword_path) {
        Ok(asset) => asset,
        Err(_) => return (None, None),
    };
    let format = match default_input_format() {
        Ok(format) => format,
        Err(fault) => return (None, Some(fault)),
    };
    let mut detector = match WakeWordDetector::new(&WakeWordConfig {
        sample_rate: format.sample_rate as usize,
        channels: format.channels,
        ..WakeWordConfig::default()
    }) {
        Ok(detector) => detector,
        Err(_) => return (None, None),
    };
    if detector.add_asset("hey muse", asset).is_err() {
        return (None, None);
    }
    match AudioCapture::start_default_input(detector, events) {
        Ok(capture) => (Some(capture), None),
        Err(fault) => (None, Some(fault)),
    }
}

pub fn run(options: AppOptions) -> eframe::Result {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([480.0, 430.0])
            .with_title(text::APP_TITLE),
        ..Default::default()
    };
    eframe::run_native(
        text::APP_TITLE,
        native_options,
        Box::new(move |cc| Ok(Box::new(MusePotterApp::new(cc, options)))),
    )
}
