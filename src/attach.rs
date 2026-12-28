//! WAV attachment through Muse's Quick Access overlay (#14, #16).
//!
//! Attachment is kept out of `MuseLauncher`: this module owns clipboard
//! preservation, pasting exactly one WAV, and verifying the target before and
//! after the paste. It never sends Enter; the caller does that only after
//! `verify_ready_for_send` succeeds.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::launcher::backend::{KeySender, SystemKeySender};
use crate::launcher::chord::KeyChord;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentError {
    UnsupportedPlatform,
    AlreadyAttached,
    TargetUnavailable,
    TargetHasContent,
    TargetUnverified,
    TargetChanged,
    ClipboardBusy,
    ClipboardUnsafeSnapshot,
    ClipboardConflict,
    ClipboardUnavailable,
    ClipboardRestoreFailed,
    PasteFailed,
    AttachmentNotConfirmed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardEntry {
    pub format: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub sequence: u32,
    pub entries: Vec<ClipboardEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardToken {
    pub expected_path: PathBuf,
    pub sequence: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardRestore {
    Restored,
    Cleared,
    Conflict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardDisposition {
    NotNeeded,
    Restored,
    Cleared,
    Conflict,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupDisposition {
    NotAttached,
    Removed,
    LeftInPlaceUnverified,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalOutcome {
    Removed,
    UnsafeToRemove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentFailure {
    pub error: AttachmentError,
    pub clipboard: ClipboardDisposition,
    pub cleanup: CleanupDisposition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachmentCleanup {
    pub attachment: CleanupDisposition,
    pub clipboard: ClipboardDisposition,
}

pub trait ClipboardBackend: Send {
    fn snapshot(&mut self) -> Result<ClipboardSnapshot, AttachmentError>;
    fn write_file(
        &mut self,
        path: &Path,
        snapshot: &ClipboardSnapshot,
    ) -> Result<ClipboardToken, AttachmentError>;
    fn owns(&self, token: &ClipboardToken) -> Result<bool, AttachmentError>;
    fn restore(
        &mut self,
        snapshot: ClipboardSnapshot,
        token: &ClipboardToken,
    ) -> Result<ClipboardRestore, AttachmentError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetId {
    pub window: u64,
    pub process_id: u32,
    pub process_name: String,
}

impl TargetId {
    pub fn mock(label: &str) -> Self {
        Self {
            window: 1,
            process_id: 1,
            process_name: label.to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetInspection {
    ReadyEmpty,
    ReadyOurAttachment,
    HasExistingContent,
    WrongTarget,
    Unknown,
}

pub trait TargetProbe: Send {
    fn capture_target(&mut self) -> Result<TargetId, AttachmentError>;
    fn inspect(&self, target: &TargetId, expected_wav: Option<&Path>) -> TargetInspection;
    fn is_muse_target(&self, target: &TargetId) -> bool;
    fn remove_own_attachment(&mut self, target: &TargetId, expected_wav: &Path) -> RemovalOutcome;
}

#[derive(Debug, Clone, Copy)]
pub struct AttachmentConfig {
    pub target_attempts: u32,
    pub target_interval: Duration,
    pub verify_attempts: u32,
    pub verify_interval: Duration,
}

impl Default for AttachmentConfig {
    fn default() -> Self {
        Self {
            target_attempts: 10,
            target_interval: Duration::from_millis(50),
            verify_attempts: 20,
            verify_interval: Duration::from_millis(50),
        }
    }
}

struct ActiveAttachment {
    path: PathBuf,
    target: TargetId,
    token: ClipboardToken,
    snapshot: Option<ClipboardSnapshot>,
    clipboard: ClipboardDisposition,
    paste_sent: bool,
}

pub struct AttachmentController {
    clipboard: Box<dyn ClipboardBackend>,
    probe: Box<dyn TargetProbe>,
    keys: Box<dyn KeySender>,
    config: AttachmentConfig,
    active: Option<ActiveAttachment>,
}

impl AttachmentController {
    pub fn new(
        clipboard: Box<dyn ClipboardBackend>,
        probe: Box<dyn TargetProbe>,
        keys: Box<dyn KeySender>,
        config: AttachmentConfig,
    ) -> Self {
        Self {
            clipboard,
            probe,
            keys,
            config,
            active: None,
        }
    }

    pub fn system(config: AttachmentConfig) -> Self {
        Self::new(
            Box::new(SystemClipboard),
            Box::new(SystemTargetProbe),
            Box::new(SystemKeySender),
            config,
        )
    }

    pub fn has_active_attachment(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active.as_ref().map(|active| active.path.as_path())
    }

    pub fn foreground_is_muse(&mut self) -> bool {
        match self.probe.capture_target() {
            Ok(target) => self.probe.is_muse_target(&target),
            Err(_) => false,
        }
    }

    /// Attaches exactly the given WAV and verifies that only it is now ready
    /// to send. Enter is never sent here.
    pub fn attach(&mut self, path: &Path) -> Result<(), AttachmentFailure> {
        if self.active.is_some() {
            return Err(AttachmentFailure {
                error: AttachmentError::AlreadyAttached,
                clipboard: ClipboardDisposition::NotNeeded,
                cleanup: CleanupDisposition::NotAttached,
            });
        }

        let target = match self.wait_for_empty_target() {
            Ok(target) => target,
            Err(error) => return Err(no_active_failure(error)),
        };

        let snapshot = match self.clipboard.snapshot() {
            Ok(snapshot) => snapshot,
            Err(error) => return Err(no_active_failure(error)),
        };
        let token = match self.clipboard.write_file(path, &snapshot) {
            Ok(token) => token,
            Err(error) => {
                if error == AttachmentError::ClipboardRestoreFailed {
                    return Err(AttachmentFailure {
                        error,
                        clipboard: ClipboardDisposition::Failed,
                        cleanup: CleanupDisposition::NotAttached,
                    });
                }
                return Err(no_active_failure(error));
            }
        };
        self.active = Some(ActiveAttachment {
            path: path.to_path_buf(),
            target: target.clone(),
            token,
            snapshot: Some(snapshot),
            clipboard: ClipboardDisposition::NotNeeded,
            paste_sent: false,
        });

        // Focus can move between snapshot/write and paste. Check once more
        // before any key is sent to the foreground window.
        if self.probe.inspect(&target, None) != TargetInspection::ReadyEmpty {
            let error = if self.probe.inspect(&target, None) == TargetInspection::HasExistingContent
            {
                AttachmentError::TargetHasContent
            } else {
                AttachmentError::TargetChanged
            };
            return Err(self.rollback_no_paste(error));
        }

        let paste = KeyChord::parse("ctrl+V").expect("static chord");
        if self.keys.send_chord(&paste).is_err() {
            return Err(self.rollback_no_paste(AttachmentError::PasteFailed));
        }
        if let Some(active) = self.active.as_mut() {
            active.paste_sent = true;
        }

        let mut last_inspection = TargetInspection::Unknown;
        for attempt in 0..self.config.verify_attempts.max(1) {
            last_inspection = self.probe.inspect(&target, Some(path));
            if last_inspection == TargetInspection::ReadyOurAttachment {
                return self.finish_clipboard_restore();
            }
            if attempt + 1 < self.config.verify_attempts.max(1) {
                std::thread::sleep(self.config.verify_interval);
            }
        }

        let error = match last_inspection {
            TargetInspection::HasExistingContent => AttachmentError::TargetHasContent,
            TargetInspection::WrongTarget => AttachmentError::TargetChanged,
            TargetInspection::Unknown => AttachmentError::TargetUnverified,
            _ => AttachmentError::AttachmentNotConfirmed,
        };
        Err(self.rollback_after_paste(error))
    }

    /// Rechecks the target and the exact attachment immediately before Enter.
    pub fn verify_ready_for_send(&self, path: &Path) -> Result<(), AttachmentError> {
        let Some(active) = self.active.as_ref() else {
            return Err(AttachmentError::AttachmentNotConfirmed);
        };
        if active.path != path {
            return Err(AttachmentError::AttachmentNotConfirmed);
        }
        match self.probe.inspect(&active.target, Some(path)) {
            TargetInspection::ReadyOurAttachment => Ok(()),
            TargetInspection::HasExistingContent => Err(AttachmentError::TargetHasContent),
            TargetInspection::WrongTarget => Err(AttachmentError::TargetChanged),
            TargetInspection::Unknown => Err(AttachmentError::TargetUnverified),
            TargetInspection::ReadyEmpty => Err(AttachmentError::AttachmentNotConfirmed),
        }
    }

    /// Safely removes our own attachment on cancel. If the probe cannot verify
    /// that only our attachment is present, no input is sent and the caller is
    /// told it may remain.
    pub fn cancel_active(&mut self) -> AttachmentCleanup {
        let Some(active) = self.active.take() else {
            return AttachmentCleanup {
                attachment: CleanupDisposition::NotAttached,
                clipboard: ClipboardDisposition::NotNeeded,
            };
        };
        let attachment = self.try_remove_attachment(&active);
        let clipboard = self.restore_if_needed(active.snapshot, &active.token, active.clipboard);
        AttachmentCleanup {
            attachment,
            clipboard,
        }
    }

    /// Clears controller state without sending any input (used when the send
    /// result is unknown and a retry/cleanup key could cause a second action).
    pub fn release_without_input(&mut self) -> AttachmentCleanup {
        let Some(active) = self.active.take() else {
            return AttachmentCleanup {
                attachment: CleanupDisposition::NotAttached,
                clipboard: ClipboardDisposition::NotNeeded,
            };
        };
        let clipboard = self.restore_if_needed(active.snapshot, &active.token, active.clipboard);
        AttachmentCleanup {
            attachment: if active.paste_sent {
                CleanupDisposition::LeftInPlaceUnverified
            } else {
                CleanupDisposition::NotAttached
            },
            clipboard,
        }
    }

    /// Marks the confirmed attachment as sent and returns its path so the
    /// caller can retain it until Muse has finished reading it.
    pub fn complete_sent(&mut self) -> Option<PathBuf> {
        self.active.take().map(|active| active.path)
    }

    fn wait_for_empty_target(&mut self) -> Result<TargetId, AttachmentError> {
        let mut last_error = AttachmentError::TargetUnavailable;
        for attempt in 0..self.config.target_attempts.max(1) {
            match self.probe.capture_target() {
                Ok(target) => match self.probe.inspect(&target, None) {
                    TargetInspection::ReadyEmpty => return Ok(target),
                    TargetInspection::HasExistingContent | TargetInspection::ReadyOurAttachment => {
                        return Err(AttachmentError::TargetHasContent);
                    }
                    TargetInspection::Unknown => {
                        return Err(AttachmentError::TargetUnverified);
                    }
                    TargetInspection::WrongTarget => {
                        last_error = AttachmentError::TargetChanged;
                    }
                },
                Err(error) => last_error = error,
            }
            if attempt + 1 < self.config.target_attempts.max(1) {
                std::thread::sleep(self.config.target_interval);
            }
        }
        Err(last_error)
    }

    fn finish_clipboard_restore(&mut self) -> Result<(), AttachmentFailure> {
        let Some(mut active) = self.active.take() else {
            return Err(no_active_failure(AttachmentError::AttachmentNotConfirmed));
        };
        let outcome =
            self.restore_if_needed(active.snapshot.take(), &active.token, active.clipboard);
        active.clipboard = outcome;
        match outcome {
            ClipboardDisposition::Conflict => {
                Err(self.rollback_taken(active, AttachmentError::ClipboardConflict))
            }
            ClipboardDisposition::Failed => {
                Err(self.rollback_taken(active, AttachmentError::ClipboardUnavailable))
            }
            _ => {
                self.active = Some(active);
                Ok(())
            }
        }
    }

    fn restore_if_needed(
        &mut self,
        snapshot: Option<ClipboardSnapshot>,
        token: &ClipboardToken,
        existing: ClipboardDisposition,
    ) -> ClipboardDisposition {
        let Some(snapshot) = snapshot else {
            return existing;
        };
        match self.clipboard.restore(snapshot, token) {
            Ok(ClipboardRestore::Restored) => ClipboardDisposition::Restored,
            Ok(ClipboardRestore::Cleared) => ClipboardDisposition::Cleared,
            Ok(ClipboardRestore::Conflict) => ClipboardDisposition::Conflict,
            Err(AttachmentError::ClipboardConflict) => ClipboardDisposition::Conflict,
            Err(_) => ClipboardDisposition::Failed,
        }
    }

    fn rollback_no_paste(&mut self, error: AttachmentError) -> AttachmentFailure {
        let Some(active) = self.active.take() else {
            return no_active_failure(error);
        };
        let clipboard = self.restore_if_needed(active.snapshot, &active.token, active.clipboard);
        AttachmentFailure {
            error: if clipboard == ClipboardDisposition::Conflict {
                AttachmentError::ClipboardConflict
            } else {
                error
            },
            clipboard,
            cleanup: CleanupDisposition::NotAttached,
        }
    }

    fn rollback_after_paste(&mut self, error: AttachmentError) -> AttachmentFailure {
        let Some(active) = self.active.take() else {
            return no_active_failure(error);
        };
        self.rollback_taken(active, error)
    }

    fn rollback_taken(
        &mut self,
        active: ActiveAttachment,
        error: AttachmentError,
    ) -> AttachmentFailure {
        let cleanup = self.try_remove_attachment(&active);
        let clipboard = self.restore_if_needed(active.snapshot, &active.token, active.clipboard);
        AttachmentFailure {
            error: if clipboard == ClipboardDisposition::Conflict {
                AttachmentError::ClipboardConflict
            } else {
                error
            },
            clipboard,
            cleanup,
        }
    }

    fn try_remove_attachment(&mut self, active: &ActiveAttachment) -> CleanupDisposition {
        match self.probe.inspect(&active.target, Some(&active.path)) {
            TargetInspection::ReadyEmpty => CleanupDisposition::NotAttached,
            TargetInspection::ReadyOurAttachment => {
                match self
                    .probe
                    .remove_own_attachment(&active.target, &active.path)
                {
                    RemovalOutcome::Removed => {
                        if self.probe.inspect(&active.target, None) == TargetInspection::ReadyEmpty
                        {
                            CleanupDisposition::Removed
                        } else {
                            CleanupDisposition::LeftInPlaceUnverified
                        }
                    }
                    RemovalOutcome::UnsafeToRemove => CleanupDisposition::LeftInPlaceUnverified,
                }
            }
            _ => CleanupDisposition::LeftInPlaceUnverified,
        }
    }
}

fn no_active_failure(error: AttachmentError) -> AttachmentFailure {
    AttachmentFailure {
        error,
        clipboard: ClipboardDisposition::NotNeeded,
        cleanup: CleanupDisposition::NotAttached,
    }
}

#[derive(Debug, Default)]
pub struct SystemClipboard;

#[cfg(not(target_os = "windows"))]
impl ClipboardBackend for SystemClipboard {
    fn snapshot(&mut self) -> Result<ClipboardSnapshot, AttachmentError> {
        Err(AttachmentError::UnsupportedPlatform)
    }

    fn write_file(
        &mut self,
        _path: &Path,
        _snapshot: &ClipboardSnapshot,
    ) -> Result<ClipboardToken, AttachmentError> {
        Err(AttachmentError::UnsupportedPlatform)
    }

    fn owns(&self, _token: &ClipboardToken) -> Result<bool, AttachmentError> {
        Err(AttachmentError::UnsupportedPlatform)
    }

    fn restore(
        &mut self,
        _snapshot: ClipboardSnapshot,
        _token: &ClipboardToken,
    ) -> Result<ClipboardRestore, AttachmentError> {
        Err(AttachmentError::UnsupportedPlatform)
    }
}

#[cfg(target_os = "windows")]
impl ClipboardBackend for SystemClipboard {
    fn snapshot(&mut self) -> Result<ClipboardSnapshot, AttachmentError> {
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EnumClipboardFormats, GetClipboardData, GetClipboardSequenceNumber,
        };
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

        open_clipboard()?;
        let result = (|| -> Result<ClipboardSnapshot, AttachmentError> {
            let sequence = unsafe { GetClipboardSequenceNumber() };
            let mut entries = Vec::new();
            let mut format = 0u32;
            loop {
                format = unsafe { EnumClipboardFormats(format) };
                if format == 0 {
                    break;
                }
                if !is_preservable_global_format(format) {
                    return Err(AttachmentError::ClipboardUnsafeSnapshot);
                }
                let handle = unsafe { GetClipboardData(format) };
                if handle.is_null() {
                    return Err(AttachmentError::ClipboardUnsafeSnapshot);
                }
                let size = unsafe { GlobalSize(handle) };
                if size == 0 {
                    return Err(AttachmentError::ClipboardUnsafeSnapshot);
                }
                let ptr = unsafe { GlobalLock(handle) };
                if ptr.is_null() {
                    return Err(AttachmentError::ClipboardUnsafeSnapshot);
                }
                let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, size) }.to_vec();
                unsafe {
                    GlobalUnlock(handle);
                }
                entries.push(ClipboardEntry { format, bytes });
            }
            Ok(ClipboardSnapshot { sequence, entries })
        })();
        unsafe {
            CloseClipboard();
        }
        result
    }

    fn write_file(
        &mut self,
        path: &Path,
        snapshot: &ClipboardSnapshot,
    ) -> Result<ClipboardToken, AttachmentError> {
        use std::os::windows::ffi::OsStrExt;
        use std::ptr::write_unaligned;
        use windows_sys::Win32::Foundation::{GlobalFree, POINT};
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{
            GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
        };
        use windows_sys::Win32::System::Ole::CF_HDROP;
        use windows_sys::Win32::UI::Shell::DROPFILES;

        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        wide.push(0);
        wide.push(0);
        let header_size = std::mem::size_of::<DROPFILES>();
        let total_bytes = header_size + wide.len() * 2;

        let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, total_bytes) };
        if handle.is_null() {
            return Err(AttachmentError::ClipboardUnavailable);
        }
        let ptr = unsafe { GlobalLock(handle) };
        if ptr.is_null() {
            unsafe {
                GlobalFree(handle);
            }
            return Err(AttachmentError::ClipboardUnavailable);
        }
        let bytes_ptr = ptr as *mut u8;
        let dropfiles = DROPFILES {
            pFiles: header_size as u32,
            pt: POINT { x: 0, y: 0 },
            fNC: 0,
            fWide: 1,
        };
        unsafe {
            write_unaligned(bytes_ptr as *mut DROPFILES, dropfiles);
            for (index, unit) in wide.iter().enumerate() {
                write_unaligned(bytes_ptr.add(header_size + index * 2) as *mut u16, *unit);
            }
            GlobalUnlock(handle);
        }

        if let Err(error) = open_clipboard() {
            unsafe {
                GlobalFree(handle);
            }
            return Err(error);
        }
        let mut emptied = false;
        let mut result = (|| -> Result<ClipboardToken, AttachmentError> {
            let current = unsafe { GetClipboardSequenceNumber() };
            if current != snapshot.sequence {
                return Err(AttachmentError::ClipboardConflict);
            }
            if unsafe { EmptyClipboard() } == 0 {
                return Err(AttachmentError::ClipboardUnavailable);
            }
            emptied = true;
            let set = unsafe { SetClipboardData(CF_HDROP as u32, handle) };
            if set.is_null() {
                return Err(AttachmentError::ClipboardUnavailable);
            }
            let sequence = unsafe { GetClipboardSequenceNumber() };
            Ok(ClipboardToken {
                expected_path: path.to_path_buf(),
                sequence,
            })
        })();
        if result.is_err() {
            // SetClipboardData transfers ownership only on success.
            unsafe {
                GlobalFree(handle);
            }
            if emptied {
                // We emptied the clipboard just before failing; restore the
                // snapshot now while we still own the open clipboard.
                let mut restored = true;
                for entry in &snapshot.entries {
                    if write_global_format_locked(entry.format, &entry.bytes).is_err() {
                        restored = false;
                    }
                }
                if !restored {
                    result = Err(AttachmentError::ClipboardRestoreFailed);
                }
            }
        }
        unsafe {
            CloseClipboard();
        }
        result
    }

    fn owns(&self, token: &ClipboardToken) -> Result<bool, AttachmentError> {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let sequence = unsafe { GetClipboardSequenceNumber() };
        Ok(sequence == token.sequence)
    }

    fn restore(
        &mut self,
        snapshot: ClipboardSnapshot,
        token: &ClipboardToken,
    ) -> Result<ClipboardRestore, AttachmentError> {
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardSequenceNumber,
        };

        open_clipboard()?;
        let result = (|| -> Result<ClipboardRestore, AttachmentError> {
            if unsafe { GetClipboardSequenceNumber() } != token.sequence {
                return Ok(ClipboardRestore::Conflict);
            }
            if unsafe { EmptyClipboard() } == 0 {
                return Err(AttachmentError::ClipboardUnavailable);
            }
            for entry in &snapshot.entries {
                write_global_format_locked(entry.format, &entry.bytes)?;
            }
            if snapshot.entries.is_empty() {
                Ok(ClipboardRestore::Cleared)
            } else {
                Ok(ClipboardRestore::Restored)
            }
        })();
        unsafe {
            CloseClipboard();
        }
        result
    }
}

#[cfg(target_os = "windows")]
fn open_clipboard() -> Result<(), AttachmentError> {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    for attempt in 0..20 {
        let ok = unsafe { OpenClipboard(std::ptr::null_mut()) };
        if ok != 0 {
            return Ok(());
        }
        if attempt + 1 < 20 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Err(AttachmentError::ClipboardBusy)
}

#[cfg(target_os = "windows")]
fn is_preservable_global_format(format: u32) -> bool {
    // GDI/owner-display/display-render/private formats are handles or
    // synthetic renderings, not HGLOBAL memory, so they cannot be duplicated
    // byte-for-byte safely. CF_DSP* formats are 0x81, 0x82, 0x83, 0x8E.
    !matches!(format, 2 | 3 | 9 | 14)
        && !(0x0080..=0x008f).contains(&format)
        && !(0x0200..=0x03ff).contains(&format)
        && format != 0
}

#[cfg(target_os = "windows")]
fn write_global_format_locked(format: u32, bytes: &[u8]) -> Result<(), AttachmentError> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::SetClipboardData;
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };

    if bytes.is_empty() {
        return Err(AttachmentError::ClipboardUnsafeSnapshot);
    }
    let handle = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) };
    if handle.is_null() {
        return Err(AttachmentError::ClipboardUnavailable);
    }
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
        unsafe {
            GlobalFree(handle);
        }
        return Err(AttachmentError::ClipboardUnavailable);
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        GlobalUnlock(handle);
    }
    let set = unsafe { SetClipboardData(format, handle) };
    if set.is_null() {
        unsafe {
            GlobalFree(handle);
        }
        return Err(AttachmentError::ClipboardUnavailable);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeControl {
    Edit,
    Document,
    Button,
    Text,
    ListItem,
    Hyperlink,
    Group,
    Pane,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeElement {
    pub control: ProbeControl,
    pub name: String,
    pub automation_id: String,
    /// `Some` only when the control exposes a readable value; `None` means
    /// the value could not be read and the probe must fail closed.
    pub value: Option<String>,
    pub focused: bool,
    pub offscreen: bool,
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeObservation {
    pub readable: bool,
    pub elements: Vec<ProbeElement>,
}

/// Evaluates a captured accessibility tree without touching Windows APIs.
///
/// The only accept states are an empty, focused, enabled Edit control with
/// no attachment-like content, and (after pasting) the same empty input with
/// exactly our own WAV visibly attached and no other attachment signals.
/// Anything ambiguous or unreadable fails closed.
pub fn evaluate_probe(
    observation: &ProbeObservation,
    expected_wav: Option<&Path>,
) -> TargetInspection {
    if !observation.readable {
        return TargetInspection::Unknown;
    }

    let mut focused = observation
        .elements
        .iter()
        .filter(|element| element.focused);
    let Some(input) = focused.next() else {
        return TargetInspection::Unknown;
    };
    if focused.next().is_some() {
        return TargetInspection::Unknown;
    }
    if input.control != ProbeControl::Edit || !input.enabled || input.offscreen {
        return TargetInspection::Unknown;
    }
    match input.value.as_deref() {
        Some("") => {}
        Some(_) => return TargetInspection::HasExistingContent,
        None => return TargetInspection::Unknown,
    }

    let expected = match expected_wav {
        Some(path) => match path.file_name().and_then(|name| name.to_str()) {
            Some(name) if !name.is_empty() => Some(name.to_lowercase()),
            _ => return TargetInspection::Unknown,
        },
        None => None,
    };

    let mut expected_mentions = 0usize;
    let mut other_file_like = 0usize;
    let mut generic_remove = 0usize;
    for element in &observation.elements {
        if std::ptr::eq(element, input) {
            continue;
        }
        let texts = [element.name.as_str(), element.automation_id.as_str()];
        // Check exact-token presence and other attachment signals independently
        // so mixed labels such as `our.wav notes.pdf` cannot skip validation.
        let mentions_expected = expected.as_deref().is_some_and(|filename| {
            texts
                .iter()
                .any(|text| text_contains_exact_file_name(text, filename))
        });
        let has_other_file = texts
            .iter()
            .any(|text| text_has_other_file_name(text, expected.as_deref()));
        let has_generic_remove = texts.iter().any(|text| is_generic_remove_label(text));
        if mentions_expected {
            expected_mentions += 1;
        }
        if has_other_file {
            other_file_like += 1;
        }
        if has_generic_remove {
            generic_remove += 1;
        }
    }

    match expected {
        None => {
            if other_file_like > 0 || generic_remove > 0 {
                TargetInspection::HasExistingContent
            } else {
                TargetInspection::ReadyEmpty
            }
        }
        Some(_) => {
            if other_file_like > 0 {
                TargetInspection::HasExistingContent
            } else if expected_mentions > 0 {
                if generic_remove <= expected_mentions {
                    TargetInspection::ReadyOurAttachment
                } else {
                    TargetInspection::HasExistingContent
                }
            } else if generic_remove > 0 {
                TargetInspection::HasExistingContent
            } else {
                TargetInspection::ReadyEmpty
            }
        }
    }
}

fn is_generic_remove_label(text: &str) -> bool {
    matches!(
        text.trim().to_lowercase().as_str(),
        "remove attachment"
            | "remove file"
            | "delete attachment"
            | "delete file"
            | "添付ファイルを削除"
            | "添付を削除"
            | "ファイルを削除"
    )
}

/// Detects attachment-like file names in accessible labels. Tokens are split
/// with Unicode-aware `str::split`, so multibyte delimiters never slice inside
/// a character. Only known extensions count, which avoids version strings such
/// as `7.19.0.0`, while numeric recording stems such as `1.wav` still count.
fn text_contains_exact_file_name(text: &str, expected_lower: &str) -> bool {
    file_tokens(text).any(|token| token.trim_end_matches('.').to_lowercase() == expected_lower)
}

fn text_has_other_file_name(text: &str, expected_lower: Option<&str>) -> bool {
    file_tokens(text).any(|token| {
        let token = token.trim_end_matches('.');
        if token.is_empty() {
            return false;
        }
        let lower = token.to_lowercase();
        if expected_lower == Some(lower.as_str()) {
            return false;
        }
        token_looks_like_file_name(&lower)
    })
}

fn file_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '(' | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '「'
                    | '」'
                    | '『'
                    | '』'
                    | '"'
                    | '\''
                    | '<'
                    | '>'
                    | '|'
                    | ','
                    | ';'
                    | ':'
                    | '、'
                    | '。'
                    | '/'
                    | '\\'
            )
    })
    .filter(|token| !token.is_empty())
}

fn token_looks_like_file_name(lower: &str) -> bool {
    const EXTENSIONS: &[&str] = &[
        "wav", "mp3", "m4a", "ogg", "flac", "aac", "opus", "wma", "mp4", "mov", "webm", "mkv",
        "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "svg", "pdf", "txt", "md", "rtf",
        "doc", "docx", "xls", "xlsx", "ppt", "pptx", "csv", "json", "zip", "gz", "tar", "7z",
    ];
    let Some(dot) = lower.rfind('.') else {
        return false;
    };
    let stem = &lower[..dot];
    let extension = &lower[dot + 1..];
    !stem.is_empty() && EXTENSIONS.contains(&extension)
}

#[derive(Debug, Default)]
pub struct SystemTargetProbe;

#[cfg(not(target_os = "windows"))]
impl TargetProbe for SystemTargetProbe {
    fn capture_target(&mut self) -> Result<TargetId, AttachmentError> {
        Err(AttachmentError::UnsupportedPlatform)
    }

    fn inspect(&self, _target: &TargetId, _expected_wav: Option<&Path>) -> TargetInspection {
        TargetInspection::Unknown
    }

    fn is_muse_target(&self, _target: &TargetId) -> bool {
        false
    }

    fn remove_own_attachment(
        &mut self,
        _target: &TargetId,
        _expected_wav: &Path,
    ) -> RemovalOutcome {
        RemovalOutcome::UnsafeToRemove
    }
}

#[cfg(target_os = "windows")]
impl TargetProbe for SystemTargetProbe {
    fn capture_target(&mut self) -> Result<TargetId, AttachmentError> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return Err(AttachmentError::TargetUnavailable);
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return Err(AttachmentError::TargetUnavailable);
        }
        let Some(name) = windows_process_name(pid) else {
            return Err(AttachmentError::TargetUnavailable);
        };
        Ok(TargetId {
            window: hwnd as usize as u64,
            process_id: pid,
            process_name: name,
        })
    }

    fn inspect(&self, target: &TargetId, expected_wav: Option<&Path>) -> TargetInspection {
        let Ok(current) = self.capture_current_only() else {
            return TargetInspection::WrongTarget;
        };
        if current.window != target.window || current.process_id != target.process_id {
            return TargetInspection::WrongTarget;
        }
        if !is_muse_process_name(&target.process_name) {
            return TargetInspection::WrongTarget;
        }
        let Some(observation) = capture_uia_observation(target) else {
            return TargetInspection::Unknown;
        };
        // Re-check foreground ownership after the accessibility read so focus
        // moving during the capture can never produce a ready result.
        let Ok(after) = self.capture_current_only() else {
            return TargetInspection::Unknown;
        };
        if after.window != target.window || after.process_id != target.process_id {
            return TargetInspection::Unknown;
        }
        evaluate_probe(&observation, expected_wav)
    }

    fn is_muse_target(&self, target: &TargetId) -> bool {
        if !is_muse_process_name(&target.process_name) {
            return false;
        }
        match self.capture_current_only() {
            Ok(current) => {
                current.window == target.window && current.process_id == target.process_id
            }
            Err(_) => false,
        }
    }

    fn remove_own_attachment(
        &mut self,
        _target: &TargetId,
        _expected_wav: &Path,
    ) -> RemovalOutcome {
        RemovalOutcome::UnsafeToRemove
    }
}

