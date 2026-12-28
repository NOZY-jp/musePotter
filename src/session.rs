//! Single-session state control.
//!
//! M1 deliberately does not open Quick Access or send audio when a wake event
//! arrives. It only transitions into listening and pauses detection; the later
//! send flow waits for both the utterance and Muse readiness. The product path
//! therefore has no way to trigger a Quick Access toggle from a wake event.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Waiting,
    Listening,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WakeOutcome {
    EnteredListening,
    Ignored,
}

pub struct SessionController {
    state: SessionState,
    accepted_wake_events: u64,
    auto_send_enabled: bool,
}

impl Default for SessionController {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionController {
    pub fn new() -> Self {
        Self::with_auto_send(false)
    }

    /// Construction with an explicit sending policy. The default is off until
    /// #16 verification enables the developer flow.
    pub fn with_auto_send(auto_send_enabled: bool) -> Self {
        Self {
            state: SessionState::Waiting,
            accepted_wake_events: 0,
            auto_send_enabled,
        }
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    pub fn is_detection_allowed(&self) -> bool {
        self.state == SessionState::Waiting
    }

    pub fn accepted_wake_events(&self) -> u64 {
        self.accepted_wake_events
    }

    /// Automatic sending stays off unless explicitly enabled for verified
    /// flows; wake sessions without that opt-in never open or send.
    pub fn auto_send_enabled(&self) -> bool {
        self.auto_send_enabled
    }

    pub fn set_auto_send(&mut self, auto_send_enabled: bool) {
        self.auto_send_enabled = auto_send_enabled;
    }

    pub fn on_wake_detected(&mut self) -> WakeOutcome {
        if self.state == SessionState::Waiting {
            self.state = SessionState::Listening;
            self.accepted_wake_events += 1;
            WakeOutcome::EnteredListening
        } else {
            WakeOutcome::Ignored
        }
    }

    /// Cancels listening (or discards a finished utterance) and returns to
    /// waiting for the next call. Returns whether state changed.
    pub fn cancel_listening(&mut self) -> bool {
        if self.state == SessionState::Listening {
            self.state = SessionState::Waiting;
            true
        } else {
            false
        }
    }

    /// Ends an utterance session; sending is not part of M1.
    pub fn finish_listening(&mut self) -> bool {
        self.cancel_listening()
    }

    pub fn pause(&mut self) -> bool {
        if self.state == SessionState::Waiting {
            self.state = SessionState::Paused;
            true
        } else {
            false
        }
    }

    pub fn resume(&mut self) -> bool {
        if self.state == SessionState::Paused {
            self.state = SessionState::Waiting;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::backend::{KeySender, LaunchError, UriOpener};
    use crate::launcher::chord::KeyChord;
    use crate::launcher::shortcuts::{ShortcutProvider, ShortcutStatus};
    use crate::launcher::MuseLauncher;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    #[test]
    fn wake_pauses_detection_until_cancelled() {
        let mut session = SessionController::new();
        assert_eq!(session.on_wake_detected(), WakeOutcome::EnteredListening);
        assert_eq!(session.state(), SessionState::Listening);
        assert!(!session.is_detection_allowed());
        assert_eq!(session.on_wake_detected(), WakeOutcome::Ignored);
        assert_eq!(session.accepted_wake_events(), 1);

        assert!(session.cancel_listening());
        assert_eq!(session.state(), SessionState::Waiting);
        assert!(session.is_detection_allowed());
        assert!(!session.cancel_listening());
    }

    #[test]
    fn pause_resume_blocks_wake_events() {
        let mut session = SessionController::new();
        assert!(session.pause());
        assert!(!session.is_detection_allowed());
        assert_eq!(session.on_wake_detected(), WakeOutcome::Ignored);
        assert!(!session.pause());
        assert!(session.resume());
        assert_eq!(session.state(), SessionState::Waiting);
        assert!(!session.resume());
    }

    #[test]
    fn m1_automatic_sending_is_disabled() {
        let session = SessionController::new();
        assert!(!session.auto_send_enabled());
    }

    struct StaticProvider(ShortcutStatus);
    impl ShortcutProvider for StaticProvider {
        fn read(&self) -> ShortcutStatus {
            self.0.clone()
        }
    }
    struct RecordingKeys(Arc<Mutex<Vec<KeyChord>>>);
    impl KeySender for RecordingKeys {
        fn send_chord(&self, chord: &KeyChord) -> Result<(), LaunchError> {
            self.0.lock().unwrap().push(*chord);
            Ok(())
        }
    }
    struct NoopUri;
    impl UriOpener for NoopUri {
        fn open_uri(&self, _uri: &str) -> Result<(), LaunchError> {
            Ok(())
        }
    }

    #[test]
    fn product_wake_flow_never_opens_quick_access() {
        let keys = Arc::new(Mutex::new(Vec::new()));
        let launcher = MuseLauncher::with_backends(
            Box::new(StaticProvider(ShortcutStatus::Detected {
                chord: KeyChord::parse("ctrlAltSpace").unwrap(),
                source: PathBuf::from("test"),
            })),
            Box::new(RecordingKeys(keys.clone())),
            Box::new(NoopUri),
        );
        let mut session = SessionController::new();

        assert_eq!(session.on_wake_detected(), WakeOutcome::EnteredListening);
        // M1 has no launcher call in the product wake path.
        assert!(keys.lock().unwrap().is_empty());
        assert!(!launcher.is_quick_access_open());
        assert!(!session.auto_send_enabled());
        assert!(session.cancel_listening());
    }
}
