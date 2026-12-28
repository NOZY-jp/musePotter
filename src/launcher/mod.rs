//! Muse integration boundary.
//!
//! `MuseLauncher` owns the replaceable pieces: where the current shortcut comes
//! from, how keys are sent, and how `hatch://` is opened. A future official API
//! can replace the key backend without touching the session or UI layers.

pub mod backend;
pub mod chord;
pub mod presence;
pub mod shortcuts;

use std::path::PathBuf;

use thiserror::Error;

use backend::{KeySender, SystemKeySender, SystemUriOpener, UriOpener, HATCH_URI};
use chord::KeyChord;
use shortcuts::{ShortcutFileProvider, ShortcutProvider, ShortcutStatus};

#[derive(Debug, Error)]
pub enum LauncherSetupError {
    #[error("shortcut store could not be created")]
    Provider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffectiveAccess {
    /// Shortcut read from Muse's own settings.
    Automatic(KeyChord),
    /// Shortcut the user pressed again explicitly after auto-detection failed.
    Manual(KeyChord),
    /// The user explicitly disabled quick access; respect it and send nothing.
    Disabled,
    /// Nothing usable is available; do not guess or send a fixed key.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenResult {
    pub used_manual_shortcut: bool,
}

pub struct MuseLauncher {
    provider: Box<dyn ShortcutProvider>,
    key_sender: Box<dyn KeySender>,
    uri_opener: Box<dyn UriOpener>,
    manual_chord: Option<KeyChord>,
    status: ShortcutStatus,
    quick_access_open: bool,
}

impl MuseLauncher {
    pub fn new(provider: Box<dyn ShortcutProvider>) -> Self {
        Self::with_backends(
            provider,
            Box::new(SystemKeySender),
            Box::new(SystemUriOpener),
        )
    }

    pub fn system() -> Self {
        Self::new(Box::new(ShortcutFileProvider::from_env()))
    }

    pub fn with_backends(
        provider: Box<dyn ShortcutProvider>,
        key_sender: Box<dyn KeySender>,
        uri_opener: Box<dyn UriOpener>,
    ) -> Self {
        let status = provider.read();
        Self {
            provider,
            key_sender,
            uri_opener,
            manual_chord: None,
            status,
            quick_access_open: false,
        }
    }

    pub fn from_roots(package_roots: Vec<PathBuf>) -> Self {
        Self::new(Box::new(ShortcutFileProvider::new(package_roots)))
    }

    pub fn status(&self) -> &ShortcutStatus {
        &self.status
    }

    /// Re-reads Muse's settings and reports whether the outcome changed.
    pub fn refresh(&mut self) -> bool {
        let next = self.provider.read();
        let changed = next != self.status;
        self.status = next;
        changed
    }

    pub fn effective_access(&self) -> EffectiveAccess {
        match &self.status {
            ShortcutStatus::Detected { chord, .. } => EffectiveAccess::Automatic(*chord),
            ShortcutStatus::Disabled => EffectiveAccess::Disabled,
            ShortcutStatus::Missing
            | ShortcutStatus::Corrupt
            | ShortcutStatus::Unsupported(_)
            | ShortcutStatus::Invalid(_)
            | ShortcutStatus::Ambiguous { .. } => match self.manual_chord {
                Some(chord) => EffectiveAccess::Manual(chord),
                None => EffectiveAccess::Unavailable,
            },
        }
    }

    /// Stores a shortcut the user pressed again. Parsing errors leave the
    /// previous value untouched.
    pub fn remember_shortcut(&mut self, raw: &str) -> Result<KeyChord, chord::ChordParseError> {
        let chord = KeyChord::parse(raw)?;
        self.manual_chord = Some(chord);
        Ok(chord)
    }

    pub fn forget_manual_shortcut(&mut self) {
        self.manual_chord = None;
    }

    pub fn manual_chord(&self) -> Option<KeyChord> {
        self.manual_chord
    }

    /// Opens Quick Access once using the currently valid shortcut.
    ///
    /// Calling this while our own open request is still tracked as open is
    /// refused so we never toggle an existing overlay closed.
    pub fn open_quick_access(&mut self) -> Result<OpenResult, backend::LaunchError> {
        self.refresh();
        if self.quick_access_open {
            return Err(backend::LaunchError::AlreadyOpen);
        }
        match self.effective_access() {
            EffectiveAccess::Automatic(chord) => {
                self.key_sender.send_chord(&chord)?;
                self.quick_access_open = true;
                Ok(OpenResult {
                    used_manual_shortcut: false,
                })
            }
            EffectiveAccess::Manual(chord) => {
                self.key_sender.send_chord(&chord)?;
                self.quick_access_open = true;
                Ok(OpenResult {
                    used_manual_shortcut: true,
                })
            }
            EffectiveAccess::Disabled => Err(backend::LaunchError::ShortcutDisabled),
            EffectiveAccess::Unavailable => Err(backend::LaunchError::ShortcutUnavailable(
                format!("{:?}", self.status),
            )),
        }
    }

