//! Single-session voice flow for M3 (#13, #14, #15, #16, #24, #25).
//!
//! One wake session records the post-wake utterance with VAD while Muse
//! readiness is prepared in parallel. Only after both are ready does the flow
//! open/reuse Quick Access, attach the single temporary WAV through the
//! separate attachment module, re-verify the target, and send Enter once.
//! Any cancellation, timeout, focus change, existing draft, clipboard
//! conflict, or unverified state stops before Enter and cleans up safely.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::attach::{
    AttachmentCleanup, AttachmentController, AttachmentError, AttachmentFailure,
    CleanupDisposition, ClipboardDisposition,
};
use crate::launcher::backend::{KeySender, LaunchError};
use crate::launcher::chord::KeyChord;
use crate::launcher::presence::{MusePreparation, PrepUpdate};
use crate::launcher::MuseLauncher;
use crate::session::{SessionController, SessionState, WakeOutcome};
use crate::temp_audio::TempRecordingStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowStage {
    WaitingForWake,
    Recording,
    WaitingForMuse,
    WaitingToSend,
    Delivering,
    ReadyToSend,
    WaitingAfterSend,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowStatus {
    Idle,
    Listening,
    WaitingForMuse,
    WaitingForUtterance,
    WaitingToSend,
    OpeningQuickAccess,
    Attaching,
    ReadyToSend,
    Sending,
    Sent,
    Cancelled,
    NoSpeech,
    UtteranceTimeout,
    TempWriteFailed,
    MuseLaunchFailed,
    MuseLaunchTimedOut,
    MusePresenceUnavailable,
    QuickAccessFailed,
    TargetHasContent,
    TargetChanged,
    TargetUnverified,
    ClipboardUnsafe,
    ClipboardConflict,
    ClipboardFailed,
    PasteFailed,
    AttachmentNotConfirmed,
    SendUncertain,
    AutoSendDisabled,
    UnsupportedPlatform,
    AudioStopped,
}

impl FlowStatus {
    pub const ALL: &'static [FlowStatus] = &[
        FlowStatus::Idle,
        FlowStatus::Listening,
        FlowStatus::WaitingForMuse,
        FlowStatus::WaitingForUtterance,
        FlowStatus::WaitingToSend,
        FlowStatus::OpeningQuickAccess,
        FlowStatus::Attaching,
        FlowStatus::ReadyToSend,
        FlowStatus::Sending,
        FlowStatus::Sent,
        FlowStatus::Cancelled,
        FlowStatus::NoSpeech,
        FlowStatus::UtteranceTimeout,
        FlowStatus::TempWriteFailed,
        FlowStatus::MuseLaunchFailed,
        FlowStatus::MuseLaunchTimedOut,
        FlowStatus::MusePresenceUnavailable,
        FlowStatus::QuickAccessFailed,
        FlowStatus::TargetHasContent,
        FlowStatus::TargetChanged,
        FlowStatus::TargetUnverified,
        FlowStatus::ClipboardUnsafe,
        FlowStatus::ClipboardConflict,
        FlowStatus::ClipboardFailed,
        FlowStatus::PasteFailed,
        FlowStatus::AttachmentNotConfirmed,
        FlowStatus::SendUncertain,
        FlowStatus::AutoSendDisabled,
        FlowStatus::UnsupportedPlatform,
        FlowStatus::AudioStopped,
    ];
}

#[derive(Debug, Clone, Copy)]
pub struct FlowConfig {
    pub auto_send: bool,
    pub send_delay: Duration,
    pub post_send_retention: Duration,
}

impl Default for FlowConfig {
    fn default() -> Self {
        Self {
            auto_send: false,
            send_delay: Duration::ZERO,
            post_send_retention: Duration::from_secs(30),
        }
    }
}

struct DeferredCleanup {
    path: PathBuf,
    due: Instant,
}

pub struct VoiceFlow {
    session: SessionController,
    launcher: MuseLauncher,
    attachment: AttachmentController,
    enter_sender: Box<dyn KeySender>,
    preparation: MusePreparation,
    store: TempRecordingStore,
    config: FlowConfig,
    stage: FlowStage,
    status: FlowStatus,
    session_id: u64,
    wav_path: Option<PathBuf>,
    utterance_ready: bool,
    muse_ready: bool,
    delivery_started: bool,
    send_due: Option<Instant>,
    attachment_started: bool,
    enter_sent: bool,
    detection_resume_pending: bool,
    attachment_may_remain: bool,
    clipboard_conflict: bool,
    deferred_cleanup: Vec<DeferredCleanup>,
}

impl VoiceFlow {
    pub fn new(
        launcher: MuseLauncher,
        attachment: AttachmentController,
        enter_sender: Box<dyn KeySender>,
        preparation: MusePreparation,
        store: TempRecordingStore,
        config: FlowConfig,
    ) -> Self {
        Self {
            session: SessionController::with_auto_send(config.auto_send),
            launcher,
            attachment,
            enter_sender,
            preparation,
            store,
            config,
            stage: FlowStage::WaitingForWake,
            status: FlowStatus::Idle,
            session_id: 0,
            wav_path: None,
            utterance_ready: false,
            muse_ready: false,
            delivery_started: false,
            send_due: None,
            attachment_started: false,
            enter_sent: false,
            detection_resume_pending: false,
            attachment_may_remain: false,
            clipboard_conflict: false,
            deferred_cleanup: Vec::new(),
        }
    }

    pub fn session_state(&self) -> SessionState {
        self.session.state()
    }

    pub fn stage(&self) -> FlowStage {
        self.stage
    }

    pub fn status(&self) -> FlowStatus {
        self.status
    }

    pub fn attachment_may_remain(&self) -> bool {
        self.attachment_may_remain
    }

    pub fn clipboard_conflict(&self) -> bool {
        self.clipboard_conflict
    }

    pub fn launcher(&self) -> &MuseLauncher {
        &self.launcher
    }

    pub fn launcher_mut(&mut self) -> &mut MuseLauncher {
        &mut self.launcher
    }

