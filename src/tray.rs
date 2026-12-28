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

impl TrayBadge {
    pub fn rgba(self) -> Option<[u8; 4]> {
        match self {
            TrayBadge::None => None,
            TrayBadge::NeedsAttention => Some([0xE0, 0x78, 0x00, 0xFF]),
            TrayBadge::Error => Some([0xD3, 0x1A, 0x38, 0xFF]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayIconMark {
    Microphone,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrayIconStyle {
    pub mark: TrayIconMark,
    pub badge: TrayBadge,
    pub base: [u8; 4],
}

impl TrayStatus {
    /// Status-to-icon mapping shared by all targets and checked by tests.
    pub fn icon_style(self) -> TrayIconStyle {
        let (mark, base) = match self {
            TrayStatus::Paused => (TrayIconMark::Paused, [0xCE, 0xCE, 0xCF, 0xFF]),
            TrayStatus::Error => (TrayIconMark::Microphone, [0xCE, 0xCE, 0xCF, 0x99]),
            _ => (TrayIconMark::Microphone, [0xFF, 0xFF, 0xFF, 0xFF]),
        };
        TrayIconStyle {
            mark,
            badge: self.badge(),
            base,
        }
    }
}

pub const TRAY_ICON_SIZE: usize = 32;

/// Pure RGBA icon rasterizer for the Windows tray icon. The returned buffer is
/// top-down straight-alpha RGBA (`TRAY_ICON_SIZE` square).
pub fn render_tray_icon(status: TrayStatus) -> Vec<u8> {
    const SUPERSAMPLE: usize = 4;
    const EDGE: [f32; 4] = [0.20, 0.20, 0.21, 1.0];
    const SURFACE: [f32; 4] = [0.19, 0.20, 0.20, 1.0];
    const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

    let mut canvas = IconCanvas::new(TRAY_ICON_SIZE * SUPERSAMPLE);
    let style = status.icon_style();
    canvas.circle(15.0, 15.0, 12.7, EDGE);
    canvas.circle(15.0, 15.0, 11.9, SURFACE);
    let base = rgba_to_f(style.base);
    match style.mark {
        TrayIconMark::Microphone => {
            canvas.rounded_rect(
                RoundedRect {
                    cx: 15.0,
                    cy: 14.2,
                    half_w: 2.7,
                    half_h: 4.8,
                    radius: 2.7,
                },
                Some(1.7),
                base,
            );
            canvas.segment([(15.0, 19.4), (15.0, 22.4)], 1.7, base);
            canvas.segment([(11.8, 22.4), (18.2, 22.4)], 1.7, base);
        }
        TrayIconMark::Paused => {
            for cx in [12.9, 17.1] {
                canvas.rounded_rect(
                    RoundedRect {
                        cx,
                        cy: 15.0,
                        half_w: 1.5,
                        half_h: 5.2,
                        radius: 1.3,
                    },
                    None,
                    base,
                );
            }
        }
    }

    if let Some(badge_rgba) = style.badge.rgba() {
        canvas.circle(24.3, 24.3, 6.6, EDGE);
        canvas.circle(24.3, 24.3, 5.7, rgba_to_f(badge_rgba));
        match style.badge {
            TrayBadge::NeedsAttention => {
                canvas.rounded_rect(
                    RoundedRect {
                        cx: 24.3,
                        cy: 22.5,
                        half_w: 0.9,
                        half_h: 2.4,
                        radius: 0.9,
                    },
                    None,
                    WHITE,
                );
                canvas.circle(24.3, 27.0, 1.15, WHITE);
            }
            TrayBadge::Error => {
                canvas.segment([(21.9, 21.9), (26.7, 26.7)], 1.8, WHITE);
                canvas.segment([(26.7, 21.9), (21.9, 26.7)], 1.8, WHITE);
            }
            TrayBadge::None => {}
        }
    }
    canvas.downsample(TRAY_ICON_SIZE)
}

#[derive(Clone, Copy)]
struct RoundedRect {
    cx: f32,
    cy: f32,
    half_w: f32,
    half_h: f32,
    radius: f32,
}

struct IconCanvas {
    size: usize,
    /// Premultiplied RGBA samples.
    pixels: Vec<[f32; 4]>,
}

impl IconCanvas {
    fn new(size: usize) -> Self {
        Self {
            size,
            pixels: vec![[0.0; 4]; size * size],
        }
    }

    fn paint<F: Fn(f32, f32) -> bool>(&mut self, color: [f32; 4], inside: F) {
        let alpha = color[3].clamp(0.0, 1.0);
        if alpha <= 0.0 {
            return;
        }
        let one_minus = 1.0 - alpha;
        for y in 0..self.size {
            let ly = (y as f32 + 0.5) / self.size as f32 * TRAY_ICON_SIZE as f32;
            for x in 0..self.size {
                let lx = (x as f32 + 0.5) / self.size as f32 * TRAY_ICON_SIZE as f32;
                if !inside(lx, ly) {
                    continue;
                }
                let index = y * self.size + x;
                let dst = self.pixels[index];
                self.pixels[index] = [
                    color[0] * alpha + dst[0] * one_minus,
                    color[1] * alpha + dst[1] * one_minus,
                    color[2] * alpha + dst[2] * one_minus,
                    alpha + dst[3] * one_minus,
                ];
            }
        }
    }

    fn circle(&mut self, cx: f32, cy: f32, radius: f32, color: [f32; 4]) {
        self.paint(color, |x, y| {
            let dx = x - cx;
            let dy = y - cy;
            dx * dx + dy * dy <= radius * radius
        });
    }

    fn rounded_rect(&mut self, rect: RoundedRect, stroke: Option<f32>, color: [f32; 4]) {
        self.paint(color, |x, y| {
            let qx = (x - rect.cx).abs() - (rect.half_w - rect.radius).max(0.0);
            let qy = (y - rect.cy).abs() - (rect.half_h - rect.radius).max(0.0);
            let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
            let sdf = outside + qx.max(qy).min(0.0) - rect.radius;
            match stroke {
                Some(width) => sdf.abs() <= width * 0.5,
                None => sdf <= 0.0,
            }
        });
    }

    fn segment(&mut self, points: [(f32, f32); 2], width: f32, color: [f32; 4]) {
        let [(x1, y1), (x2, y2)] = points;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let length_sq = dx * dx + dy * dy;
        let radius_sq = (width * 0.5) * (width * 0.5);
        self.paint(color, |x, y| {
            let px = x - x1;
            let py = y - y1;
            let t = if length_sq <= f32::EPSILON {
                0.0
            } else {
                ((px * dx + py * dy) / length_sq).clamp(0.0, 1.0)
            };
            let qx = px - t * dx;
            let qy = py - t * dy;
            qx * qx + qy * qy <= radius_sq
        });
    }

    fn downsample(&self, out_size: usize) -> Vec<u8> {
        let scale = (self.size / out_size).max(1);
        let area = (scale * scale) as f32;
        let mut out = vec![0u8; out_size * out_size * 4];
        for oy in 0..out_size {
            for ox in 0..out_size {
                let mut sum = [0.0f32; 4];
                for sy in 0..scale {
                    for sx in 0..scale {
                        let pixel = self.pixels[(oy * scale + sy) * self.size + ox * scale + sx];
                        for (total, channel) in sum.iter_mut().zip(pixel) {
                            *total += channel;
                        }
                    }
                }
                let alpha = (sum[3] / area).clamp(0.0, 1.0);
                if alpha <= 0.0001 {
                    continue;
                }
                let index = (oy * out_size + ox) * 4;
                out[index] = ((sum[0] / area / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[index + 1] = ((sum[1] / area / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[index + 2] = ((sum[2] / area / alpha).clamp(0.0, 1.0) * 255.0).round() as u8;
                out[index + 3] = (alpha * 255.0).round() as u8;
            }
        }
        out
    }
}

fn rgba_to_f(color: [u8; 4]) -> [f32; 4] {
    [
        color[0] as f32 / 255.0,
        color[1] as f32 / 255.0,
        color[2] as f32 / 255.0,
        color[3] as f32 / 255.0,
    ]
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
    use super::{render_tray_icon, TrayMenuAction, TrayModel, TrayStatus, TRAY_ICON_SIZE};
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        CreateBitmap, CreateDIBSection, DeleteObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
        NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
        DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
        LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW, SetForegroundWindow,
        TrackPopupMenu, TranslateMessage, HICON, ICONINFO, IDI_APPLICATION, MF_GRAYED,
        MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP,
        WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    const ICON_ID: u32 = 1;
    const CALLBACK_MESSAGE: u32 = WM_APP + 10;
    const UPDATE_MESSAGE: u32 = WM_APP + 11;
    const QUIT_MESSAGE: u32 = WM_APP + 12;

    struct Shared {
        model: Arc<Mutex<TrayModel>>,
        actions: Sender<TrayMenuAction>,
        hwnd: Arc<AtomicIsize>,
        icon: Arc<AtomicIsize>,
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
            let icon = Arc::new(AtomicIsize::new(0));
            let _ = SHARED.set(Shared {
                model: model.clone(),
                actions: action_tx,
                hwnd: hwnd.clone(),
                icon,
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

    fn current_status() -> TrayStatus {
        SHARED
            .get()
            .and_then(|shared| shared.model.lock().ok().map(|model| model.status()))
            .unwrap_or(TrayStatus::Waiting)
    }

    unsafe fn create_tray_icon(status: TrayStatus) -> HICON {
        let pixels = render_tray_icon(status);
        let header = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: TRAY_ICON_SIZE as i32,
                biHeight: -(TRAY_ICON_SIZE as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: std::mem::zeroed(),
        };
        let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
        let color = CreateDIBSection(
            std::ptr::null_mut(),
            &header,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if color.is_null() || bits.is_null() {
            return std::ptr::null_mut();
        }
        let destination = bits as *mut u8;
        for (index, pixel) in pixels.chunks_exact(4).enumerate() {
            let alpha = pixel[3] as u32;
            let offset = index * 4;
            *destination.add(offset) = ((pixel[2] as u32 * alpha + 127) / 255) as u8;
            *destination.add(offset + 1) = ((pixel[1] as u32 * alpha + 127) / 255) as u8;
            *destination.add(offset + 2) = ((pixel[0] as u32 * alpha + 127) / 255) as u8;
            *destination.add(offset + 3) = pixel[3];
        }
        let mask = CreateBitmap(
            TRAY_ICON_SIZE as i32,
            TRAY_ICON_SIZE as i32,
            1,
            1,
            std::ptr::null(),
        );
        if mask.is_null() {
            DeleteObject(color);
            return std::ptr::null_mut();
        }
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(mask);
        DeleteObject(color);
        icon
    }

    unsafe fn add_icon(hwnd: HWND) -> bool {
        let status = current_status();
        let icon = create_tray_icon(status);
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = ICON_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = CALLBACK_MESSAGE;
        data.hIcon = if icon.is_null() {
            LoadIconW(std::ptr::null_mut(), IDI_APPLICATION)
        } else {
            if let Some(shared) = SHARED.get() {
                let previous = shared.icon.swap(icon as isize, Ordering::SeqCst);
                if previous != 0 {
                    DestroyIcon(previous as HICON);
                }
            }
            icon
        };
        write_wide(&mut data.szTip, &status.title());
        let ok = Shell_NotifyIconW(NIM_ADD, &data) != 0;
        if !ok {
            if let Some(shared) = SHARED.get() {
                let stored = shared.icon.swap(0, Ordering::SeqCst);
                if stored != 0 {
                    DestroyIcon(stored as HICON);
                }
            }
        }
        ok
    }

    unsafe fn update_icon_and_tooltip(hwnd: HWND) {
        let status = current_status();
        let title = status.title();
        let icon = create_tray_icon(status);
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = ICON_ID;
        data.uFlags = NIF_TIP;
        if !icon.is_null() {
            data.uFlags |= NIF_ICON;
            data.hIcon = icon;
        }
        write_wide(&mut data.szTip, &title);
        let updated = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
        if !icon.is_null() {
            if updated {
                if let Some(shared) = SHARED.get() {
                    let previous = shared.icon.swap(icon as isize, Ordering::SeqCst);
                    if previous != 0 && previous != icon as isize {
                        DestroyIcon(previous as HICON);
                    }
                } else {
                    DestroyIcon(icon);
                }
            } else {
                DestroyIcon(icon);
            }
        }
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
                update_icon_and_tooltip(hwnd);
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
                if let Some(shared) = SHARED.get() {
                    let icon = shared.icon.swap(0, Ordering::SeqCst);
                    if icon != 0 {
                        DestroyIcon(icon as HICON);
                    }
                }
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

    #[test]
    fn tray_icon_style_reflects_pause_and_badges() {
        let waiting = TrayStatus::Waiting.icon_style();
        assert_eq!(waiting.mark, TrayIconMark::Microphone);
        assert_eq!(waiting.badge, TrayBadge::None);
        assert_eq!(waiting.base, [0xFF, 0xFF, 0xFF, 0xFF]);

        let paused = TrayStatus::Paused.icon_style();
        assert_eq!(paused.mark, TrayIconMark::Paused);
        assert_eq!(paused.base, [0xCE, 0xCE, 0xCF, 0xFF]);

        let attention = TrayStatus::NeedsAttention.icon_style();
        assert_eq!(attention.badge, TrayBadge::NeedsAttention);
        assert_eq!(attention.badge.rgba(), Some([0xE0, 0x78, 0x00, 0xFF]));

        let error = TrayStatus::Error.icon_style();
        assert_eq!(error.badge, TrayBadge::Error);
        assert_eq!(error.badge.rgba(), Some([0xD3, 0x1A, 0x38, 0xFF]));
        assert!(error.base[3] < 0xFF, "error state dims the base mark");
        assert_eq!(TrayStatus::Recording.icon_style().badge, TrayBadge::None);
        assert_eq!(TrayStatus::Sending.icon_style().badge, TrayBadge::None);
    }

    fn contains_opaque_rgb(pixels: &[u8], rgb: [u8; 3]) -> bool {
        pixels
            .chunks_exact(4)
            .any(|pixel| pixel[3] == 0xFF && pixel[..3] == rgb)
    }

    #[test]
    fn rendered_tray_icon_has_transparency_and_status_badges() {
        let waiting = render_tray_icon(TrayStatus::Waiting);
        assert_eq!(waiting.len(), TRAY_ICON_SIZE * TRAY_ICON_SIZE * 4);
        assert_eq!(&waiting[..4], &[0, 0, 0, 0], "corners stay transparent");
        assert!(waiting.chunks_exact(4).any(|pixel| pixel[3] == 0xFF));
        assert!(!contains_opaque_rgb(&waiting, [0xE0, 0x78, 0x00]));
        assert!(!contains_opaque_rgb(&waiting, [0xD3, 0x1A, 0x38]));

        let paused = render_tray_icon(TrayStatus::Paused);
        assert_ne!(waiting, paused);

        let attention = render_tray_icon(TrayStatus::NeedsAttention);
        assert!(contains_opaque_rgb(&attention, [0xE0, 0x78, 0x00]));
        assert!(!contains_opaque_rgb(&attention, [0xD3, 0x1A, 0x38]));
        assert_ne!(waiting, attention);

        let error = render_tray_icon(TrayStatus::Error);
        assert!(contains_opaque_rgb(&error, [0xD3, 0x1A, 0x38]));
        assert!(!contains_opaque_rgb(&error, [0xE0, 0x78, 0x00]));
        assert_ne!(attention, error);
        assert_ne!(waiting, error);
    }
}