    pub fn is_quick_access_open(&self) -> bool {
        self.quick_access_open
    }

    /// Ensures the overlay is open for an utterance without toggling an
    /// already-open overlay closed. If we are already tracking it as open, the
    /// existing overlay is reused and no shortcut is sent.
    pub fn ensure_quick_access_open(&mut self) -> Result<OpenResult, backend::LaunchError> {
        self.refresh();
        if self.quick_access_open {
            return Ok(OpenResult {
                used_manual_shortcut: matches!(self.effective_access(), EffectiveAccess::Manual(_)),
            });
        }
        self.open_quick_access()
    }

    /// Toggles the overlay closed only when it is tracked as open. Callers
    /// must first verify that the foreground target is still Muse so no key
    /// can be delivered to another application.
    pub fn close_quick_access(&mut self) -> Result<(), backend::LaunchError> {
        self.refresh();
        if !self.quick_access_open {
            return Ok(());
        }
        match self.effective_access() {
            EffectiveAccess::Automatic(chord) | EffectiveAccess::Manual(chord) => {
                self.key_sender.send_chord(&chord)?;
                self.quick_access_open = false;
                Ok(())
            }
            EffectiveAccess::Disabled => Err(backend::LaunchError::ShortcutDisabled),
            EffectiveAccess::Unavailable => Err(backend::LaunchError::ShortcutUnavailable(
                format!("{:?}", self.status),
            )),
        }
    }

    /// Called when the conversation/session confirms the overlay is closed.
    pub fn mark_quick_access_closed(&mut self) {
        self.quick_access_open = false;
    }