    pub fn pause(&mut self) -> bool {
        self.session.pause()
    }

    pub fn resume(&mut self) -> bool {
        self.session.resume()
    }

    pub fn take_detection_resume(&mut self) -> bool {
        std::mem::take(&mut self.detection_resume_pending)
    }

    /// Remaining wait before an already-ready utterance is sent. The UI uses
    /// this for the plain-language "あと○秒で送ります" countdown.
    pub fn send_delay_remaining(&self) -> Option<Duration> {
        if self.stage == FlowStage::WaitingToSend {
            self.send_due
                .map(|due| due.saturating_duration_since(Instant::now()))
        } else {
            None
        }
    }

    pub fn is_muse_ready(&self) -> bool {
        self.muse_ready
    }

    pub fn set_auto_send(&mut self, auto_send: bool) {
        self.config.auto_send = auto_send;
        self.session.set_auto_send(auto_send);
    }

    pub fn set_send_delay(&mut self, send_delay: Duration) {
        self.config.send_delay = send_delay;
    }

    /// Accepts a wake event once and starts Muse readiness preparation while
    /// the audio thread already records the post-wake utterance.
    pub fn on_wake_detected(&mut self) -> bool {
        if self.session.on_wake_detected() != WakeOutcome::EnteredListening {
            return false;
        }
        self.session_id += 1;
        self.stage = FlowStage::Recording;
        self.status = FlowStatus::Listening;
        self.wav_path = None;
        self.utterance_ready = false;
        self.muse_ready = false;
        self.delivery_started = false;
        self.send_due = None;
        self.attachment_started = false;
        self.enter_sent = false;
        self.attachment_may_remain = false;
        self.clipboard_conflict = false;

        let update = self.preparation.begin();
        self.handle_prep_update(update);
        true
    }

    pub fn on_speech_started(&mut self) {
        if self.session.state() == SessionState::Listening
            && !self.utterance_ready
            && !self.delivery_started
        {
            self.status = FlowStatus::Listening;
        }
    }

    /// Finalizes the VAD-confirmed utterance as a session WAV. Silence and
    /// timeout never reach this method, so no file is created for them.
    pub fn on_utterance_ready(&mut self, samples: &[f32], sample_rate: u32) {
        if self.session.state() != SessionState::Listening
            || self.utterance_ready
            || self.delivery_started
        {
            return;
        }
        if samples.is_empty() {
            self.finish_aborted_before_attach(FlowStatus::NoSpeech);
            return;
        }
        let mut recording = match self.store.create_with_rate(self.session_id, sample_rate) {
            Ok(recording) => recording,
            Err(_) => {
                self.finish_aborted_before_attach(FlowStatus::TempWriteFailed);
                return;
            }
        };
        if recording.write_samples(samples).is_err() {
            let _ = recording.discard();
            self.finish_aborted_before_attach(FlowStatus::TempWriteFailed);
            return;
        }
        let file = match recording.finish_owned() {
            Ok(file) => file,
            Err(_) => {
                self.finish_aborted_before_attach(FlowStatus::TempWriteFailed);
                return;
            }
        };
        self.wav_path = Some(file.into_path());
        self.utterance_ready = true;
        if self.muse_ready {
            self.maybe_begin_delivery();
        } else {
            self.stage = FlowStage::WaitingForMuse;
            self.status = FlowStatus::WaitingForMuse;
        }
    }

    pub fn on_no_speech(&mut self) {
        if self.session.state() == SessionState::Listening
            && !self.utterance_ready
            && !self.delivery_started
        {
            self.finish_aborted_before_attach(FlowStatus::NoSpeech);
        }
    }

    pub fn on_utterance_timeout(&mut self) {
        if self.session.state() == SessionState::Listening
            && !self.utterance_ready
            && !self.delivery_started
        {
            self.finish_aborted_before_attach(FlowStatus::UtteranceTimeout);
        }
    }

    pub fn on_audio_stopped(&mut self) {
        if self.session.state() == SessionState::Listening {
            self.cancel_with_status(FlowStatus::AudioStopped);
        }
    }

    /// Polls Muse readiness (never blocking) and advances at most one
    /// delivery phase: attach on one tick, Enter on the next tick after a
    /// fresh target/attachment verification.
    pub fn tick(&mut self) {
        if self.session.state() == SessionState::Listening
            && !self.muse_ready
            && !self.delivery_started
        {
            let update = self.preparation.poll();
            self.handle_prep_update(update);
        }
        if self.session.state() == SessionState::Listening {
            if self.stage == FlowStage::WaitingToSend
                && self.send_due.map_or(true, |due| Instant::now() >= due)
            {
                self.send_due = None;
                self.stage = FlowStage::Delivering;
                self.status = FlowStatus::OpeningQuickAccess;
            }
            match self.stage {
                FlowStage::Delivering if !self.attachment_started => {
                    self.perform_attach();
                }
                FlowStage::ReadyToSend if !self.enter_sent => {
                    self.perform_enter();
                }
                _ => {}
            }
        }
    }

    pub fn maintenance(&mut self, now: Instant) {
        let store = &self.store;
        let mut remaining = Vec::new();
        for item in self.deferred_cleanup.drain(..) {
            if now < item.due || store.remove_owned(&item.path).is_err() {
                remaining.push(item);
            }
        }
        self.deferred_cleanup = remaining;
    }

    pub fn cancel(&mut self) {
        if self.session.state() == SessionState::Listening {
            self.cancel_with_status(FlowStatus::Cancelled);
        }
    }

    /// Stops any active delivery and returns a paused session to waiting
    /// before onboarding, trial, or wake-word changes take over the app.
    pub fn abort_session_for_setup(&mut self) {
        match self.session.state() {
            SessionState::Listening => self.cancel_with_status(FlowStatus::Cancelled),
            SessionState::Paused => {
                let _ = self.session.resume();
            }
            SessionState::Waiting => {}
        }
        self.preparation.abandon();
        self.stage = FlowStage::WaitingForWake;
        self.status = FlowStatus::Idle;
        self.detection_resume_pending = false;
        self.utterance_ready = false;
        self.muse_ready = false;
        self.delivery_started = false;
        self.send_due = None;
        self.attachment_started = false;
        self.enter_sent = false;
        self.wav_path = None;
    }