#[cfg(target_os = "windows")]
impl SystemTargetProbe {
    fn capture_current_only(&self) -> Result<TargetId, AttachmentError> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return Err(AttachmentError::TargetUnavailable);
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
        }
        if pid == 0 {
            return Err(AttachmentError::TargetUnavailable);
        }
        let Some(name) = windows_process_name(pid) else {
            return Err(AttachmentError::TargetUnavailable);
        };
        Ok(TargetId {
            window: hwnd as usize as u64,
            process_id: pid,
            process_name: name,
        })
    }
}

#[cfg(target_os = "windows")]
fn windows_process_name(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 260];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buffer[..len as usize]);
        Some(
            Path::new(&full)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or(full),
        )
    }
}

#[cfg(target_os = "windows")]
fn is_muse_process_name(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "muse.exe" | "muse" | "muse.root.exe" | "muse.root"
    )
}

#[cfg(target_os = "windows")]
const MAX_PROBE_ELEMENTS: usize = 1024;

#[cfg(target_os = "windows")]
struct ComScope {
    initialized: bool,
}

#[cfg(target_os = "windows")]
impl Drop for ComScope {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn initialize_com() -> Option<ComScope> {
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    let result = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if result == RPC_E_CHANGED_MODE {
        return Some(ComScope { initialized: false });
    }
    if result.is_ok() {
        return Some(ComScope { initialized: true });
    }
    None
}

#[cfg(target_os = "windows")]
fn bstr_to_string(value: windows::core::BSTR) -> String {
    String::from_utf16_lossy(value.as_wide())
}

#[cfg(target_os = "windows")]
fn map_probe_control(id: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID) -> ProbeControl {
    use windows::Win32::UI::Accessibility::{
        UIA_ButtonControlTypeId, UIA_DocumentControlTypeId, UIA_EditControlTypeId,
        UIA_GroupControlTypeId, UIA_HyperlinkControlTypeId, UIA_ListItemControlTypeId,
        UIA_PaneControlTypeId, UIA_TextControlTypeId,
    };
    if id == UIA_EditControlTypeId {
        ProbeControl::Edit
    } else if id == UIA_DocumentControlTypeId {
        ProbeControl::Document
    } else if id == UIA_ButtonControlTypeId {
        ProbeControl::Button
    } else if id == UIA_TextControlTypeId {
        ProbeControl::Text
    } else if id == UIA_ListItemControlTypeId {
        ProbeControl::ListItem
    } else if id == UIA_HyperlinkControlTypeId {
        ProbeControl::Hyperlink
    } else if id == UIA_GroupControlTypeId {
        ProbeControl::Group
    } else if id == UIA_PaneControlTypeId {
        ProbeControl::Pane
    } else {
        ProbeControl::Other
    }
}

#[cfg(target_os = "windows")]
fn capture_uia_observation(target: &TargetId) -> Option<ProbeObservation> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationValuePattern, TreeScope_Subtree,
        UIA_ValuePatternId,
    };

    let _com = initialize_com()?;
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let hwnd = HWND(target.window as isize);
    let root = unsafe { uia.ElementFromHandle(hwnd) }.ok()?;
    if unsafe { root.CurrentProcessId() }.ok()? != target.process_id as i32 {
        return None;
    }
    let condition = unsafe { uia.CreateTrueCondition() }.ok()?;
    let array = unsafe { root.FindAll(TreeScope_Subtree, &condition) }.ok()?;
    let length = unsafe { array.Length() }.ok()?;
    if length < 0 || length as usize > MAX_PROBE_ELEMENTS {
        return None;
    }

    let mut elements = Vec::with_capacity(length as usize);
    for index in 0..length {
        let element = unsafe { array.GetElement(index) }.ok()?;
        let control_type = unsafe { element.CurrentControlType() }.ok()?;
        let control = map_probe_control(control_type);
        let name = bstr_to_string(unsafe { element.CurrentName() }.ok()?);
        let automation_id = bstr_to_string(unsafe { element.CurrentAutomationId() }.ok()?);
        let focused = unsafe { element.CurrentHasKeyboardFocus() }.ok()?.as_bool();
        let offscreen = unsafe { element.CurrentIsOffscreen() }.ok()?.as_bool();
        let enabled = unsafe { element.CurrentIsEnabled() }.ok()?.as_bool();
        let value = if control == ProbeControl::Edit {
            match unsafe {
                element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            } {
                Ok(pattern) => unsafe { pattern.CurrentValue() }.ok().map(bstr_to_string),
                Err(_) => None,
            }
        } else {
            None
        };
        elements.push(ProbeElement {
            control,
            name,
            automation_id,
            value,
            focused,
            offscreen,
            enabled,
        });
    }
    Some(ProbeObservation {
        readable: true,
        elements,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    struct MockClipboardState {
        sequence: u32,
        entries: Vec<ClipboardEntry>,
        file: Option<PathBuf>,
        conflict_on_restore: bool,
        unsafe_snapshot: bool,
        user_copies_on_paste: bool,
        ignore_paste: bool,
    }

    struct MockWorld {
        clipboard: MockClipboardState,
        target: String,
        state: MockTargetState,
        keys: Vec<KeyChord>,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum MockTargetState {
        Empty,
        Existing,
        Attachment(PathBuf),
        Unknown,
    }

    impl MockWorld {
        fn new() -> Self {
            Self {
                clipboard: MockClipboardState {
                    sequence: 1,
                    entries: vec![ClipboardEntry {
                        format: 13,
                        bytes: b"old text".to_vec(),
                    }],
                    file: None,
                    conflict_on_restore: false,
                    unsafe_snapshot: false,
                    user_copies_on_paste: false,
                    ignore_paste: false,
                },
                target: "Muse.exe".to_string(),
                state: MockTargetState::Empty,
                keys: Vec::new(),
            }
        }
    }

    struct MockClipboard(Arc<Mutex<MockWorld>>);
    impl ClipboardBackend for MockClipboard {
        fn snapshot(&mut self) -> Result<ClipboardSnapshot, AttachmentError> {
            let world = self.0.lock().unwrap();
            if world.clipboard.unsafe_snapshot {
                return Err(AttachmentError::ClipboardUnsafeSnapshot);
            }
            Ok(ClipboardSnapshot {
                sequence: world.clipboard.sequence,
                entries: world.clipboard.entries.clone(),
            })
        }

        fn write_file(
            &mut self,
            path: &Path,
            snapshot: &ClipboardSnapshot,
        ) -> Result<ClipboardToken, AttachmentError> {
            let mut world = self.0.lock().unwrap();
            if world.clipboard.sequence != snapshot.sequence {
                return Err(AttachmentError::ClipboardConflict);
            }
            world.clipboard.sequence += 1;
            world.clipboard.file = Some(path.to_path_buf());
            world.clipboard.entries = Vec::new();
            Ok(ClipboardToken {
                expected_path: path.to_path_buf(),
                sequence: world.clipboard.sequence,
            })
        }

        fn owns(&self, token: &ClipboardToken) -> Result<bool, AttachmentError> {
            let world = self.0.lock().unwrap();
            Ok(world.clipboard.sequence == token.sequence
                && world.clipboard.file.as_deref() == Some(token.expected_path.as_path()))
        }

        fn restore(
            &mut self,
            snapshot: ClipboardSnapshot,
            token: &ClipboardToken,
        ) -> Result<ClipboardRestore, AttachmentError> {
            let mut world = self.0.lock().unwrap();
            if world.clipboard.conflict_on_restore
                || world.clipboard.sequence != token.sequence
                || world.clipboard.file.as_deref() != Some(token.expected_path.as_path())
            {
                return Ok(ClipboardRestore::Conflict);
            }
            world.clipboard.sequence += 1;
            world.clipboard.file = None;
            world.clipboard.entries = snapshot.entries.clone();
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
            if target.process_name != world.target {
                return TargetInspection::WrongTarget;
            }
            match (&world.state, expected_wav) {
                (MockTargetState::Empty, None) => TargetInspection::ReadyEmpty,
                (MockTargetState::Existing, _) => TargetInspection::HasExistingContent,
                (MockTargetState::Unknown, _) => TargetInspection::Unknown,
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
            match &world.state {
                MockTargetState::Attachment(path) if path == expected_wav => {
                    world.state = MockTargetState::Empty;
                    RemovalOutcome::Removed
                }
                _ => RemovalOutcome::UnsafeToRemove,
            }
        }
    }

    struct MockKeys(Arc<Mutex<MockWorld>>);
    impl KeySender for MockKeys {
        fn send_chord(
            &self,
            chord: &KeyChord,
        ) -> Result<(), crate::launcher::backend::LaunchError> {
            let mut world = self.0.lock().unwrap();
            world.keys.push(*chord);
            if chord.display() == "Ctrl+V" {
                if world.clipboard.user_copies_on_paste {
                    world.clipboard.sequence += 1;
                    world.clipboard.file = None;
                    world.clipboard.entries = vec![ClipboardEntry {
                        format: 13,
                        bytes: b"new user copy".to_vec(),
                    }];
                } else if !world.clipboard.ignore_paste {
                    if let Some(path) = world.clipboard.file.clone() {
                        world.state = MockTargetState::Attachment(path);
                    }
                }
            }
            Ok(())
        }
    }

    fn controller(world: Arc<Mutex<MockWorld>>, config: AttachmentConfig) -> AttachmentController {
        AttachmentController::new(
            Box::new(MockClipboard(world.clone())),
            Box::new(MockProbe(world.clone())),
            Box::new(MockKeys(world)),
            config,
        )
    }

    fn single_attempt_config() -> AttachmentConfig {
        AttachmentConfig {
            target_attempts: 1,
            target_interval: Duration::ZERO,
            verify_attempts: 1,
            verify_interval: Duration::ZERO,
        }
    }

    #[test]
    fn attaches_only_our_wav_and_restores_existing_clipboard() {
        let world = Arc::new(Mutex::new(MockWorld::new()));
        let mut attach = controller(world.clone(), single_attempt_config());
        let wav = Path::new("/tmp/private/musepotter-1-1.wav");
        attach.attach(wav).unwrap();
        assert!(attach.verify_ready_for_send(wav).is_ok());

        let state = world.lock().unwrap();
        assert_eq!(state.keys.len(), 1);
        assert_eq!(state.keys[0].display(), "Ctrl+V");
        assert_eq!(state.state, MockTargetState::Attachment(wav.to_path_buf()));
        assert_eq!(state.clipboard.entries.len(), 1);
        assert_eq!(state.clipboard.entries[0].bytes, b"old text");
        assert!(state.clipboard.file.is_none());
        assert_eq!(state.clipboard.sequence, 3);
    }

    #[test]
    fn existing_draft_or_attachment_aborts_before_touching_clipboard() {
        for initial in [MockTargetState::Existing, MockTargetState::Unknown] {
            let world = Arc::new(Mutex::new(MockWorld::new()));
            world.lock().unwrap().state = initial;
            let mut attach = controller(world.clone(), single_attempt_config());
            let error = attach
                .attach(Path::new("/tmp/private/musepotter-1-1.wav"))
                .unwrap_err();
            assert!(matches!(
                error.error,
                AttachmentError::TargetHasContent | AttachmentError::TargetUnverified
            ));
            let state = world.lock().unwrap();
            assert!(state.keys.is_empty());
            assert_eq!(state.clipboard.sequence, 1);
            assert_eq!(state.clipboard.entries[0].bytes, b"old text");
        }
    }

    #[test]
    fn unsafe_snapshot_aborts_before_changing_clipboard() {
        let world = Arc::new(Mutex::new(MockWorld::new()));
        world.lock().unwrap().clipboard.unsafe_snapshot = true;
        let mut attach = controller(world.clone(), single_attempt_config());
        let error = attach
            .attach(Path::new("/tmp/private/musepotter-1-1.wav"))
            .unwrap_err();
        assert_eq!(error.error, AttachmentError::ClipboardUnsafeSnapshot);
        let state = world.lock().unwrap();
        assert!(state.keys.is_empty());
        assert_eq!(state.clipboard.sequence, 1);
        assert_eq!(state.clipboard.entries[0].bytes, b"old text");
    }

    #[test]
    fn new_user_copy_during_paste_is_not_overwritten_and_aborts() {
        let world = Arc::new(Mutex::new(MockWorld::new()));
        world.lock().unwrap().clipboard.user_copies_on_paste = true;
        let mut attach = controller(world.clone(), single_attempt_config());
        let wav = Path::new("/tmp/private/musepotter-1-1.wav");
        let error = attach.attach(wav).unwrap_err();
        assert_eq!(error.error, AttachmentError::ClipboardConflict);
        assert_eq!(error.clipboard, ClipboardDisposition::Conflict);
        let state = world.lock().unwrap();
        assert_eq!(state.clipboard.entries.len(), 1);
        assert_eq!(state.clipboard.entries[0].bytes, b"new user copy");
        // No Enter ever; the only key was the paste.
        assert_eq!(state.keys.len(), 1);
        assert_eq!(state.keys[0].display(), "Ctrl+V");
        assert!(attach.verify_ready_for_send(wav).is_err());
    }

    #[test]
    fn unconfirmed_attachment_aborts_without_enter() {
        let world = Arc::new(Mutex::new(MockWorld::new()));
        world.lock().unwrap().clipboard.ignore_paste = true;
        let mut attach = controller(world.clone(), single_attempt_config());
        let wav = Path::new("/tmp/private/musepotter-1-1.wav");
        let error = attach.attach(wav).unwrap_err();
        assert_eq!(error.error, AttachmentError::AttachmentNotConfirmed);
        assert_eq!(error.cleanup, CleanupDisposition::NotAttached);
        assert_eq!(error.clipboard, ClipboardDisposition::Restored);
        let state = world.lock().unwrap();
        assert_eq!(state.keys.len(), 1);
        assert_eq!(state.keys[0].display(), "Ctrl+V");
        assert_eq!(state.clipboard.entries[0].bytes, b"old text");
        assert!(attach.verify_ready_for_send(wav).is_err());
    }

    #[test]
    fn cancel_removes_own_attachment_and_restores_clipboard() {
        let world = Arc::new(Mutex::new(MockWorld::new()));
        let mut attach = controller(world.clone(), single_attempt_config());
        let wav = Path::new("/tmp/private/musepotter-1-1.wav");
        attach.attach(wav).unwrap();
        let cleanup = attach.cancel_active();
        assert_eq!(cleanup.attachment, CleanupDisposition::Removed);
        assert_eq!(cleanup.clipboard, ClipboardDisposition::Restored);
        let state = world.lock().unwrap();
        assert_eq!(state.state, MockTargetState::Empty);
        assert_eq!(state.keys.len(), 1); // paste only, no extra key for removal
        assert_eq!(state.clipboard.entries[0].bytes, b"old text");
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn muse_process_names_include_the_packaged_app_executable() {
        for name in [
            "Muse.exe",
            "Muse",
            "Muse.Root.exe",
            "Muse.Root",
            "muse.root.exe",
        ] {
            assert!(super::is_muse_process_name(name), "{name}");
        }
        for name in ["Notepad.exe", "MuseHelper.exe", "msedgewebview2.exe"] {
            assert!(!super::is_muse_process_name(name), "{name}");
        }
    }

    #[test]
    #[cfg(target_os = "windows")]
    fn clipboard_filter_rejects_display_and_private_formats() {
        for format in [0x0080, 0x0081, 0x0082, 0x0083, 0x008e, 0x0200, 0x0300] {
            assert!(!super::is_preservable_global_format(format), "{format:#x}");
        }
        for format in [1, 8, 13, 15, 0xc000] {
            assert!(super::is_preservable_global_format(format), "{format:#x}");
        }
    }

    #[test]
    fn focus_move_after_attach_blocks_send_verification() {
        let world = Arc::new(Mutex::new(MockWorld::new()));
        let mut attach = controller(world.clone(), single_attempt_config());
        let wav = Path::new("/tmp/private/musepotter-1-1.wav");
        attach.attach(wav).unwrap();
        world.lock().unwrap().target = "Notepad.exe".to_string();
        assert_eq!(
            attach.verify_ready_for_send(wav),
            Err(AttachmentError::TargetChanged)
        );
        let cleanup = attach.cancel_active();
        assert_eq!(
            cleanup.attachment,
            CleanupDisposition::LeftInPlaceUnverified
        );
        assert!(!world.lock().unwrap().clipboard.entries.is_empty());
    }

    fn probe_element(control: ProbeControl, name: &str) -> ProbeElement {
        ProbeElement {
            control,
            name: name.to_string(),
            automation_id: String::new(),
            value: None,
            focused: false,
            offscreen: false,
            enabled: true,
        }
    }

    fn empty_focused_input() -> ProbeElement {
        ProbeElement {
            control: ProbeControl::Edit,
            name: "Message".to_string(),
            automation_id: String::new(),
            value: Some(String::new()),
            focused: true,
            offscreen: false,
            enabled: true,
        }
    }

    fn observation(elements: Vec<ProbeElement>) -> ProbeObservation {
        ProbeObservation {
            readable: true,
            elements,
        }
    }

    #[test]
    fn probe_requires_one_focused_empty_readable_edit() {
        assert_eq!(
            evaluate_probe(&observation(vec![empty_focused_input()]), None),
            TargetInspection::ReadyEmpty
        );

        let mut unfocused = empty_focused_input();
        unfocused.focused = false;
        assert_eq!(
            evaluate_probe(&observation(vec![unfocused]), None),
            TargetInspection::Unknown
        );

        let mut wrong_control = empty_focused_input();
        wrong_control.control = ProbeControl::Button;
        assert_eq!(
            evaluate_probe(&observation(vec![wrong_control]), None),
            TargetInspection::Unknown
        );

        let mut disabled = empty_focused_input();
        disabled.enabled = false;
        assert_eq!(
            evaluate_probe(&observation(vec![disabled]), None),
            TargetInspection::Unknown
        );

        let mut offscreen = empty_focused_input();
        offscreen.offscreen = true;
        assert_eq!(
            evaluate_probe(&observation(vec![offscreen]), None),
            TargetInspection::Unknown
        );

        let mut draft = empty_focused_input();
        draft.value = Some("hello".to_string());
        assert_eq!(
            evaluate_probe(&observation(vec![draft]), None),
            TargetInspection::HasExistingContent
        );

        let mut unreadable_value = empty_focused_input();
        unreadable_value.value = None;
        assert_eq!(
            evaluate_probe(&observation(vec![unreadable_value]), None),
            TargetInspection::Unknown
        );

        let mut second = empty_focused_input();
        second.name = "Search".to_string();
        assert_eq!(
            evaluate_probe(&observation(vec![empty_focused_input(), second]), None),
            TargetInspection::Unknown
        );

        let unreadable = ProbeObservation {
            readable: false,
            elements: vec![empty_focused_input()],
        };
        assert_eq!(evaluate_probe(&unreadable, None), TargetInspection::Unknown);
    }

    #[test]
    fn probe_detects_existing_attachments_before_paste() {
        for name in ["voice-message.wav", "Remove voice-message.wav"] {
            let mut attachment = probe_element(ProbeControl::Text, name);
            attachment.offscreen = true;
            assert_eq!(
                evaluate_probe(&observation(vec![empty_focused_input(), attachment]), None),
                TargetInspection::HasExistingContent,
                "{name}"
            );
        }
        for label in ["Remove attachment", "添付ファイルを削除"] {
            assert_eq!(
                evaluate_probe(
                    &observation(vec![
                        empty_focused_input(),
                        probe_element(ProbeControl::Button, label)
                    ]),
                    None
                ),
                TargetInspection::HasExistingContent,
                "{label}"
            );
        }
        // Ordinary UI labels and version numbers are not attachments.
        let elements = vec![
            empty_focused_input(),
            probe_element(ProbeControl::Button, "Send"),
            probe_element(ProbeControl::Button, "Attach file"),
            probe_element(ProbeControl::Text, "Muse 7.19.0.0"),
        ];
        assert_eq!(
            evaluate_probe(&observation(elements), None),
            TargetInspection::ReadyEmpty
        );
    }

    #[test]
    fn probe_confirms_only_our_attachment_after_paste() {
        let wav = Path::new("musepotter-42-1.wav");
        let elements = vec![
            empty_focused_input(),
            probe_element(ProbeControl::Text, "musepotter-42-1.wav"),
            probe_element(ProbeControl::Button, "Remove musepotter-42-1.wav"),
        ];
        assert_eq!(
            evaluate_probe(&observation(elements), Some(wav)),
            TargetInspection::ReadyOurAttachment
        );

        let case_insensitive = vec![
            empty_focused_input(),
            probe_element(ProbeControl::Text, "MUSEPOTTER-42-1.WAV"),
        ];
        assert_eq!(
            evaluate_probe(&observation(case_insensitive), Some(wav)),
            TargetInspection::ReadyOurAttachment
        );

        let with_other = vec![
            empty_focused_input(),
            probe_element(ProbeControl::Text, "musepotter-42-1.wav"),
            probe_element(ProbeControl::Text, "notes.pdf"),
        ];
        assert_eq!(
            evaluate_probe(&observation(with_other), Some(wav)),
            TargetInspection::HasExistingContent
        );

        let with_two_generic_removes = vec![
            empty_focused_input(),
            probe_element(ProbeControl::Text, "musepotter-42-1.wav"),
            probe_element(ProbeControl::Button, "Remove attachment"),
            probe_element(ProbeControl::Button, "Remove attachment"),
        ];
        assert_eq!(
            evaluate_probe(&observation(with_two_generic_removes), Some(wav)),
            TargetInspection::HasExistingContent
        );

        let missing = vec![empty_focused_input()];
        assert_eq!(
            evaluate_probe(&observation(missing), Some(wav)),
            TargetInspection::ReadyEmpty
        );

        let generic_only = vec![
            empty_focused_input(),
            probe_element(ProbeControl::Button, "Remove attachment"),
        ];
        assert_eq!(
            evaluate_probe(&observation(generic_only), Some(wav)),
            TargetInspection::HasExistingContent
        );

        assert_eq!(
            evaluate_probe(
                &observation(vec![empty_focused_input()]),
                Some(Path::new("/"))
            ),
            TargetInspection::Unknown
        );
    }

    #[test]
    fn probe_handles_multibyte_delimiters_and_numeric_file_stems() {
        for label in [
            "「notes.pdf」",
            "『notes.pdf』",
            "\u{3000}notes.pdf",
            "追加「notes.pdf」を削除",
            "20261228_120000.wav",
            "123456789.wav",
            "1.wav",
        ] {
            assert_eq!(
                evaluate_probe(
                    &observation(vec![
                        empty_focused_input(),
                        probe_element(ProbeControl::Text, label)
                    ]),
                    None
                ),
                TargetInspection::HasExistingContent,
                "{label}"
            );
        }
        // A version string is still not a file attachment.
        assert_eq!(
            evaluate_probe(
                &observation(vec![
                    empty_focused_input(),
                    probe_element(ProbeControl::Text, "Muse 7.19.0.0")
                ]),
                None
            ),
            TargetInspection::ReadyEmpty
        );
    }

    #[test]
    fn probe_rejects_partial_or_mixed_file_matches_after_paste() {
        let wav = Path::new("musepotter-42-1.wav");
        for label in [
            "musepotter-42-1.wav notes.pdf",
            "old-musepotter-42-1.wav",
            "notesmusepotter-42-1.wav",
        ] {
            assert_eq!(
                evaluate_probe(
                    &observation(vec![
                        empty_focused_input(),
                        probe_element(ProbeControl::Text, label)
                    ]),
                    Some(wav)
                ),
                TargetInspection::HasExistingContent,
                "{label}"
            );
        }
        // Exact token matching still accepts filename punctuation around it.
        assert_eq!(
            evaluate_probe(
                &observation(vec![
                    empty_focused_input(),
                    probe_element(ProbeControl::Text, "「musepotter-42-1.wav」")
                ]),
                Some(wav)
            ),
            TargetInspection::ReadyOurAttachment
        );
    }
}
