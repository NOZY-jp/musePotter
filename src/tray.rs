//! System-tray and status-display model.
//!
//! The platform tray integration is intentionally thin: every label, menu
//! order, and state transition lives here so it can be tested on all CI
//! targets. The status display in the app uses the same model.

use crate::text;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayStatus {
    Waiting,
    Paused,
    Recording,
    Sending,
    NeedsAttention,
    Error,
}

impl TrayStatus {
    pub const ALL: &'static [TrayStatus] = &[
        TrayStatus::Waiting,
        TrayStatus::Paused,
        TrayStatus::Recording,
        TrayStatus::Sending,
        TrayStatus::NeedsAttention,
        TrayStatus::Error,
    ];

    pub fn label(self) -> &'static str {
        text::tray_status_text(self)
    }

    pub fn title(self) -> String {
        text::tray_title_text(self)
    }

    pub fn badge(self) -> TrayBadge {
        match self {
            TrayStatus::NeedsAttention => TrayBadge::NeedsAttention,
            TrayStatus::Error => TrayBadge::Error,
            _ => TrayBadge::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayBadge {
    None,
    /// Orange "!".
    NeedsAttention,
    /// Red "x".
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayMenuAction {
    OpenWindow,
    Pause,
    Resume,
    Settings,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayMenuItem {
    pub label: &'static str,
    pub action: Option<TrayMenuAction>,
    pub separator_after: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayModel {
    status: TrayStatus,
    paused: bool,
}

impl Default for TrayModel {
    fn default() -> Self {
        Self::new()
    }
}

impl TrayModel {
    pub fn new() -> Self {
        Self {
            status: TrayStatus::Waiting,
            paused: false,
        }
    }

    pub fn status(&self) -> TrayStatus {
        self.status
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn update(&mut self, status: TrayStatus, paused: bool) {
        self.status = status;
        self.paused = paused;
    }

    /// Menu order from the design reference: current state, pause or resume,
    /// settings, separator, quit.
    pub fn menu(&self) -> Vec<TrayMenuItem> {
        let pause_label = if self.paused {
            text::resume_button_text()
        } else {
            text::pause_button_text()
        };
        let pause_action = if self.paused {
            TrayMenuAction::Resume
        } else {
            TrayMenuAction::Pause
        };
        vec![
            TrayMenuItem {
                label: self.status.label(),
                action: None,
                separator_after: false,
            },
            TrayMenuItem {
                label: pause_label,
                action: Some(pause_action),
                separator_after: false,
            },
            TrayMenuItem {
                label: text::tray_menu_settings_text(),
                action: Some(TrayMenuAction::Settings),
                separator_after: true,
            },
            TrayMenuItem {
                label: text::tray_menu_quit_text(),
                action: Some(TrayMenuAction::Quit),
                separator_after: false,
            },
        ]
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use super::{TrayMenuAction, TrayModel};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
        DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW, PostQuitMessage,
        RegisterClassW, SetForegroundWindow, TrackPopupMenu, TranslateMessage, IDI_APPLICATION,
        MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        WM_APP, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const ICON_ID: u32 = 1;
    const CALLBACK_MESSAGE: u32 = WM_APP + 10;
    const UPDATE_MESSAGE: u32 = WM_APP + 11;
    const QUIT_MESSAGE: u32 = WM_APP + 12;

    struct Shared {
        model: Arc<Mutex<TrayModel>>,
        actions: Sender<TrayMenuAction>,
        hwnd: Arc<AtomicIsize>,
    }

    static SHARED: OnceLock<Shared> = OnceLock::new();

    pub struct TrayHost {
        action_rx: Receiver<TrayMenuAction>,
        model: Arc<Mutex<TrayModel>>,
        hwnd: Arc<AtomicIsize>,
        thread: Option<JoinHandle<()>>,
        available: bool,
    }

    impl TrayHost {
        pub fn start() -> Self {
            let (action_tx, action_rx) = mpsc::channel();
            let model = Arc::new(Mutex::new(TrayModel::new()));
            let hwnd = Arc::new(AtomicIsize::new(0));
            let _ = SHARED.set(Shared {
                model: model.clone(),
                actions: action_tx,
                hwnd: hwnd.clone(),
            });
            let (ready_tx, ready_rx) = mpsc::channel::<bool>();
            let thread = thread::Builder::new()
                .name("muse-potter-tray".to_string())
                .spawn(move || unsafe { run_tray_thread(ready_tx) })
                .ok();
            let available = ready_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap_or(false);
            if !available {
                // The thread may still exit on its own; keep the handle so
                // Drop can join it without leaking.
            }
            Self {
                action_rx,
                model,
                hwnd,
                thread,
                available,
            }
        }

        pub fn available(&self) -> bool {
            self.available
        }

        pub fn next_action(&self) -> Option<TrayMenuAction> {
            self.action_rx.try_recv().ok()
        }

        pub fn update(&mut self, model: &TrayModel) {
            if !self.available {
                return;
            }
            let changed = {
                let mut current = self
                    .model
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                if *current == *model {
                    false
                } else {
                    *current = model.clone();
                    true
                }
            };
            if changed {
                let hwnd = self.hwnd.load(Ordering::SeqCst);
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd as HWND, UPDATE_MESSAGE, 0, 0);
                    }
                }
            }
        }
    }

    impl Drop for TrayHost {
        fn drop(&mut self) {
            if let Some(thread) = self.thread.take() {
                let hwnd = self.hwnd.load(Ordering::SeqCst);
                if hwnd != 0 {
                    unsafe {
                        PostMessageW(hwnd as HWND, QUIT_MESSAGE, 0, 0);
                    }
                }
                let _ = thread.join();
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn run_tray_thread(ready: Sender<bool>) {
        let class_name = wide("musePotterTrayWindow");
        let window_name = wide("musePotter");
        let instance = GetModuleHandleW(std::ptr::null());
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class_name.as_ptr(),
            window_name.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            let _ = ready.send(false);
            return;
        }
        if let Some(shared) = SHARED.get() {
            shared.hwnd.store(hwnd as isize, Ordering::SeqCst);
        }
        if !add_icon(hwnd) {
            DestroyWindow(hwnd);
            let _ = ready.send(false);
            return;
        }
        let _ = ready.send(true);
        let mut msg: MSG = std::mem::zeroed();
        loop {
            let result = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if result <= 0 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    unsafe fn add_icon(hwnd: HWND) -> bool {
        let model = SHARED
            .get()
            .and_then(|shared| shared.model.lock().ok().map(|model| model.clone()))
            .unwrap_or_default();
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = ICON_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = CALLBACK_MESSAGE;
        data.hIcon = LoadIconW(std::ptr::null_mut(), IDI_APPLICATION);
        write_wide(&mut data.szTip, &model.status().title());
        Shell_NotifyIconW(NIM_ADD, &data) != 0
    }

    unsafe fn update_tooltip(hwnd: HWND) {
        let title = SHARED
            .get()
            .and_then(|shared| shared.model.lock().ok().map(|model| model.status().title()))
            .unwrap_or_default();
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = ICON_ID;
        data.uFlags = NIF_TIP;
        write_wide(&mut data.szTip, &title);
        Shell_NotifyIconW(NIM_MODIFY, &data);
    }

    unsafe fn write_wide(buffer: &mut [u16], text: &str) {
        let mut length = 0usize;
        for unit in text.encode_utf16().take(buffer.len().saturating_sub(1)) {
            buffer[length] = unit;
            length += 1;
        }
        buffer[length] = 0;
    }

    unsafe fn show_menu(hwnd: HWND) {
        let Some(shared) = SHARED.get() else {
            return;
        };
        let model = shared
            .model
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let items = model.menu();
        if let Some(status) = items.first() {
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, wide(status.label).as_ptr());
        }
        let mut ids: Vec<(u32, TrayMenuAction)> = Vec::new();
        let mut next_id = 1u32;
        for item in items.iter().skip(1) {
            if let Some(action) = item.action {
                AppendMenuW(menu, MF_STRING, next_id as usize, wide(item.label).as_ptr());
                ids.push((next_id, action));
                next_id += 1;
            }
            if item.separator_after {
                AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            }
        }
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null(),
        ) as u32;
        DestroyMenu(menu);
        PostMessageW(hwnd, 0, 0, 0);
        if command != 0 {
            if let Some((_, action)) = ids.into_iter().find(|(id, _)| *id == command) {
                let _ = shared.actions.send(action);
            }
        }
    }

    unsafe extern "system" fn tray_wndproc(
        hwnd: HWND,
        message: u32,
        _wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            CALLBACK_MESSAGE => {
                let event = lparam as u32;
                match event {
                    WM_LBUTTONUP => {
                        if let Some(shared) = SHARED.get() {
                            let _ = shared.actions.send(TrayMenuAction::OpenWindow);
                        }
                    }
                    WM_RBUTTONUP => show_menu(hwnd),
                    _ => {}
                }
                0
            }
            UPDATE_MESSAGE => {
                update_tooltip(hwnd);
                0
            }
            QUIT_MESSAGE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                let mut data: NOTIFYICONDATAW = std::mem::zeroed();
                data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
                data.hWnd = hwnd;
                data.uID = ICON_ID;
                Shell_NotifyIconW(NIM_DELETE, &data);
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, message, _wparam, lparam),
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::{TrayMenuAction, TrayModel};

    pub struct TrayHost;

    impl TrayHost {
        pub fn start() -> Self {
            Self
        }

        pub fn available(&self) -> bool {
            false
        }

        pub fn next_action(&self) -> Option<TrayMenuAction> {
            None
        }

        pub fn update(&mut self, _model: &TrayModel) {}
    }
}

pub use platform::TrayHost;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_order_and_pause_resume_label_follow_state() {
        let mut tray = TrayModel::new();
        assert_eq!(tray.status(), TrayStatus::Waiting);
        let menu = tray.menu();
        assert_eq!(menu[0].label, text::tray_status_text(TrayStatus::Waiting));
        assert_eq!(menu[0].action, None);
        assert_eq!(menu[1].label, text::pause_button_text());
        assert_eq!(menu[1].action, Some(TrayMenuAction::Pause));
        assert_eq!(menu[2].action, Some(TrayMenuAction::Settings));
        assert!(menu[2].separator_after);
        assert_eq!(menu[3].action, Some(TrayMenuAction::Quit));

        tray.update(TrayStatus::Paused, true);
        let menu = tray.menu();
        assert_eq!(menu[0].label, text::tray_status_text(TrayStatus::Paused));
        assert_eq!(menu[1].label, text::resume_button_text());
        assert_eq!(menu[1].action, Some(TrayMenuAction::Resume));
    }

    #[test]
    fn attention_and_error_states_keep_their_badge_and_text() {
        assert_eq!(
            TrayStatus::NeedsAttention.badge(),
            TrayBadge::NeedsAttention
        );
        assert_eq!(TrayStatus::Error.badge(), TrayBadge::Error);
        assert_eq!(TrayStatus::Waiting.badge(), TrayBadge::None);
        assert!(TrayStatus::Error
            .title()
            .contains(text::tray_status_text(TrayStatus::Error)));
    }
}