    fn cancel_with_status(&mut self, status: FlowStatus) {
        let cleanup = self.attachment.cancel_active();
        self.apply_cleanup_flags(cleanup);
        if let Some(path) = self.wav_path.take() {
            if cleanup.attachment == CleanupDisposition::LeftInPlaceUnverified {
                self.defer_cleanup(path, self.config.post_send_retention);
            } else {
                self.remove_now_or_retry(path);
            }
        }
        self.close_overlay_if_muse();
        self.end_session(status);
    }

    fn handle_prep_update(&mut self, update: PrepUpdate) {
        match update {
            PrepUpdate::Pending => {}
            PrepUpdate::Ready { .. } => {
                if self.session.state() == SessionState::Listening && !self.muse_ready {
                    self.muse_ready = true;
                    if self.utterance_ready {
                        self.maybe_begin_delivery();
                    } else {
                        self.status = FlowStatus::WaitingForUtterance;
                    }
                }
            }
            PrepUpdate::Failed(error) => {
                if self.session.state() == SessionState::Listening {
                    let status = match error {
                        LaunchError::PresenceUnavailable => FlowStatus::MusePresenceUnavailable,
                        _ => FlowStatus::MuseLaunchFailed,
                    };
                    self.finish_aborted_before_attach(status);
                }
            }
            PrepUpdate::TimedOut => {
                if self.session.state() == SessionState::Listening {
                    self.finish_aborted_before_attach(FlowStatus::MuseLaunchTimedOut);
                }
            }
        }
    }

    fn maybe_begin_delivery(&mut self) {
        if self.delivery_started
            || !self.utterance_ready
            || !self.muse_ready
            || self.session.state() != SessionState::Listening
        {
            return;
        }
        self.delivery_started = true;
        if !self.config.auto_send {
            self.finish_aborted_before_attach(FlowStatus::AutoSendDisabled);
            return;
        }
        if !self.config.send_delay.is_zero() {
            self.send_due = Some(Instant::now() + self.config.send_delay);
            self.stage = FlowStage::WaitingToSend;
            self.status = FlowStatus::WaitingToSend;
            return;
        }
        self.stage = FlowStage::Delivering;
        self.status = FlowStatus::OpeningQuickAccess;
    }

    fn perform_attach(&mut self) {
        self.attachment_started = true;
        let Some(path) = self.wav_path.clone() else {
            self.finish_aborted_before_attach(FlowStatus::TempWriteFailed);
            return;
        };
        self.status = FlowStatus::OpeningQuickAccess;
        if self.launcher.ensure_quick_access_open().is_err() {
            self.finish_aborted_before_attach(FlowStatus::QuickAccessFailed);
            return;
        }
        self.status = FlowStatus::Attaching;
        match self.attachment.attach(&path) {
            Ok(()) => {
                self.stage = FlowStage::ReadyToSend;
                self.status = FlowStatus::ReadyToSend;
            }
            Err(failure) => {
                let status = attachment_error_status(failure.error);
                self.finish_attachment_failure(status, failure);
            }
        }
    }

    fn perform_enter(&mut self) {
        self.status = FlowStatus::Sending;
        let Some(path) = self.wav_path.clone() else {
            self.finish_aborted_before_attach(FlowStatus::AttachmentNotConfirmed);
            return;
        };
        if let Err(error) = self.attachment.verify_ready_for_send(&path) {
            let status = attachment_error_status(error);
            let cleanup = self.attachment.cancel_active();
            self.finish_aborted_delivery(status, cleanup);
            return;
        }
        // Guard before sending: even an error/unknown result cannot retry or
        // double-send Enter in this session.
        if self.enter_sent {
            return;
        }
        self.enter_sent = true;
        let enter = KeyChord::parse("enter").expect("static chord");
        match self.enter_sender.send_chord(&enter) {
            Ok(()) => {
                self.attachment.complete_sent();
                let path = self.wav_path.take().unwrap_or(path);
                self.defer_cleanup(path, self.config.post_send_retention);
                let _ = self.session.finish_listening();
                self.stage = FlowStage::WaitingAfterSend;
                self.status = FlowStatus::Sent;
                self.preparation.abandon();
                self.detection_resume_pending = true;
                self.utterance_ready = false;
                self.muse_ready = false;
                self.delivery_started = false;
                self.attachment_started = false;
            }
            Err(_) => {
                let cleanup = self.attachment.release_without_input();
                if let Some(path) = self.wav_path.take() {
                    // Muse may still hold the attachment; keep it until the
                    // retention window instead of deleting it immediately.
                    self.defer_cleanup(path, self.config.post_send_retention);
                }
                self.apply_cleanup_flags(cleanup);
                // Leave Quick Access open so the user can inspect the
                // uncertain result; never send another key after an unknown
                // send result.
                self.end_session(FlowStatus::SendUncertain);
            }
        }
    }

    fn finish_aborted_before_attach(&mut self, status: FlowStatus) {
        if let Some(path) = self.wav_path.take() {
            self.remove_now_or_retry(path);
        }
        self.close_overlay_if_muse();
        self.end_session(status);
    }

    fn finish_attachment_failure(&mut self, status: FlowStatus, failure: AttachmentFailure) {
        if failure.cleanup == CleanupDisposition::LeftInPlaceUnverified {
            self.attachment_may_remain = true;
        }
        if failure.clipboard == ClipboardDisposition::Conflict {
            self.clipboard_conflict = true;
        }
        if let Some(path) = self.wav_path.take() {
            if failure.cleanup == CleanupDisposition::LeftInPlaceUnverified {
                self.defer_cleanup(path, self.config.post_send_retention);
            } else {
                self.remove_now_or_retry(path);
            }
        }
        self.close_overlay_if_muse();
        self.end_session(status);
    }

