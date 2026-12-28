//! Muse readiness detection and concurrent launch coordination (#24).
//!
//! If Muse is already running (including tray-resident), no launch is sent
//! and readiness is reported immediately. Otherwise `hatch://` is opened while
//! the utterance is still being recorded, and readiness is reported only once
//! the process is actually observed. A timeout is a failure, not a fixed wait
//! treated as success.

use std::time::{Duration, Instant};

use thiserror::Error;

use super::backend::{LaunchError, UriOpener, HATCH_URI};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MusePresenceStatus {
    Running,
    NotRunning,
    Unknown,
}

pub trait PresenceProbe: Send {
    fn status(&self) -> MusePresenceStatus;
}

#[derive(Debug, Default)]
pub struct SystemPresenceProbe;

impl PresenceProbe for SystemPresenceProbe {
    fn status(&self) -> MusePresenceStatus {
        #[cfg(target_os = "windows")]
        {
            match windows_muse_process_running() {
                Some(true) => MusePresenceStatus::Running,
                Some(false) => MusePresenceStatus::NotRunning,
                None => MusePresenceStatus::Unknown,
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            MusePresenceStatus::Unknown
        }
    }
}

#[cfg(target_os = "windows")]
fn windows_muse_process_running() -> Option<bool> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: Snapshot handles are checked and closed; the entry buffer is a
    // stack-owned POD structure whose size is initialized as Win32 requires.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return None;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|unit| *unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if matches!(
                    name.to_ascii_lowercase().as_str(),
                    "muse.exe" | "muse" | "muse.root.exe" | "muse.root"
                ) {
                    found = true;
                    break;
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        Some(found)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MusePreparationConfig {
    pub timeout: Duration,
}

impl Default for MusePreparationConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrepUpdate {
    Pending,
    Ready { launched_by_us: bool },
    Failed(LaunchError),
    TimedOut,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PreparationError {
    #[error("could not check whether Muse is running")]
    PresenceUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrepState {
    Idle,
    Launching {
        launched_by_us: bool,
    },
    Ready {
        launched_by_us: bool,
        reported: bool,
    },
    Failed {
        reported: bool,
    },
    TimedOut {
        reported: bool,
    },
}

pub struct MusePreparation {
    probe: Box<dyn PresenceProbe>,
    opener: Box<dyn UriOpener>,
    config: MusePreparationConfig,
    state: PrepState,
    started_at: Option<Instant>,
    last_failure: Option<LaunchError>,
}

impl MusePreparation {
    pub fn new(
        probe: Box<dyn PresenceProbe>,
        opener: Box<dyn UriOpener>,
        config: MusePreparationConfig,
    ) -> Self {
        Self {
            probe,
            opener,
            config,
            state: PrepState::Idle,
            started_at: None,
            last_failure: None,
        }
    }

    pub fn system(config: MusePreparationConfig) -> Self {
        Self::new(
            Box::new(SystemPresenceProbe),
            Box::new(super::backend::SystemUriOpener),
            config,
        )
    }

    /// Starts readiness observation. Ready may be reported immediately when
    /// Muse is already running; otherwise `hatch://` is opened once.
    pub fn begin(&mut self) -> PrepUpdate {
        self.started_at = None;
        self.last_failure = None;
        match self.probe.status() {
            MusePresenceStatus::Running => {
                self.state = PrepState::Ready {
                    launched_by_us: false,
                    reported: false,
                };
                self.take_update()
            }
            MusePresenceStatus::Unknown => {
                self.state = PrepState::Failed { reported: false };
                self.last_failure = Some(LaunchError::PresenceUnavailable);
                self.take_update()
            }
            MusePresenceStatus::NotRunning => match self.opener.open_uri(HATCH_URI) {
                Ok(()) => {
                    self.state = PrepState::Launching {
                        launched_by_us: true,
                    };
                    self.started_at = Some(Instant::now());
                    PrepUpdate::Pending
                }
                Err(error) => {
                    self.state = PrepState::Failed { reported: false };
                    self.last_failure = Some(error);
                    self.take_update()
                }
            },
        }
    }

    /// Observes readiness without blocking. Ready/Failed/TimedOut are each
    /// returned at most once.
    pub fn poll(&mut self) -> PrepUpdate {
        if matches!(self.state, PrepState::Launching { .. }) {
            match self.probe.status() {
                MusePresenceStatus::Running => {
                    let launched_by_us = matches!(
                        self.state,
                        PrepState::Launching {
                            launched_by_us: true
                        }
                    );
                    self.state = PrepState::Ready {
                        launched_by_us,
                        reported: false,
                    };
                }
                MusePresenceStatus::NotRunning | MusePresenceStatus::Unknown => {
                    let elapsed = self
                        .started_at
                        .map(|started| started.elapsed())
                        .unwrap_or(Duration::MAX);
                    if elapsed >= self.config.timeout {
                        self.state = PrepState::TimedOut { reported: false };
                    } else {
                        return PrepUpdate::Pending;
                    }
                }
            }
        }
        self.take_update()
    }

    fn take_update(&mut self) -> PrepUpdate {
        match self.state {
            PrepState::Ready {
                launched_by_us,
                reported: false,
            } => {
                self.state = PrepState::Ready {
                    launched_by_us,
                    reported: true,
                };
                PrepUpdate::Ready { launched_by_us }
            }
            PrepState::Failed { reported: false } => {
                self.state = PrepState::Failed { reported: true };
                PrepUpdate::Failed(
                    self.last_failure
                        .clone()
                        .unwrap_or(LaunchError::PresenceUnavailable),
                )
            }
            PrepState::TimedOut { reported: false } => {
                self.state = PrepState::TimedOut { reported: true };
                PrepUpdate::TimedOut
            }
            _ => PrepUpdate::Pending,
        }
    }

    /// Stops waiting for this session without sending any input. An already
    /// launched Muse process is left alone.
    pub fn abandon(&mut self) {
        self.state = PrepState::Idle;
        self.started_at = None;
        self.last_failure = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::sync::{Arc, Mutex};

    const NOT_RUNNING: u8 = 0;
    const RUNNING: u8 = 1;
    const UNKNOWN: u8 = 2;

    struct MockProbe(Arc<AtomicU8>);
    impl PresenceProbe for MockProbe {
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
        fail: bool,
    }
    impl UriOpener for MockOpener {
        fn open_uri(&self, uri: &str) -> Result<(), LaunchError> {
            if self.fail {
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

    fn preparation(
        status: Arc<AtomicU8>,
        opener: Arc<MockOpener>,
        timeout: Duration,
    ) -> MusePreparation {
        MusePreparation::new(
            Box::new(MockProbe(status)),
            Box::new(SharedOpener(opener)),
            MusePreparationConfig { timeout },
        )
    }

    #[test]
    fn already_running_reports_ready_once_without_relaunch() {
        let status = Arc::new(AtomicU8::new(RUNNING));
        let opener = Arc::new(MockOpener::default());
        let mut prep = preparation(status, opener.clone(), Duration::from_secs(1));
        assert_eq!(
            prep.begin(),
            PrepUpdate::Ready {
                launched_by_us: false
            }
        );
        assert!(opener.opened.lock().unwrap().is_empty());
        assert_eq!(prep.poll(), PrepUpdate::Pending);
    }

    #[test]
    fn not_running_launches_hatch_and_reports_ready_only_when_observed() {
        let status = Arc::new(AtomicU8::new(NOT_RUNNING));
        let opener = Arc::new(MockOpener::default());
        let mut prep = preparation(status.clone(), opener.clone(), Duration::from_secs(1));
        assert_eq!(prep.begin(), PrepUpdate::Pending);
        assert_eq!(opener.opened.lock().unwrap().as_slice(), &["hatch://"]);
        assert_eq!(prep.poll(), PrepUpdate::Pending);

        status.store(RUNNING, Ordering::SeqCst);
        assert_eq!(
            prep.poll(),
            PrepUpdate::Ready {
                launched_by_us: true
            }
        );
        assert_eq!(prep.poll(), PrepUpdate::Pending);
        assert_eq!(opener.opened.lock().unwrap().len(), 1);
    }

    #[test]
    fn timeout_is_not_treated_as_ready() {
        let status = Arc::new(AtomicU8::new(NOT_RUNNING));
        let opener = Arc::new(MockOpener::default());
        let mut prep = preparation(status, opener, Duration::ZERO);
        assert_eq!(prep.begin(), PrepUpdate::Pending);
        assert_eq!(prep.poll(), PrepUpdate::TimedOut);
        assert_eq!(prep.poll(), PrepUpdate::Pending);
    }

    #[test]
    fn unknown_presence_and_launch_failure_never_report_ready() {
        let status = Arc::new(AtomicU8::new(UNKNOWN));
        let opener = Arc::new(MockOpener::default());
        let mut prep = preparation(status, opener.clone(), Duration::from_secs(1));
        assert_eq!(
            prep.begin(),
            PrepUpdate::Failed(LaunchError::PresenceUnavailable)
        );
        assert!(opener.opened.lock().unwrap().is_empty());

        let status = Arc::new(AtomicU8::new(NOT_RUNNING));
        let failing = Arc::new(MockOpener {
            opened: Mutex::new(Vec::new()),
            fail: true,
        });
        let mut prep = preparation(status, failing, Duration::from_secs(1));
        assert!(matches!(prep.begin(), PrepUpdate::Failed(_)));
    }
}