    /// Opens Muse through the supported `hatch://` scheme.
    pub fn launch_muse_hatch(&self) -> Result<(), backend::LaunchError> {
        self.uri_opener.open_uri(HATCH_URI)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tempfile::tempdir;

    struct FixedProvider(ShortcutStatus);
    impl ShortcutProvider for FixedProvider {
        fn read(&self) -> ShortcutStatus {
            self.0.clone()
        }
    }

    struct RecordingKeys {
        sent: Mutex<Vec<KeyChord>>,
        fail: bool,
    }
    impl Default for RecordingKeys {
        fn default() -> Self {
            Self {
                sent: Mutex::new(Vec::new()),
                fail: false,
            }
        }
    }
    impl KeySender for RecordingKeys {
        fn send_chord(&self, chord: &KeyChord) -> Result<(), backend::LaunchError> {
            if self.fail {
                return Err(backend::LaunchError::KeySend("mock failure".to_string()));
            }
            self.sent.lock().unwrap().push(*chord);
            Ok(())
        }
    }

    #[derive(Default)]
    struct RecordingUri {
        opened: Mutex<Vec<String>>,
    }
    impl UriOpener for RecordingUri {
        fn open_uri(&self, uri: &str) -> Result<(), backend::LaunchError> {
            self.opened.lock().unwrap().push(uri.to_string());
            Ok(())
        }
    }

    fn detected(path: &str) -> ShortcutStatus {
        ShortcutStatus::Detected {
            chord: KeyChord::parse("ctrlAltSpace").unwrap(),
            source: PathBuf::from(path),
        }
    }

    struct SharedKeys(Arc<RecordingKeys>);
    impl KeySender for SharedKeys {
        fn send_chord(&self, chord: &KeyChord) -> Result<(), backend::LaunchError> {
            self.0.send_chord(chord)
        }
    }
    struct SharedUri(Arc<RecordingUri>);
    impl UriOpener for SharedUri {
        fn open_uri(&self, uri: &str) -> Result<(), backend::LaunchError> {
            self.0.open_uri(uri)
        }
    }

    fn shared_launcher(
        status: ShortcutStatus,
    ) -> (MuseLauncher, Arc<RecordingKeys>, Arc<RecordingUri>) {
        let keys = Arc::new(RecordingKeys::default());
        let uris = Arc::new(RecordingUri::default());
        let launcher = MuseLauncher::with_backends(
            Box::new(FixedProvider(status)),
            Box::new(SharedKeys(keys.clone())),
            Box::new(SharedUri(uris.clone())),
        );
        (launcher, keys, uris)
    }

    #[test]
    fn uses_detected_shortcut_once_and_refuses_retoggle() {
        let (mut launcher, keys, _) = shared_launcher(detected("test"));
        assert!(!launcher.open_quick_access().unwrap().used_manual_shortcut);
        assert_eq!(keys.sent.lock().unwrap().len(), 1);
        assert_eq!(keys.sent.lock().unwrap()[0].display(), "Ctrl+Alt+Space");

        assert_eq!(
            launcher.open_quick_access(),
            Err(backend::LaunchError::AlreadyOpen)
        );
        assert_eq!(keys.sent.lock().unwrap().len(), 1);

        launcher.mark_quick_access_closed();
        launcher.open_quick_access().unwrap();
        assert_eq!(keys.sent.lock().unwrap().len(), 2);
    }

    #[test]
    fn invalid_or_disabled_status_never_sends_keys() {
        for status in [
            ShortcutStatus::Disabled,
            ShortcutStatus::Missing,
            ShortcutStatus::Corrupt,
            ShortcutStatus::Unsupported("future".to_string()),
            ShortcutStatus::Invalid("bad".to_string()),
            ShortcutStatus::Ambiguous { candidates: vec![] },
        ] {
            let (mut launcher, keys, _) = shared_launcher(status.clone());
            let result = launcher.open_quick_access();
            assert!(result.is_err(), "{status:?}");
            assert!(keys.sent.lock().unwrap().is_empty(), "{status:?}");
        }
    }

    #[test]
    fn disabled_respects_explicit_disable_even_with_manual_key() {
        let (mut launcher, keys, _) = shared_launcher(ShortcutStatus::Disabled);
        launcher.remember_shortcut("ctrlAltSpace").unwrap();
        assert_eq!(launcher.effective_access(), EffectiveAccess::Disabled);
        assert!(launcher.open_quick_access().is_err());
        assert!(keys.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn manual_key_is_only_a_fallback_when_auto_fails() {
        let (mut launcher, keys, _) = shared_launcher(ShortcutStatus::Missing);
        assert!(launcher.open_quick_access().is_err());
        launcher.remember_shortcut("shift+K").unwrap();
        assert_eq!(
            launcher.effective_access(),
            EffectiveAccess::Manual(KeyChord::parse("shift+K").unwrap())
        );
        launcher.open_quick_access().unwrap();
        assert_eq!(keys.sent.lock().unwrap().len(), 1);
        assert_eq!(keys.sent.lock().unwrap()[0].display(), "Shift+K");

        let (mut launcher, _, _) = shared_launcher(detected("test"));
        launcher.remember_shortcut("shift+K").unwrap();
        assert!(matches!(
            launcher.effective_access(),
            EffectiveAccess::Automatic(_)
        ));
    }

    #[test]
    fn send_failure_leaves_quick_access_closed() {
        let keys = Arc::new(RecordingKeys {
            sent: Mutex::new(Vec::new()),
            fail: true,
        });
        let uris = Arc::new(RecordingUri::default());
        let mut launcher = MuseLauncher::with_backends(
            Box::new(FixedProvider(detected("test"))),
            Box::new(SharedKeys(keys.clone())),
            Box::new(SharedUri(uris)),
        );
        assert!(matches!(
            launcher.open_quick_access(),
            Err(backend::LaunchError::KeySend(_))
        ));
        assert!(!launcher.is_quick_access_open());
        assert!(keys.sent.lock().unwrap().is_empty());
    }

    #[test]
    fn ensure_reuses_open_overlay_without_retoggle_and_close_toggles() {
        let (mut launcher, keys, _) = shared_launcher(detected("test"));
        launcher.ensure_quick_access_open().unwrap();
        assert_eq!(keys.sent.lock().unwrap().len(), 1);
        launcher.ensure_quick_access_open().unwrap();
        assert_eq!(keys.sent.lock().unwrap().len(), 1);
        assert!(launcher.is_quick_access_open());

        launcher.close_quick_access().unwrap();
        assert_eq!(keys.sent.lock().unwrap().len(), 2);
        assert!(!launcher.is_quick_access_open());
        launcher.close_quick_access().unwrap();
        assert_eq!(keys.sent.lock().unwrap().len(), 2);
    }

    #[test]
    fn hatch_launcher_uses_only_hatch_uri() {
        let (launcher, _, uris) = shared_launcher(ShortcutStatus::Missing);
        launcher.launch_muse_hatch().unwrap();
        assert_eq!(uris.opened.lock().unwrap().as_slice(), &["hatch://"]);
    }

    #[test]
    fn refresh_picks_up_changed_shortcuts() {
        let dir = tempdir().unwrap();
        let local = dir.path().join("Facebook.Muse_test").join("LocalState");
        std::fs::create_dir_all(&local).unwrap();
        let path = local.join("shortcuts.json");
        std::fs::write(
            &path,
            r#"{"version":1,"lanes":{"quickAccess":"ctrlAltSpace"}}"#,
        )
        .unwrap();
        let uris = Arc::new(RecordingUri::default());
        let keys = Arc::new(RecordingKeys::default());
        let mut launcher = MuseLauncher::with_backends(
            Box::new(ShortcutFileProvider::new(vec![dir.path().to_path_buf()])),
            Box::new(SharedKeys(keys.clone())),
            Box::new(SharedUri(uris)),
        );
        assert_eq!(
            launcher.effective_access(),
            EffectiveAccess::Automatic(KeyChord::parse("ctrlAltSpace").unwrap())
        );
        std::fs::write(&path, r#"{"version":1,"lanes":{"quickAccess":"ctrlAltK"}}"#).unwrap();
        assert!(launcher.refresh());
        assert_eq!(
            launcher.effective_access(),
            EffectiveAccess::Automatic(KeyChord::parse("ctrlAltK").unwrap())
        );
        launcher.open_quick_access().unwrap();
        assert_eq!(keys.sent.lock().unwrap()[0].display(), "Ctrl+Alt+K");
    }
}