    fn finish_aborted_delivery(&mut self, status: FlowStatus, cleanup: AttachmentCleanup) {
        self.apply_cleanup_flags(cleanup);
        if let Some(path) = self.wav_path.take() {
            if cleanup.attachment == CleanupDisposition::LeftInPlaceUnverified {
                self.defer_cleanup(path, self.config.post_send_retention);
            } else {
                self.remove_now_or_retry(path);
            }
        }
        self.close_overlay_if_muse();
        self.end_session(status);
    }

    fn apply_cleanup_flags(&mut self, cleanup: AttachmentCleanup) {
        if cleanup.attachment == CleanupDisposition::LeftInPlaceUnverified {
            self.attachment_may_remain = true;
        }
        if cleanup.clipboard == ClipboardDisposition::Conflict {
            self.clipboard_conflict = true;
        }
    }

    fn close_overlay_if_muse(&mut self) {
        if self.launcher.is_quick_access_open() && self.attachment.foreground_is_muse() {
            let _ = self.launcher.close_quick_access();
        }
    }

    fn end_session(&mut self, status: FlowStatus) {
        let _ = self.session.cancel_listening();
        self.stage = FlowStage::WaitingForWake;
        self.status = status;
        self.preparation.abandon();
        self.detection_resume_pending = true;
        self.utterance_ready = false;
        self.muse_ready = false;
        self.delivery_started = false;
        self.send_due = None;
        self.attachment_started = false;
        self.wav_path = None;
    }

    fn defer_cleanup(&mut self, path: PathBuf, delay: Duration) {
        self.deferred_cleanup.push(DeferredCleanup {
            path,
            due: Instant::now() + delay,
        });
    }

    fn remove_now_or_retry(&mut self, path: PathBuf) {
        if self.store.remove_owned(&path).is_err() {
            self.defer_cleanup(path, Duration::ZERO);
        }
    }
}

fn attachment_error_status(error: AttachmentError) -> FlowStatus {
    match error {
        AttachmentError::TargetUnavailable | AttachmentError::TargetChanged => {
            FlowStatus::TargetChanged
        }
        AttachmentError::TargetHasContent => FlowStatus::TargetHasContent,
        AttachmentError::TargetUnverified => FlowStatus::TargetUnverified,
        AttachmentError::ClipboardBusy | AttachmentError::ClipboardUnsafeSnapshot => {
            FlowStatus::ClipboardUnsafe
        }
        AttachmentError::ClipboardConflict => FlowStatus::ClipboardConflict,
        AttachmentError::ClipboardUnavailable | AttachmentError::ClipboardRestoreFailed => {
            FlowStatus::ClipboardFailed
        }
        AttachmentError::PasteFailed => FlowStatus::PasteFailed,
        AttachmentError::AttachmentNotConfirmed | AttachmentError::AlreadyAttached => {
            FlowStatus::AttachmentNotConfirmed
        }
        AttachmentError::UnsupportedPlatform => FlowStatus::UnsupportedPlatform,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attach::{
        AttachmentConfig, ClipboardBackend, ClipboardEntry, ClipboardRestore, ClipboardSnapshot,
        ClipboardToken, RemovalOutcome, TargetId, TargetInspection, TargetProbe,
    };
    use crate::launcher::backend::{LaunchError, UriOpener};
    use crate::launcher::chord::KeyChord;
    use crate::launcher::presence::{MusePreparationConfig, MusePresenceStatus, PresenceProbe};
    use crate::launcher::shortcuts::{ShortcutProvider, ShortcutStatus};
    use crate::launcher::MuseLauncher;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    use std::sync::{Arc, Mutex};
    use tempfile::tempdir;

    const NOT_RUNNING: u8 = 0;
    const RUNNING: u8 = 1;
    const UNKNOWN: u8 = 2;

    struct MockPresence(Arc<AtomicU8>);
    impl PresenceProbe for MockPresence {
        fn status(&self) -> MusePresenceStatus {
            match self.0.load(Ordering::SeqCst) {
                NOT_RUNNING => MusePresenceStatus::NotRunning,
                RUNNING => MusePresenceStatus::Running,
                _ => MusePresenceStatus::Unknown,
            }
        }
    }

    #[derive(Default)]
    struct MockOpener {
        opened: Mutex<Vec<String>>,
        fail: AtomicBool,
    }
    impl MockOpener {
        fn set_fail(&self, fail: bool) {
            self.fail.store(fail, Ordering::SeqCst);
        }
    }
    impl UriOpener for MockOpener {
        fn open_uri(&self, uri: &str) -> Result<(), LaunchError> {
            if self.fail.load(Ordering::SeqCst) {
                return Err(LaunchError::UriOpen("mock".to_string()));
            }
            self.opened.lock().unwrap().push(uri.to_string());
            Ok(())
        }
    }
    struct SharedOpener(Arc<MockOpener>);
    impl UriOpener for SharedOpener {
        fn open_uri(&self, uri: &str) -> Result<(), LaunchError> {
            self.0.open_uri(uri)
        }
    }

    struct FixedProvider(ShortcutStatus);
    impl ShortcutProvider for FixedProvider {
        fn read(&self) -> ShortcutStatus {
            self.0.clone()
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum MockTargetState {
        Empty,
        Existing,
        Attachment(PathBuf),
    }

    #[derive(Default)]
    struct MockKeys {
        log: Mutex<Vec<KeyChord>>,
        fail_enter: AtomicBool,
    }

    struct MockWorld {
        clipboard_sequence: u32,
        clipboard_entries: Vec<ClipboardEntry>,
        clipboard_file: Option<PathBuf>,
        clipboard_unsafe: bool,
        user_copies_on_paste: bool,
        ignore_paste: bool,
        focus_moves_on_shortcut: bool,
        target: String,
        target_state: MockTargetState,
        keys: Arc<MockKeys>,
        launched: Arc<MockOpener>,
    }

    impl MockWorld {
        fn new() -> Self {
            let keys = Arc::new(MockKeys::default());
            Self {
                clipboard_sequence: 1,
                clipboard_entries: vec![ClipboardEntry {
                    format: 13,
                    bytes: b"old text".to_vec(),
                }],
                clipboard_file: None,
                clipboard_unsafe: false,
                user_copies_on_paste: false,
                ignore_paste: false,
                focus_moves_on_shortcut: false,
                target: "Muse.exe".to_string(),
                target_state: MockTargetState::Empty,
                keys,
                launched: Arc::new(MockOpener::default()),
            }
        }
    }

    struct MockClipboard(Arc<Mutex<MockWorld>>);
    impl ClipboardBackend for MockClipboard {
        fn snapshot(&mut self) -> Result<ClipboardSnapshot, AttachmentError> {
            let world = self.0.lock().unwrap();
            if world.clipboard_unsafe {
                return Err(AttachmentError::ClipboardUnsafeSnapshot);
            }
            Ok(ClipboardSnapshot {
                sequence: world.clipboard_sequence,
                entries: world.clipboard_entries.clone(),
            })
        }

        fn write_file(
            &mut self,
            path: &Path,
            snapshot: &ClipboardSnapshot,
        ) -> Result<ClipboardToken, AttachmentError> {
            let mut world = self.0.lock().unwrap();
            if world.clipboard_sequence != snapshot.sequence {
                return Err(AttachmentError::ClipboardConflict);
            }
            world.clipboard_sequence += 1;
            world.clipboard_file = Some(path.to_path_buf());
            world.clipboard_entries.clear();
            Ok(ClipboardToken {
                expected_path: path.to_path_buf(),
                sequence: world.clipboard_sequence,
            })
        }

        fn owns(&self, token: &ClipboardToken) -> Result<bool, AttachmentError> {
            let world = self.0.lock().unwrap();
            Ok(world.clipboard_sequence == token.sequence
                && world.clipboard_file.as_deref() == Some(token.expected_path.as_path()))
        }

        fn restore(
            &mut self,
            snapshot: ClipboardSnapshot,
            token: &ClipboardToken,
        ) -> Result<ClipboardRestore, AttachmentError> {
            let mut world = self.0.lock().unwrap();
            if world.clipboard_sequence != token.sequence
                || world.clipboard_file.as_deref() != Some(token.expected_path.as_path())
            {
                return Ok(ClipboardRestore::Conflict);
            }
            world.clipboard_sequence += 1;
            world.clipboard_file = None;
            world.clipboard_entries = snapshot.entries.clone();
            if snapshot.entries.is_empty() {
                Ok(ClipboardRestore::Cleared)
            } else {
                Ok(ClipboardRestore::Restored)
            }
        }
    }

    struct MockProbe(Arc<Mutex<MockWorld>>);
    impl TargetProbe for MockProbe {
        fn capture_target(&mut self) -> Result<TargetId, AttachmentError> {
            let world = self.0.lock().unwrap();
            Ok(TargetId::mock(&world.target))
        }

        fn inspect(&self, target: &TargetId, expected_wav: Option<&Path>) -> TargetInspection {
            let world = self.0.lock().unwrap();
            if target.process_name != world.target || !target.process_name.contains("Muse") {
                return TargetInspection::WrongTarget;
            }
            match (&world.target_state, expected_wav) {
                (MockTargetState::Empty, None) => TargetInspection::ReadyEmpty,
                (MockTargetState::Existing, _) => TargetInspection::HasExistingContent,
                (MockTargetState::Attachment(path), Some(expected)) if path == expected => {
                    TargetInspection::ReadyOurAttachment
                }
                (MockTargetState::Attachment(_), _) => TargetInspection::HasExistingContent,
                (MockTargetState::Empty, Some(_)) => TargetInspection::ReadyEmpty,
            }
        }

        fn is_muse_target(&self, target: &TargetId) -> bool {
            let world = self.0.lock().unwrap();
            target.process_name == world.target && world.target.contains("Muse")
        }

        fn remove_own_attachment(
            &mut self,
            target: &TargetId,
            expected_wav: &Path,
        ) -> RemovalOutcome {
            let mut world = self.0.lock().unwrap();
            if target.process_name != world.target {
                return RemovalOutcome::UnsafeToRemove;
            }
            match &world.target_state {
                MockTargetState::Attachment(path) if path == expected_wav => {
                    world.target_state = MockTargetState::Empty;
                    RemovalOutcome::Removed
                }
                _ => RemovalOutcome::UnsafeToRemove,
            }
        }
    }

    struct SharedKeys(Arc<Mutex<MockWorld>>);
    impl KeySender for SharedKeys {
        fn send_chord(&self, chord: &KeyChord) -> Result<(), LaunchError> {
            let mut world = self.0.lock().unwrap();
            if chord.display() == "Enter" && world.keys.fail_enter.load(Ordering::SeqCst) {
                return Err(LaunchError::KeySend("mock".to_string()));
            }
            world.keys.log.lock().unwrap().push(*chord);
            if chord.display() == "Ctrl+Alt+Space" && world.focus_moves_on_shortcut {
                world.target = "Notepad.exe".to_string();
            }
            if chord.display() == "Enter" {
                world.target_state = MockTargetState::Empty;
            }
            if chord.display() == "Ctrl+V" {
                if world.user_copies_on_paste {
                    world.clipboard_sequence += 1;
                    world.clipboard_file = None;
                    world.clipboard_entries = vec![ClipboardEntry {
                        format: 13,
                        bytes: b"new user copy".to_vec(),
                    }];
                } else if !world.ignore_paste {
                    if let Some(path) = world.clipboard_file.clone() {
                        world.target_state = MockTargetState::Attachment(path);
                    }
                }
            }
            Ok(())
        }
    }

    struct FlowFixture {
        _dir: tempfile::TempDir,
        flow: VoiceFlow,
        world: Arc<Mutex<MockWorld>>,
        presence: Arc<AtomicU8>,
        launched: Arc<MockOpener>,
        store_dir: PathBuf,
        keys: Arc<MockKeys>,
    }

    fn fixture(auto_send: bool, retention: Duration, presence_status: u8) -> FlowFixture {
        fixture_full(
            auto_send,
            retention,
            presence_status,
            Duration::from_secs(5),
            false,
            false,
        )
    }

    fn fixture_full(
        auto_send: bool,
        retention: Duration,
        presence_status: u8,
        prep_timeout: Duration,
        launch_fail: bool,
        focus_moves_on_shortcut: bool,
    ) -> FlowFixture {
        let dir = tempdir().unwrap();
        let store_dir = dir.path().join("private");
        let store = TempRecordingStore::new(store_dir.clone()).unwrap();
        let world = Arc::new(Mutex::new(MockWorld::new()));
        let (launched, keys, presence) = {
            let mut world = world.lock().unwrap();
            world.focus_moves_on_shortcut = focus_moves_on_shortcut;
            world.launched.set_fail(launch_fail);
            (
                world.launched.clone(),
                world.keys.clone(),
                Arc::new(AtomicU8::new(presence_status)),
            )
        };

        let launcher = MuseLauncher::with_backends(
            Box::new(FixedProvider(ShortcutStatus::Detected {
                chord: KeyChord::parse("ctrlAltSpace").unwrap(),
                source: PathBuf::from("test"),
            })),
            Box::new(SharedKeys(world.clone())),
            Box::new(SharedOpener(launched.clone())),
        );
        let attachment = AttachmentController::new(
            Box::new(MockClipboard(world.clone())),
            Box::new(MockProbe(world.clone())),
            Box::new(SharedKeys(world.clone())),
            AttachmentConfig {
                target_attempts: 1,
                target_interval: Duration::ZERO,
                verify_attempts: 1,
                verify_interval: Duration::ZERO,
            },
        );
        let preparation = MusePreparation::new(
            Box::new(MockPresence(presence.clone())),
            Box::new(SharedOpener(launched.clone())),
            MusePreparationConfig {
                timeout: prep_timeout,
            },
        );
        let flow = VoiceFlow::new(
            launcher,
            attachment,
            Box::new(SharedKeys(world.clone())),
            preparation,
            store,
            FlowConfig {
                auto_send,
                send_delay: Duration::ZERO,
                post_send_retention: retention,
            },
        );
        FlowFixture {
            _dir: dir,
            flow,
            world,
            presence,
            launched,
            store_dir,
            keys,
        }
    }

    fn display_keys(keys: &Arc<MockKeys>) -> Vec<String> {
        keys.log
            .lock()
            .unwrap()
            .iter()
            .map(|chord| chord.display())
            .collect()
    }

    fn stored_wavs(dir: &Path) -> usize {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "wav"))
                    .count()
            })
            .unwrap_or(0)
    }

    #[test]
    fn full_flow_attaches_sends_enter_once_and_cleans_up_after_retention() {
        let mut f = fixture(true, Duration::from_secs(60), RUNNING);
        assert!(f.flow.on_wake_detected());
        assert_eq!(f.flow.status(), FlowStatus::WaitingForUtterance);

        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        assert_eq!(stored_wavs(&f.store_dir), 1);
        assert_eq!(f.flow.stage(), FlowStage::Delivering);

        // First tick opens/reuses Quick Access and attaches; Enter waits for a
        // fresh verification tick.
        f.flow.tick();
        assert_eq!(f.flow.stage(), FlowStage::ReadyToSend);
        assert_eq!(display_keys(&f.keys), vec!["Ctrl+Alt+Space", "Ctrl+V"]);

        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::Sent);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert_eq!(
            display_keys(&f.keys),
            vec!["Ctrl+Alt+Space", "Ctrl+V", "Enter"]
        );
        assert!(f.flow.take_detection_resume());
        assert!(f.launched.opened.lock().unwrap().is_empty());

        // Enter is never sent twice even if ticks keep running.
        f.flow.tick();
        f.flow.tick();
        assert_eq!(
            display_keys(&f.keys)
                .iter()
                .filter(|k| *k == "Enter")
                .count(),
            1
        );

        // Temp WAV is retained after send, then removed once retention passes.
        assert_eq!(stored_wavs(&f.store_dir), 1);
        let now = Instant::now();
        f.flow.maintenance(now);
        assert_eq!(stored_wavs(&f.store_dir), 1);
        f.flow.maintenance(now + Duration::from_secs(61));
        assert_eq!(stored_wavs(&f.store_dir), 0);

        let world = f.world.lock().unwrap();
        assert_eq!(world.clipboard_entries[0].bytes, b"old text");
    }

    #[test]
    fn utterance_first_waiting_for_muse_launch_then_converges() {
        let mut f = fixture(true, Duration::ZERO, NOT_RUNNING);
        assert!(f.flow.on_wake_detected());
        assert_eq!(f.launched.opened.lock().unwrap().as_slice(), &["hatch://"]);
        assert_eq!(display_keys(&f.keys).len(), 0);

        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        assert_eq!(f.flow.status(), FlowStatus::WaitingForMuse);
        f.flow.tick();
        assert_eq!(display_keys(&f.keys).len(), 0);

        f.presence.store(RUNNING, Ordering::SeqCst);
        f.flow.tick(); // observes readiness and attaches
        assert_eq!(f.flow.stage(), FlowStage::ReadyToSend);
        assert_eq!(display_keys(&f.keys), vec!["Ctrl+Alt+Space", "Ctrl+V"]);
        f.flow.tick(); // sends once
        assert_eq!(f.flow.status(), FlowStatus::Sent);
        assert_eq!(
            display_keys(&f.keys),
            vec!["Ctrl+Alt+Space", "Ctrl+V", "Enter"]
        );
        assert_eq!(f.launched.opened.lock().unwrap().len(), 1);
    }

    #[test]
    fn silence_and_timeout_create_no_wav_and_send_nothing() {
        for timeout in [false, true] {
            let mut f = fixture(true, Duration::ZERO, RUNNING);
            assert!(f.flow.on_wake_detected());
            if timeout {
                f.flow.on_utterance_timeout();
            } else {
                f.flow.on_no_speech();
            }
            assert_eq!(f.flow.session_state(), SessionState::Waiting);
            assert_eq!(
                f.flow.status(),
                if timeout {
                    FlowStatus::UtteranceTimeout
                } else {
                    FlowStatus::NoSpeech
                }
            );
            assert_eq!(stored_wavs(&f.store_dir), 0);
            assert!(display_keys(&f.keys).is_empty());
        }
    }

    #[test]
    fn abort_for_setup_cancels_active_delivery_and_clears_pause() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        assert_eq!(f.flow.stage(), FlowStage::ReadyToSend);
        assert_eq!(stored_wavs(&f.store_dir), 1);

        f.flow.abort_session_for_setup();
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert_eq!(f.flow.status(), FlowStatus::Idle);
        assert_eq!(f.flow.stage(), FlowStage::WaitingForWake);
        assert_eq!(stored_wavs(&f.store_dir), 0);
        assert!(!f.flow.take_detection_resume());
        assert!(!display_keys(&f.keys).iter().any(|k| k == "Enter"));
        f.flow.tick();
        assert!(!display_keys(&f.keys).iter().any(|k| k == "Enter"));
        assert_eq!(f.flow.status(), FlowStatus::Idle);

        let mut paused = fixture(true, Duration::ZERO, RUNNING);
        assert!(paused.flow.pause());
        paused.flow.abort_session_for_setup();
        assert_eq!(paused.flow.session_state(), SessionState::Waiting);
        assert_eq!(paused.flow.status(), FlowStatus::Idle);
    }

    #[test]
    fn cancel_before_utterance_leaves_no_wav_and_resumes_detection() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        f.flow.cancel();
        assert_eq!(f.flow.status(), FlowStatus::Cancelled);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert!(f.flow.take_detection_resume());
        assert_eq!(stored_wavs(&f.store_dir), 0);
        assert!(display_keys(&f.keys).is_empty());
    }

    #[test]
    fn cancel_after_attach_removes_own_attachment_without_enter() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        assert_eq!(f.flow.stage(), FlowStage::ReadyToSend);
        assert_eq!(stored_wavs(&f.store_dir), 1);

        f.flow.cancel();
        assert_eq!(f.flow.status(), FlowStatus::Cancelled);
        assert!(!f.flow.attachment_may_remain());
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert_eq!(stored_wavs(&f.store_dir), 0);
        assert_eq!(f.world.lock().unwrap().target_state, MockTargetState::Empty);
        assert!(!display_keys(&f.keys).iter().any(|k| k == "Enter"));
        assert!(f
            .world
            .lock()
            .unwrap()
            .clipboard_entries
            .iter()
            .any(|entry| entry.bytes == b"old text"));
    }

    #[test]
    fn focus_move_before_enter_prevents_send_and_reports_residual() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        f.world.lock().unwrap().target = "Notepad.exe".to_string();

        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::TargetChanged);
        assert!(!display_keys(&f.keys).iter().any(|k| k == "Enter"));
        assert!(f.flow.attachment_may_remain());
        // No key was sent to Notepad (only the earlier Muse shortcut/paste).
        assert_eq!(display_keys(&f.keys), vec!["Ctrl+Alt+Space", "Ctrl+V"]);
        assert_eq!(stored_wavs(&f.store_dir), 1); // retained while unverified
        f.flow.maintenance(Instant::now() + Duration::from_secs(1));
        assert_eq!(stored_wavs(&f.store_dir), 0);
    }

    #[test]
    fn existing_draft_blocks_paste_and_enter() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        f.world.lock().unwrap().target_state = MockTargetState::Existing;
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::TargetHasContent);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert_eq!(stored_wavs(&f.store_dir), 0);
        let keys = display_keys(&f.keys);
        assert!(!keys.iter().any(|k| k == "Ctrl+V" || k == "Enter"));
        assert_eq!(
            f.world.lock().unwrap().clipboard_entries[0].bytes,
            b"old text"
        );
    }

    #[test]
    fn clipboard_conflict_aborts_before_enter_and_keeps_new_copy() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        f.world.lock().unwrap().user_copies_on_paste = true;
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::ClipboardConflict);
        assert!(f.flow.clipboard_conflict());
        assert!(!display_keys(&f.keys).iter().any(|k| k == "Enter"));
        assert_eq!(
            f.world.lock().unwrap().clipboard_entries[0].bytes,
            b"new user copy"
        );
        assert_eq!(stored_wavs(&f.store_dir), 0);
    }

    #[test]
    fn send_failure_does_not_retry_or_double_send() {
        let mut f = fixture(true, Duration::from_secs(60), RUNNING);
        f.world
            .lock()
            .unwrap()
            .keys
            .fail_enter
            .store(true, Ordering::SeqCst);
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::SendUncertain);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        let enter_attempts = display_keys(&f.keys)
            .iter()
            .filter(|k| *k == "Enter")
            .count();
        assert_eq!(enter_attempts, 0); // failed call was not logged as sent
        f.flow.tick();
        assert_eq!(
            display_keys(&f.keys)
                .iter()
                .filter(|k| *k == "Enter")
                .count(),
            0
        );
        assert_eq!(stored_wavs(&f.store_dir), 1); // retained until retention
    }

    #[test]
    fn muse_launch_failure_and_timeout_never_send() {
        let mut f = fixture(true, Duration::ZERO, UNKNOWN);
        assert!(f.flow.on_wake_detected());
        assert_eq!(f.flow.status(), FlowStatus::MusePresenceUnavailable);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert!(display_keys(&f.keys).is_empty());
        assert_eq!(stored_wavs(&f.store_dir), 0);

        let mut failure = fixture_full(
            true,
            Duration::ZERO,
            NOT_RUNNING,
            Duration::from_secs(5),
            true,
            false,
        );
        assert!(failure.flow.on_wake_detected());
        assert_eq!(failure.flow.status(), FlowStatus::MuseLaunchFailed);
        assert_eq!(failure.flow.session_state(), SessionState::Waiting);
        assert!(display_keys(&failure.keys).is_empty());

        let mut timeout = fixture_full(
            true,
            Duration::ZERO,
            NOT_RUNNING,
            Duration::ZERO,
            false,
            false,
        );
        assert!(timeout.flow.on_wake_detected());
        timeout.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        assert_eq!(timeout.flow.status(), FlowStatus::WaitingForMuse);
        timeout.flow.tick();
        assert_eq!(timeout.flow.status(), FlowStatus::MuseLaunchTimedOut);
        assert_eq!(timeout.flow.session_state(), SessionState::Waiting);
        assert_eq!(stored_wavs(&timeout.store_dir), 0);
        assert!(display_keys(&timeout.keys).is_empty());
    }

    #[test]
    fn auto_send_disabled_stops_without_opening_or_pasting() {
        let mut f = fixture(false, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        assert_eq!(f.flow.status(), FlowStatus::AutoSendDisabled);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert_eq!(stored_wavs(&f.store_dir), 0);
        assert!(display_keys(&f.keys).is_empty());
    }

    #[test]
    fn send_delay_waits_before_attaching_and_can_be_cancelled() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        f.flow.set_send_delay(Duration::from_millis(20));
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        assert_eq!(f.flow.stage(), FlowStage::WaitingToSend);
        assert_eq!(f.flow.status(), FlowStatus::WaitingToSend);
        assert!(f.flow.send_delay_remaining().is_some());
        f.flow.tick();
        assert_eq!(f.flow.stage(), FlowStage::WaitingToSend);
        assert!(display_keys(&f.keys).is_empty());
        std::thread::sleep(Duration::from_millis(30));
        f.flow.tick();
        assert_eq!(f.flow.stage(), FlowStage::ReadyToSend);
        assert_eq!(display_keys(&f.keys), vec!["Ctrl+Alt+Space", "Ctrl+V"]);
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::Sent);

        let mut cancelled = fixture(true, Duration::ZERO, RUNNING);
        cancelled.flow.set_send_delay(Duration::from_secs(5));
        assert!(cancelled.flow.on_wake_detected());
        cancelled.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        assert_eq!(cancelled.flow.status(), FlowStatus::WaitingToSend);
        cancelled.flow.cancel();
        assert_eq!(cancelled.flow.status(), FlowStatus::Cancelled);
        assert_eq!(stored_wavs(&cancelled.store_dir), 0);
        assert!(display_keys(&cancelled.keys).is_empty());
    }

    #[test]
    fn focus_move_before_paste_sends_no_paste_or_enter() {
        let mut f = fixture_full(
            true,
            Duration::ZERO,
            RUNNING,
            Duration::from_secs(5),
            false,
            true,
        );
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::TargetChanged);
        assert_eq!(stored_wavs(&f.store_dir), 0);
        assert_eq!(display_keys(&f.keys), vec!["Ctrl+Alt+Space"]);
        let world = f.world.lock().unwrap();
        assert_eq!(world.clipboard_entries[0].bytes, b"old text");
        assert!(world.target == "Notepad.exe");
    }

    #[test]
    fn unconfirmed_attachment_and_unsafe_clipboard_never_send() {
        let mut unconfirmed = fixture(true, Duration::ZERO, RUNNING);
        unconfirmed.world.lock().unwrap().ignore_paste = true;
        assert!(unconfirmed.flow.on_wake_detected());
        unconfirmed.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        unconfirmed.flow.tick();
        assert_eq!(
            unconfirmed.flow.status(),
            FlowStatus::AttachmentNotConfirmed
        );
        assert!(!display_keys(&unconfirmed.keys).iter().any(|k| k == "Enter"));
        assert_eq!(stored_wavs(&unconfirmed.store_dir), 0);
        assert_eq!(
            unconfirmed.world.lock().unwrap().clipboard_entries[0].bytes,
            b"old text"
        );

        let mut unsafe_clip = fixture(true, Duration::ZERO, RUNNING);
        unsafe_clip.world.lock().unwrap().clipboard_unsafe = true;
        assert!(unsafe_clip.flow.on_wake_detected());
        unsafe_clip.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        unsafe_clip.flow.tick();
        assert_eq!(unsafe_clip.flow.status(), FlowStatus::ClipboardUnsafe);
        assert!(!display_keys(&unsafe_clip.keys)
            .iter()
            .any(|k| k == "Ctrl+V" || k == "Enter"));
        assert_eq!(stored_wavs(&unsafe_clip.store_dir), 0);
        assert_eq!(
            unsafe_clip.world.lock().unwrap().clipboard_entries[0].bytes,
            b"old text"
        );
    }

    #[test]
    fn duplicate_wake_and_stale_events_are_ignored() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        assert!(!f.flow.on_wake_detected());
        f.flow.cancel();
        assert!(f.flow.take_detection_resume());
        // Delayed events from the cancelled session must not create a WAV or
        // send anything in the next waiting state.
        f.flow.on_speech_started();
        f.flow.on_no_speech();
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::Cancelled);
        assert_eq!(stored_wavs(&f.store_dir), 0);
        assert!(display_keys(&f.keys).is_empty());
    }

    #[test]
    fn session_returns_to_waiting_and_reuses_overlay_without_retoggle() {
        let mut f = fixture(true, Duration::ZERO, RUNNING);
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.2f32; 100], 1_000);
        f.flow.tick();
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::Sent);
        assert_eq!(f.flow.session_state(), SessionState::Waiting);
        assert!(f.flow.launcher().is_quick_access_open());

        // The next wake reuses the already-open overlay: no second shortcut.
        assert!(f.flow.on_wake_detected());
        f.flow.on_utterance_ready(&[0.3f32; 100], 1_000);
        f.flow.tick();
        f.flow.tick();
        assert_eq!(f.flow.status(), FlowStatus::Sent);
        assert_eq!(
            display_keys(&f.keys),
            vec!["Ctrl+Alt+Space", "Ctrl+V", "Enter", "Ctrl+V", "Enter"]
        );
    }
}
