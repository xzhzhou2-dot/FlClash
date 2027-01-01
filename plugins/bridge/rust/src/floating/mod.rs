//! Ultra-lightweight native Win32 floating traffic overlay for Windows.
//!
//! Renders via a single 32-bit premultiplied BGRA software canvas (antialiased
//! rounded surfaces, sparklines, and grayscale-AA GDI text) composited over
//! Windows DWM Acrylic/Blur-Behind (or `UpdateLayeredWindow` with hardware
//! `WS_EX_TRANSPARENT` click-through when locked). Uses ~2 MB RAM and <0.1% CPU.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Mutex, OnceLock};

use host::desktop::windows_version;
use serde_json::Value;
use windows_sys::core::{w, BOOL, PCWSTR};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateRoundRectRgn,
    DeleteDC, DeleteObject, DrawTextW, EndPaint, GetDC, GetMonitorInfoW, InvalidateRect,
    MonitorFromWindow, ReleaseDC, SelectObject, SetBkColor, SetBkMode, SetTextColor, SetWindowRgn,
    AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    BLENDFUNCTION, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS,
    DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_RIGHT, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE,
    FW_BOLD, FW_MEDIUM, FW_NORMAL, FW_SEMIBOLD, HBITMAP, HDC, HFONT, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, OPAQUE, OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetWindowLongPtrW, GetWindowRect, LoadCursorW,
    PostMessageW, PostQuitMessage, RegisterClassW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, ShowWindow, TrackPopupMenu, TranslateMessage,
    UpdateLayeredWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, HMENU, HWND_TOPMOST,
    IDC_ARROW, IDC_SIZEALL, IDC_SIZENWSE, MA_NOACTIVATE, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, ULW_ALPHA, WM_APP,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NULL, WM_PAINT, WM_RBUTTONUP, WM_SETCURSOR,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_MOUSELEAVE: u32 = 0x02A3;

const CLASS_NAME: PCWSTR = w!("FLCLASH_FLOATING_OVERLAY");
const WM_OVERLAY_SYNC: u32 = WM_APP + 0x21;

const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
const DWMWA_BORDER_COLOR: u32 = 34;
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
const DWMWCP_ROUND: i32 = 2;
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;
const DWMSBT_NONE: i32 = 1;
const DWMSBT_TRANSIENTWINDOW: i32 = 3;
const WINDOWS_11_BUILD: u32 = 22000;
const SYSTEM_BACKDROP_BUILD: u32 = 22621;

const ACCENT_DISABLED: i32 = 0;
const ACCENT_ENABLE_BLURBEHIND: i32 = 3;
const WCA_ACCENT_POLICY: i32 = 19;

const MENU_OPEN_MAIN: u32 = 1001;
const MENU_LAYOUT_PILL: u32 = 1010;
const MENU_LAYOUT_COMPACT: u32 = 1011;
const MENU_LAYOUT_CARD: u32 = 1012;
const MENU_THEME_MILD: u32 = 1020;
const MENU_THEME_DARK: u32 = 1021;
const MENU_THEME_LIGHT: u32 = 1022;
const MENU_THEME_OLED: u32 = 1023;
const MENU_LOCK_POS: u32 = 1030;
const MENU_LOCK_PASSTHROUGH: u32 = 1031;
const MENU_HIDE: u32 = 1040;

#[repr(C)]
struct AccentPolicy {
    accent_state: i32,
    accent_flags: i32,
    gradient_color: u32,
    animation_id: i32,
}

#[repr(C)]
struct CompositionAttributeData {
    attribute: i32,
    data: *mut c_void,
    size: usize,
}

type SetWindowCompositionAttribute =
    unsafe extern "system" fn(HWND, *mut CompositionAttributeData) -> BOOL;
type Farproc = unsafe extern "system" fn() -> isize;

#[derive(Clone, Copy, PartialEq, Eq)]
enum LayoutKind {
    Pill,
    Compact,
    Card,
}

impl LayoutKind {
    fn from_str(s: &str) -> Self {
        match s {
            "pill" => Self::Pill,
            "card" => Self::Card,
            _ => Self::Compact,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Pill => "pill",
            Self::Compact => "compact",
            Self::Card => "card",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ThemeKind {
    MildGlass,
    DarkGlass,
    LightGlass,
    Oled,
}

impl ThemeKind {
    fn from_str(s: &str) -> Self {
        match s {
            "dark_glass" => Self::DarkGlass,
            "light_glass" => Self::LightGlass,
            "oled" => Self::Oled,
            _ => Self::MildGlass,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::MildGlass => "mild_glass",
            Self::DarkGlass => "dark_glass",
            Self::LightGlass => "light_glass",
            Self::Oled => "oled",
        }
    }
}

#[derive(Clone)]
struct OverlayData {
    visible: bool,
    layout: LayoutKind,
    theme: ThemeKind,
    scale: i32,
    opacity: i32,
    x: i32,
    y: i32,
    locked: bool,
    click_through: bool,
    snap_to_edge: bool,
    double_click_open: bool,
    show_speed: bool,
    show_total: bool,
    show_proxy_total: bool,
    show_sparkline: bool,
    show_tun: bool,
    show_node: bool,
    zh: bool,
    tun_enabled: bool,
    running: bool,
    node_name: String,
    speed_up: u64,
    speed_down: u64,
    total_up: u64,
    total_down: u64,
    proxy_up: u64,
    proxy_down: u64,
    history_down: Vec<f32>,
    history_up: Vec<f32>,
}

impl Default for OverlayData {
    fn default() -> Self {
        Self {
            visible: false,
            layout: LayoutKind::Compact,
            theme: ThemeKind::MildGlass,
            scale: 100,
            opacity: 96,
            x: -1,
            y: -1,
            locked: false,
            click_through: true,
            snap_to_edge: true,
            double_click_open: true,
            show_speed: true,
            show_total: true,
            show_proxy_total: true,
            show_sparkline: true,
            show_tun: true,
            show_node: false,
            zh: true,
            tun_enabled: false,
            running: false,
            node_name: String::new(),
            speed_up: 0,
            speed_down: 0,
            total_up: 0,
            total_down: 0,
            proxy_up: 0,
            proxy_down: 0,
            history_down: Vec::new(),
            history_up: Vec::new(),
        }
    }
}

#[derive(Default)]
struct PendingEvents {
    open_main: bool,
    hide: bool,
    x: Option<i32>,
    y: Option<i32>,
    scale: Option<i32>,
    layout: Option<LayoutKind>,
    theme: Option<ThemeKind>,
    locked: Option<bool>,
    click_through: Option<bool>,
}

impl PendingEvents {
    fn is_empty(&self) -> bool {
        !self.open_main
            && !self.hide
            && self.x.is_none()
            && self.y.is_none()
            && self.scale.is_none()
            && self.layout.is_none()
            && self.theme.is_none()
            && self.locked.is_none()
            && self.click_through.is_none()
    }

    fn take_json(&mut self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut map = serde_json::Map::new();
        if self.open_main {
            map.insert("openMain".into(), Value::Bool(true));
        }
        if self.hide {
            map.insert("hide".into(), Value::Bool(true));
        }
        if let Some(v) = self.x {
            map.insert("x".into(), Value::from(v));
        }
        if let Some(v) = self.y {
            map.insert("y".into(), Value::from(v));
        }
        if let Some(v) = self.scale {
            map.insert("scale".into(), Value::from(v));
        }
        if let Some(v) = self.layout {
            map.insert("layout".into(), Value::from(v.as_str()));
        }
        if let Some(v) = self.theme {
            map.insert("theme".into(), Value::from(v.as_str()));
        }
        if let Some(v) = self.locked {
            map.insert("locked".into(), Value::Bool(v));
        }
        if let Some(v) = self.click_through {
            map.insert("clickThrough".into(), Value::Bool(v));
        }
        *self = Self::default();
        Some(Value::Object(map).to_string())
    }
}

struct Shared {
    data: OverlayData,
    events: PendingEvents,
    thread_started: bool,
    position_initialized: bool,
}

static SHARED: OnceLock<Mutex<Shared>> = OnceLock::new();
static OVERLAY_HWND: AtomicPtr<c_void> = AtomicPtr::new(null_mut());
static HAS_EVENTS: AtomicBool = AtomicBool::new(false);

fn shared() -> &'static Mutex<Shared> {
    SHARED.get_or_init(|| {
        Mutex::new(Shared {
            data: OverlayData::default(),
            events: PendingEvents::default(),
            thread_started: false,
            position_initialized: false,
        })
    })
}

fn push_event(update: impl FnOnce(&mut PendingEvents)) {
    let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
    update(&mut guard.events);
    HAS_EVENTS.store(!guard.events.is_empty(), Ordering::Release);
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

fn composition_attribute() -> Option<SetWindowCompositionAttribute> {
    static FUNCTION: OnceLock<Option<SetWindowCompositionAttribute>> = OnceLock::new();
    *FUNCTION.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(wide("user32.dll").as_ptr());
        if user32.is_null() {
            return None;
        }
        GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr().cast())
            .map(|function| std::mem::transmute::<Farproc, SetWindowCompositionAttribute>(function))
    })
}

fn build_number() -> u32 {
    windows_version().map_or(0, |v| v.build)
}

unsafe fn set_dwm_attr<T>(hwnd: HWND, attr: u32, value: &T) {
    DwmSetWindowAttribute(hwnd, attr, (value as *const T).cast(), size_of::<T>() as u32);
}

/// Updates the floating window configuration and live metrics from Dart.
///
/// # Safety
/// `json_ptr` must be valid for `json_len` readable UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn flclash_floating_update(json_ptr: *const u8, json_len: usize) -> i32 {
    if json_ptr.is_null() || json_len == 0 {
        return -1;
    }
    let slice = std::slice::from_raw_parts(json_ptr, json_len);
    let Ok(val) = serde_json::from_slice::<Value>(slice) else {
        return -2;
    };

    let mut need_spawn = false;
    {
        let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
        let Shared {
            data: d,
            position_initialized,
            thread_started,
            ..
        } = &mut *guard;
        if let Some(v) = val.get("visible").and_then(Value::as_bool) {
            d.visible = v;
        }
        if let Some(v) = val.get("layout").and_then(Value::as_str) {
            d.layout = LayoutKind::from_str(v);
        }
        if let Some(v) = val.get("theme").and_then(Value::as_str) {
            d.theme = ThemeKind::from_str(v);
        }
        if let Some(v) = val.get("scale").and_then(Value::as_i64) {
            d.scale = (v as i32).clamp(75, 145);
        }
        if let Some(v) = val.get("opacity").and_then(Value::as_i64) {
            d.opacity = (v as i32).clamp(30, 100);
        }
        if let Some(x) = val.get("x").and_then(Value::as_i64) {
            if let Some(y) = val.get("y").and_then(Value::as_i64) {
                let x = x as i32;
                let y = y as i32;
                if x < 0 && y < 0 {
                    // Explicit reset request from Dart
                    d.x = -1;
                    d.y = -1;
                    *position_initialized = false;
                } else if !*position_initialized {
                    d.x = x;
                    d.y = y;
                }
            }
        }
        if let Some(v) = val.get("locked").and_then(Value::as_bool) {
            d.locked = v;
        }
        if let Some(v) = val.get("clickThrough").and_then(Value::as_bool) {
            d.click_through = v;
        }
        if let Some(v) = val.get("snapToEdge").and_then(Value::as_bool) {
            d.snap_to_edge = v;
        }
        if let Some(v) = val.get("doubleClickOpen").and_then(Value::as_bool) {
            d.double_click_open = v;
        }
        if let Some(v) = val.get("showSpeed").and_then(Value::as_bool) {
            d.show_speed = v;
        }
        if let Some(v) = val.get("showTotal").and_then(Value::as_bool) {
            d.show_total = v;
        }
        if let Some(v) = val.get("showProxyTotal").and_then(Value::as_bool) {
            d.show_proxy_total = v;
        }
        if let Some(v) = val.get("showSparkline").and_then(Value::as_bool) {
            d.show_sparkline = v;
        }
        if let Some(v) = val.get("showTun").and_then(Value::as_bool) {
            d.show_tun = v;
        }
        if let Some(v) = val.get("showNode").and_then(Value::as_bool) {
            d.show_node = v;
        }
        if let Some(v) = val.get("zh").and_then(Value::as_bool) {
            d.zh = v;
        }
        if let Some(v) = val.get("tunEnabled").and_then(Value::as_bool) {
            d.tun_enabled = v;
        }
        if let Some(v) = val.get("running").and_then(Value::as_bool) {
            d.running = v;
        }
        if let Some(v) = val.get("nodeName").and_then(Value::as_str) {
            d.node_name.clear();
            d.node_name.push_str(v);
        }
        if let Some(v) = val.get("speedUp").and_then(Value::as_u64) {
            d.speed_up = v;
        }
        if let Some(v) = val.get("speedDown").and_then(Value::as_u64) {
            d.speed_down = v;
        }
        if let Some(v) = val.get("totalUp").and_then(Value::as_u64) {
            d.total_up = v;
        }
        if let Some(v) = val.get("totalDown").and_then(Value::as_u64) {
            d.total_down = v;
        }
        if let Some(v) = val.get("proxyUp").and_then(Value::as_u64) {
            d.proxy_up = v;
        }
        if let Some(v) = val.get("proxyDown").and_then(Value::as_u64) {
            d.proxy_down = v;
        }
        if let Some(arr) = val.get("historyDown").and_then(Value::as_array) {
            d.history_down.clear();
            for item in arr.iter().take(24) {
                d.history_down.push(item.as_f64().unwrap_or(0.0) as f32);
            }
        }
        if let Some(arr) = val.get("historyUp").and_then(Value::as_array) {
            d.history_up.clear();
            for item in arr.iter().take(24) {
                d.history_up.push(item.as_f64().unwrap_or(0.0) as f32);
            }
        }

        if d.visible && !*thread_started {
            *thread_started = true;
            need_spawn = true;
        }
    }

    if need_spawn {
        let _ = std::thread::Builder::new()
            .name("flclash-floating".into())
            .spawn(overlay_thread);
    } else {
        let hwnd = OVERLAY_HWND.load(Ordering::Acquire);
        if !hwnd.is_null() {
            PostMessageW(hwnd, WM_OVERLAY_SYNC, 0, 0);
        }
    }
    0
}

/// Polls pending user interaction events (dragged position, scale, menu toggles,
/// or double-click open) as UTF-8 JSON. Returns bytes written, or `0` if none.
///
/// # Safety
/// `buf` must be valid for `buf_len` writable bytes.
#[no_mangle]
pub unsafe extern "C" fn flclash_floating_poll_events(buf: *mut u8, buf_len: usize) -> usize {
    if !HAS_EVENTS.load(Ordering::Acquire) || buf.is_null() || buf_len == 0 {
        return 0;
    }
    let json = {
        let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
        let out = guard.events.take_json();
        HAS_EVENTS.store(false, Ordering::Release);
        out
    };
    let Some(json) = json else {
        return 0;
    };
    let bytes = json.as_bytes();
    let len = bytes.len().min(buf_len);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf, len);
    len
}

/// Closes and cleans up the floating overlay window on application exit.
#[no_mangle]
pub extern "C" fn flclash_floating_close() {
    let hwnd = OVERLAY_HWND.load(Ordering::Acquire);
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
}

struct WindowLocal {
    dragging: bool,
    resizing: bool,
    hovering: bool,
    tracking_leave: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
    resize_start_x: i32,
    resize_start_scale: i32,
    last_width: i32,
    last_height: i32,
    last_theme: Option<ThemeKind>,
    last_layout: Option<LayoutKind>,
    last_layered_passthrough: Option<bool>,
    last_visible: bool,
}

impl Default for WindowLocal {
    fn default() -> Self {
        Self {
            dragging: false,
            resizing: false,
            hovering: false,
            tracking_leave: false,
            drag_start_cursor: POINT { x: 0, y: 0 },
            drag_start_win: POINT { x: 0, y: 0 },
            resize_start_x: 0,
            resize_start_scale: 100,
            last_width: 0,
            last_height: 0,
            last_theme: None,
            last_layout: None,
            last_layered_passthrough: None,
            last_visible: false,
        }
    }
}

thread_local! {
    static LOCAL: std::cell::RefCell<WindowLocal> = std::cell::RefCell::new(WindowLocal::default());
}

fn overlay_thread() {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: CLASS_NAME,
            ..std::mem::zeroed()
        };
        RegisterClassW(&class);

        let ex_style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex_style,
            CLASS_NAME,
            w!("FlClash Overlay"),
            WS_POPUP,
            -32000,
            -32000,
            220,
            96,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
            guard.thread_started = false;
            return;
        }

        OVERLAY_HWND.store(hwnd, Ordering::Release);
        sync_window(hwnd);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        OVERLAY_HWND.store(null_mut(), Ordering::Release);
        let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
        guard.thread_started = false;
    }
}

fn snapshot_data() -> (OverlayData, bool) {
    let guard = shared().lock().unwrap_or_else(|e| e.into_inner());
    (guard.data.clone(), guard.position_initialized)
}

fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

fn monitor_work_area(hwnd: HWND) -> RECT {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            info.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1040,
            }
        }
    }
}

fn compute_logical_size(d: &OverlayData) -> (f32, f32) {
    let any = d.show_speed
        || d.show_total
        || d.show_proxy_total
        || d.show_sparkline
        || d.show_tun
        || d.show_node;
    if !any {
        return (180.0, 36.0);
    }

    match d.layout {
        LayoutKind::Pill => {
            let mut w = 22.0;
            let mut parts = 0;
            if d.show_tun {
                w += 48.0;
                parts += 1;
            }
            if d.show_speed {
                w += 156.0;
                parts += 1;
            }
            if d.show_proxy_total {
                w += 96.0;
                parts += 1;
            }
            if d.show_total {
                w += 84.0;
                parts += 1;
            }
            if d.show_sparkline {
                w += 52.0;
                parts += 1;
            }
            if d.show_node {
                w += 84.0;
                parts += 1;
            }
            if parts > 1 {
                w += (parts - 1) as f32 * 8.0;
            }
            if d.locked {
                w += 18.0;
            }
            (w.clamp(120.0, 560.0), 34.0)
        }
        LayoutKind::Compact => {
            let w: f32 = 226.0;
            let mut h: f32 = 18.0;
            let has_header = d.show_tun || d.show_node || d.locked;
            if has_header {
                h += 22.0;
            }
            if d.show_speed {
                if has_header {
                    h += 6.0;
                }
                h += 38.0;
            }
            if d.show_sparkline && !has_header {
                if d.show_speed {
                    h += 6.0;
                }
                h += 22.0;
            }
            let has_footer = d.show_total || d.show_proxy_total;
            if has_footer {
                if has_header || d.show_speed || d.show_sparkline {
                    h += 8.0;
                }
                if d.show_total {
                    h += 18.0;
                }
                if d.show_proxy_total {
                    h += 18.0;
                }
            }
            (w, h.max(40.0))
        }
        LayoutKind::Card => {
            let w: f32 = 256.0;
            let mut h: f32 = 22.0;
            // Always show compact header row on card
            h += 22.0;
            if d.show_speed {
                h += 8.0 + 48.0;
            }
            if d.show_sparkline {
                h += 8.0 + 44.0;
            }
            if d.show_total || d.show_proxy_total {
                h += 9.0;
                if d.show_total {
                    h += 18.0;
                }
                if d.show_proxy_total {
                    h += 18.0;
                }
            }
            (w, h.max(52.0))
        }
    }
}

fn compute_pixel_size(hwnd: HWND, d: &OverlayData) -> (i32, i32, f32) {
    let s = dpi_scale(hwnd) * (d.scale.clamp(75, 145) as f32 / 100.0);
    let (lw, lh) = compute_logical_size(d);
    let pw = (lw * s).round().max(96.0) as i32;
    let ph = (lh * s).round().max(28.0) as i32;
    (pw, ph, s)
}

unsafe fn apply_window_backdrop(
    hwnd: HWND,
    theme: ThemeKind,
    layout: LayoutKind,
    width: i32,
    height: i32,
    layered_passthrough: bool,
) {
    let build = build_number();
    let is_win11 = build >= WINDOWS_11_BUILD;

    // Set extended styles: add WS_EX_LAYERED | WS_EX_TRANSPARENT only in click-through mode
    let mut ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    ex_style |= WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    if layered_passthrough {
        ex_style |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
    } else {
        ex_style &= !(WS_EX_LAYERED | WS_EX_TRANSPARENT);
    }
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style as isize);

    let use_blur = !layered_passthrough && theme != ThemeKind::Oled;
    let dark = theme != ThemeKind::LightGlass;

    if layered_passthrough {
        // UpdateLayeredWindow handles alpha & shape itself; reset region & DWM frame
        SetWindowRgn(hwnd, null_mut(), 0);
        let zero = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 0,
        };
        DwmExtendFrameIntoClientArea(hwnd, &zero);
        if build >= SYSTEM_BACKDROP_BUILD {
            set_dwm_attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &DWMSBT_NONE);
        }
        if let Some(set_attr) = composition_attribute() {
            let mut policy = AccentPolicy {
                accent_state: ACCENT_DISABLED,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            };
            let mut data = CompositionAttributeData {
                attribute: WCA_ACCENT_POLICY,
                data: (&mut policy as *mut AccentPolicy).cast(),
                size: size_of::<AccentPolicy>(),
            };
            set_attr(hwnd, &mut data);
        }
        return;
    }

    // DWM-composited window (native Windows 11 Acrylic or Windows 10 BlurBehind)
    let margins = MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    DwmExtendFrameIntoClientArea(hwnd, &margins);

    if build >= 18985 {
        set_dwm_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &BOOL::from(dark));
    }

    if is_win11 {
        set_dwm_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &DWMWCP_ROUND);
        // Disable harsh default Windows border so our subtle hairline border shines cleanly
        set_dwm_attr(hwnd, DWMWA_BORDER_COLOR, &DWMWA_COLOR_NONE);
    }

    // For Pill shape (or Windows 10), clip window region cleanly to match rounded radius
    if layout == LayoutKind::Pill {
        let rgn = CreateRoundRectRgn(0, 0, width + 1, height + 1, height, height);
        SetWindowRgn(hwnd, rgn, 1);
    } else if !is_win11 {
        let r = ((12.0 * dpi_scale(hwnd)).round() as i32).max(8);
        let rgn = CreateRoundRectRgn(0, 0, width + 1, height + 1, r * 2, r * 2);
        SetWindowRgn(hwnd, rgn, 1);
    } else {
        SetWindowRgn(hwnd, null_mut(), 1);
    }

    if build >= SYSTEM_BACKDROP_BUILD {
        // Prefer official Windows 11 Acrylic backdrop (zero drag lag on Win11!)
        let backdrop = if use_blur {
            DWMSBT_TRANSIENTWINDOW
        } else {
            DWMSBT_NONE
        };
        set_dwm_attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &backdrop);
        if let Some(set_attr) = composition_attribute() {
            let mut policy = AccentPolicy {
                accent_state: ACCENT_DISABLED,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            };
            let mut data = CompositionAttributeData {
                attribute: WCA_ACCENT_POLICY,
                data: (&mut policy as *mut AccentPolicy).cast(),
                size: size_of::<AccentPolicy>(),
            };
            set_attr(hwnd, &mut data);
        }
    } else if let Some(set_attr) = composition_attribute() {
        let mut policy = AccentPolicy {
            accent_state: if use_blur {
                ACCENT_ENABLE_BLURBEHIND
            } else {
                ACCENT_DISABLED
            },
            accent_flags: 2,
            gradient_color: 0,
            animation_id: 0,
        };
        let mut data = CompositionAttributeData {
            attribute: WCA_ACCENT_POLICY,
            data: (&mut policy as *mut AccentPolicy).cast(),
            size: size_of::<AccentPolicy>(),
        };
        set_attr(hwnd, &mut data);
    }
}

unsafe fn sync_window(hwnd: HWND) {
    let (data, pos_init) = snapshot_data();
    if !data.visible {
        LOCAL.with(|loc| {
            let mut loc = loc.borrow_mut();
            if loc.last_visible {
                ShowWindow(hwnd, SW_HIDE);
                loc.last_visible = false;
            }
        });
        return;
    }

    let (width, height, scale_factor) = compute_pixel_size(hwnd, &data);
    let layered_passthrough = data.locked && data.click_through;

    let mut need_move = false;
    let (mut target_x, mut target_y) = (data.x, data.y);
    if !pos_init {
        let work = monitor_work_area(hwnd);
        if target_x < 0 || target_y < 0 {
            let margin = (20.0 * dpi_scale(hwnd)).round() as i32;
            target_x = (work.right - width - margin).max(work.left + 8);
            target_y = (work.top + margin).max(work.top + 8);
        } else {
            target_x = target_x.clamp(work.left, (work.right - width).max(work.left));
            target_y = target_y.clamp(work.top, (work.bottom - height).max(work.top));
        }
        {
            let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
            guard.data.x = target_x;
            guard.data.y = target_y;
            guard.position_initialized = true;
        }
        need_move = true;
    }

    let mut need_style = false;
    let mut need_resize = false;
    let mut became_visible = false;
    LOCAL.with(|loc| {
        let mut loc = loc.borrow_mut();
        if loc.last_width != width || loc.last_height != height {
            need_resize = true;
            loc.last_width = width;
            loc.last_height = height;
        }
        if loc.last_theme != Some(data.theme)
            || loc.last_layout != Some(data.layout)
            || loc.last_layered_passthrough != Some(layered_passthrough)
            || (need_resize && data.layout == LayoutKind::Pill)
        {
            need_style = true;
            loc.last_theme = Some(data.theme);
            loc.last_layout = Some(data.layout);
            loc.last_layered_passthrough = Some(layered_passthrough);
        }
        if !loc.last_visible {
            became_visible = true;
            loc.last_visible = true;
        }
    });

    if need_style {
        apply_window_backdrop(
            hwnd,
            data.theme,
            data.layout,
            width,
            height,
            layered_passthrough,
        );
    }

    let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if !need_move {
        flags |= SWP_NOMOVE;
    }
    if !need_resize {
        flags |= SWP_NOSIZE;
    }
    if need_style {
        flags |= SWP_FRAMECHANGED;
    }
    if need_move || need_resize || need_style || became_visible {
        SetWindowPos(hwnd, HWND_TOPMOST, target_x, target_y, width, height, flags);
    }
    if became_visible {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }

    if layered_passthrough {
        present_layered(hwnd, &data, width, height, scale_factor);
    } else {
        InvalidateRect(hwnd, null(), 0);
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_OVERLAY_SYNC => {
            sync_window(hwnd);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(hwnd, &mut ps);
            let (data, _) = snapshot_data();
            let layered_passthrough = data.locked && data.click_through;
            if !layered_passthrough && data.visible {
                let (w, h, s) = compute_pixel_size(hwnd, &data);
                let hovering = LOCAL.with(|loc| loc.borrow().hovering);
                let canvas = render_overlay(&data, w, h, s, hovering, false);
                blit_canvas_to_dc(hdc, &canvas);
            }
            EndPaint(hwnd, &ps);
            0
        }
        WM_DPICHANGED => {
            sync_window(hwnd);
            0
        }
        WM_SETCURSOR => {
            let (data, _) = snapshot_data();
            if !data.locked {
                let mut pt = POINT { x: 0, y: 0 };
                GetCursorPos(&mut pt);
                let mut rect: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut rect);
                let local_x = pt.x - rect.left;
                let local_y = pt.y - rect.top;
                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;
                let grip = (16.0 * dpi_scale(hwnd)).round() as i32;
                let cursor = if local_x >= w - grip && local_y >= h - grip {
                    IDC_SIZENWSE
                } else {
                    IDC_SIZEALL
                };
                SetCursor(LoadCursorW(null_mut(), cursor));
                return 1;
            }
            SetCursor(LoadCursorW(null_mut(), IDC_ARROW));
            1
        }
        WM_LBUTTONDOWN => {
            let (data, _) = snapshot_data();
            if data.locked {
                return 0;
            }
            let mut cursor = POINT { x: 0, y: 0 };
            GetCursorPos(&mut cursor);
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut rect);
            let local_x = cursor.x - rect.left;
            let local_y = cursor.y - rect.top;
            let w = rect.right - rect.left;
            let h = rect.bottom - rect.top;
            let grip = (16.0 * dpi_scale(hwnd)).round() as i32;

            LOCAL.with(|loc| {
                let mut loc = loc.borrow_mut();
                if local_x >= w - grip && local_y >= h - grip {
                    loc.resizing = true;
                    loc.dragging = false;
                    loc.resize_start_x = cursor.x;
                    loc.resize_start_scale = data.scale;
                } else {
                    loc.dragging = true;
                    loc.resizing = false;
                    loc.drag_start_cursor = cursor;
                    loc.drag_start_win = POINT {
                        x: rect.left,
                        y: rect.top,
                    };
                }
            });
            SetCapture(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let mut need_hover_redraw = false;
            LOCAL.with(|loc| {
                let mut loc = loc.borrow_mut();
                if !loc.hovering {
                    loc.hovering = true;
                    need_hover_redraw = true;
                }
                if !loc.tracking_leave {
                    loc.tracking_leave = true;
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut tme);
                }
            });

            let (dragging, resizing, drag_start_cursor, drag_start_win, r_start_x, r_start_scale) =
                LOCAL.with(|loc| {
                    let l = loc.borrow();
                    (
                        l.dragging,
                        l.resizing,
                        l.drag_start_cursor,
                        l.drag_start_win,
                        l.resize_start_x,
                        l.resize_start_scale,
                    )
                });

            if dragging {
                let (data, _) = snapshot_data();
                let mut cursor = POINT { x: 0, y: 0 };
                GetCursorPos(&mut cursor);
                let mut rect: RECT = std::mem::zeroed();
                GetWindowRect(hwnd, &mut rect);
                let w = rect.right - rect.left;
                let h = rect.bottom - rect.top;

                let mut nx = drag_start_win.x + (cursor.x - drag_start_cursor.x);
                let mut ny = drag_start_win.y + (cursor.y - drag_start_cursor.y);

                let work = monitor_work_area(hwnd);
                let snap = (14.0 * dpi_scale(hwnd)).round() as i32;
                let pad = (8.0 * dpi_scale(hwnd)).round() as i32;
                if data.snap_to_edge {
                    if (nx - (work.left + pad)).abs() < snap {
                        nx = work.left + pad;
                    } else if ((work.right - w - pad) - nx).abs() < snap {
                        nx = work.right - w - pad;
                    }
                    if (ny - (work.top + pad)).abs() < snap {
                        ny = work.top + pad;
                    } else if ((work.bottom - h - pad) - ny).abs() < snap {
                        ny = work.bottom - h - pad;
                    }
                }
                nx = nx.clamp(work.left, (work.right - w).max(work.left));
                ny = ny.clamp(work.top, (work.bottom - h).max(work.top));

                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    nx,
                    ny,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
                {
                    let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                    guard.data.x = nx;
                    guard.data.y = ny;
                    guard.position_initialized = true;
                }
            } else if resizing {
                let mut cursor = POINT { x: 0, y: 0 };
                GetCursorPos(&mut cursor);
                let dx = (cursor.x - r_start_x) as f32 / dpi_scale(hwnd);
                let next_scale = (r_start_scale as f32 + dx * 0.45).round() as i32;
                let next_scale = next_scale.clamp(75, 145);
                let changed = {
                    let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                    if guard.data.scale != next_scale {
                        guard.data.scale = next_scale;
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    sync_window(hwnd);
                }
            } else if need_hover_redraw {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            LOCAL.with(|loc| {
                let mut loc = loc.borrow_mut();
                loc.hovering = false;
                loc.tracking_leave = false;
            });
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let (was_dragging, was_resizing) = LOCAL.with(|loc| {
                let mut loc = loc.borrow_mut();
                let d = loc.dragging;
                let r = loc.resizing;
                loc.dragging = false;
                loc.resizing = false;
                (d, r)
            });
            if was_dragging || was_resizing {
                ReleaseCapture();
                let (data, _) = snapshot_data();
                if was_dragging {
                    push_event(|ev| {
                        ev.x = Some(data.x);
                        ev.y = Some(data.y);
                    });
                }
                if was_resizing {
                    push_event(|ev| {
                        ev.scale = Some(data.scale);
                    });
                }
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let (data, _) = snapshot_data();
            if data.double_click_open && !(data.locked && data.click_through) {
                let _ = std::thread::spawn(|| {
                    let _ = crate::window::show();
                });
                push_event(|ev| {
                    ev.open_main = true;
                });
            }
            0
        }
        WM_RBUTTONUP => {
            show_context_menu(hwnd);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_context_menu(hwnd: HWND) {
    let (data, _) = snapshot_data();
    let zh = data.zh;
    let menu: HMENU = CreatePopupMenu();
    if menu.is_null() {
        return;
    }

    let add_item = |id: u32, text: &str, checked: Option<bool>| {
        let mut flags = MF_STRING;
        if let Some(c) = checked {
            flags |= if c { MF_CHECKED } else { MF_UNCHECKED };
        }
        AppendMenuW(menu, flags, id as usize, wide(text).as_ptr());
    };

    add_item(
        MENU_OPEN_MAIN,
        if zh { "打开 FlClash 主窗口" } else { "Show FlClash" },
        None,
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, null());

    add_item(
        MENU_LAYOUT_PILL,
        if zh { "外观：胶囊横条" } else { "Layout: Pill" },
        Some(data.layout == LayoutKind::Pill),
    );
    add_item(
        MENU_LAYOUT_COMPACT,
        if zh { "外观：精致双行" } else { "Layout: Compact" },
        Some(data.layout == LayoutKind::Compact),
    );
    add_item(
        MENU_LAYOUT_CARD,
        if zh { "外观：仪表卡片" } else { "Layout: Card" },
        Some(data.layout == LayoutKind::Card),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, null());

    add_item(
        MENU_THEME_MILD,
        if zh { "材质：轻度毛玻璃" } else { "Style: Mild Frosted" },
        Some(data.theme == ThemeKind::MildGlass),
    );
    add_item(
        MENU_THEME_DARK,
        if zh { "材质：深色磨砂" } else { "Style: Dark Frosted" },
        Some(data.theme == ThemeKind::DarkGlass),
    );
    add_item(
        MENU_THEME_LIGHT,
        if zh { "材质：浅色磨砂" } else { "Style: Light Frosted" },
        Some(data.theme == ThemeKind::LightGlass),
    );
    add_item(
        MENU_THEME_OLED,
        if zh { "材质：纯黑高对比" } else { "Style: Pure Dark" },
        Some(data.theme == ThemeKind::Oled),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, null());

    add_item(
        MENU_LOCK_POS,
        if zh { "锁定位置" } else { "Lock Position" },
        Some(data.locked && !data.click_through),
    );
    add_item(
        MENU_LOCK_PASSTHROUGH,
        if zh {
            "锁定并鼠标穿透"
        } else {
            "Lock + Click-through"
        },
        Some(data.locked && data.click_through),
    );
    AppendMenuW(menu, MF_SEPARATOR, 0, null());

    add_item(
        MENU_HIDE,
        if zh { "隐藏悬浮窗" } else { "Hide Floating Window" },
        None,
    );

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        null(),
    ) as u32;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match cmd {
        MENU_OPEN_MAIN => {
            let _ = std::thread::spawn(|| {
                let _ = crate::window::show();
            });
            push_event(|ev| ev.open_main = true);
        }
        MENU_LAYOUT_PILL | MENU_LAYOUT_COMPACT | MENU_LAYOUT_CARD => {
            let layout = match cmd {
                MENU_LAYOUT_PILL => LayoutKind::Pill,
                MENU_LAYOUT_CARD => LayoutKind::Card,
                _ => LayoutKind::Compact,
            };
            {
                let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                guard.data.layout = layout;
            }
            push_event(|ev| ev.layout = Some(layout));
            sync_window(hwnd);
        }
        MENU_THEME_MILD | MENU_THEME_DARK | MENU_THEME_LIGHT | MENU_THEME_OLED => {
            let theme = match cmd {
                MENU_THEME_DARK => ThemeKind::DarkGlass,
                MENU_THEME_LIGHT => ThemeKind::LightGlass,
                MENU_THEME_OLED => ThemeKind::Oled,
                _ => ThemeKind::MildGlass,
            };
            {
                let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                guard.data.theme = theme;
            }
            push_event(|ev| ev.theme = Some(theme));
            sync_window(hwnd);
        }
        MENU_LOCK_POS => {
            let next_locked = !(data.locked && !data.click_through);
            {
                let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                guard.data.locked = next_locked;
                guard.data.click_through = false;
            }
            push_event(|ev| {
                ev.locked = Some(next_locked);
                ev.click_through = Some(false);
            });
            sync_window(hwnd);
        }
        MENU_LOCK_PASSTHROUGH => {
            let next_locked = !(data.locked && data.click_through);
            {
                let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                guard.data.locked = next_locked;
                guard.data.click_through = true;
            }
            push_event(|ev| {
                ev.locked = Some(next_locked);
                ev.click_through = Some(true);
            });
            sync_window(hwnd);
        }
        MENU_HIDE => {
            {
                let mut guard = shared().lock().unwrap_or_else(|e| e.into_inner());
                guard.data.visible = false;
            }
            push_event(|ev| ev.hide = true);
            sync_window(hwnd);
        }
        _ => {}
    }
}

// ============================================================================
// 32-bit Premultiplied BGRA Software Renderer + GDI Grayscale-AA Text
// ============================================================================

#[derive(Clone, Copy)]
struct Rgba(u8, u8, u8, u8);

struct Palette {
    bg_top: Rgba,
    bg_bottom: Rgba,
    border: Rgba,
    top_gleam: Rgba,
    divider: Rgba,
    chip_bg: Rgba,
    chip_border: Rgba,
    text: Rgba,
    muted: Rgba,
    down: Rgba,
    up: Rgba,
    proxy: Rgba,
    tun_on: Rgba,
    tun_off: Rgba,
    text_shadow: Option<Rgba>,
}

fn palette_for(theme: ThemeKind, layered_fallback: bool) -> Palette {
    match theme {
        ThemeKind::MildGlass => Palette {
            bg_top: Rgba(24, 30, 44, if layered_fallback { 164 } else { 112 }),
            bg_bottom: Rgba(15, 20, 32, if layered_fallback { 148 } else { 92 }),
            border: Rgba(255, 255, 255, 26),
            top_gleam: Rgba(255, 255, 255, 20),
            divider: Rgba(255, 255, 255, 20),
            chip_bg: Rgba(255, 255, 255, 20),
            chip_border: Rgba(255, 255, 255, 18),
            text: Rgba(248, 250, 252, 255),
            muted: Rgba(241, 245, 249, 198),
            down: Rgba(110, 231, 183, 255),
            up: Rgba(125, 211, 252, 255),
            proxy: Rgba(233, 213, 255, 255),
            tun_on: Rgba(52, 211, 153, 255),
            tun_off: Rgba(148, 163, 184, 210),
            text_shadow: Some(Rgba(0, 0, 0, 108)),
        },
        ThemeKind::DarkGlass => Palette {
            bg_top: Rgba(18, 22, 31, if layered_fallback { 222 } else { 196 }),
            bg_bottom: Rgba(15, 19, 28, if layered_fallback { 216 } else { 188 }),
            border: Rgba(255, 255, 255, 30),
            top_gleam: Rgba(255, 255, 255, 20),
            divider: Rgba(255, 255, 255, 24),
            chip_bg: Rgba(255, 255, 255, 18),
            chip_border: Rgba(255, 255, 255, 20),
            text: Rgba(241, 245, 249, 255),
            muted: Rgba(203, 213, 225, 188),
            down: Rgba(52, 211, 153, 255),
            up: Rgba(56, 189, 248, 255),
            proxy: Rgba(192, 132, 252, 255),
            tun_on: Rgba(52, 211, 153, 255),
            tun_off: Rgba(148, 163, 184, 190),
            text_shadow: None,
        },
        ThemeKind::LightGlass => Palette {
            bg_top: Rgba(255, 255, 255, if layered_fallback { 226 } else { 204 }),
            bg_bottom: Rgba(248, 250, 252, if layered_fallback { 220 } else { 196 }),
            border: Rgba(15, 23, 42, 26),
            top_gleam: Rgba(255, 255, 255, 180),
            divider: Rgba(15, 23, 42, 22),
            chip_bg: Rgba(15, 23, 42, 13),
            chip_border: Rgba(15, 23, 42, 18),
            text: Rgba(15, 23, 42, 255),
            muted: Rgba(51, 65, 85, 188),
            down: Rgba(5, 150, 105, 255),
            up: Rgba(2, 132, 199, 255),
            proxy: Rgba(124, 58, 237, 255),
            tun_on: Rgba(16, 185, 129, 255),
            tun_off: Rgba(148, 163, 184, 210),
            text_shadow: None,
        },
        ThemeKind::Oled => Palette {
            bg_top: Rgba(8, 10, 14, 240),
            bg_bottom: Rgba(6, 8, 12, 242),
            border: Rgba(148, 163, 184, 52),
            top_gleam: Rgba(255, 255, 255, 16),
            divider: Rgba(148, 163, 184, 38),
            chip_bg: Rgba(148, 163, 184, 28),
            chip_border: Rgba(148, 163, 184, 34),
            text: Rgba(248, 250, 252, 255),
            muted: Rgba(148, 163, 184, 200),
            down: Rgba(74, 222, 128, 255),
            up: Rgba(96, 165, 250, 255),
            proxy: Rgba(216, 180, 254, 255),
            tun_on: Rgba(74, 222, 128, 255),
            tun_off: Rgba(148, 163, 184, 180),
            text_shadow: None,
        },
    }
}

struct Canvas {
    width: i32,
    height: i32,
    /// Premultiplied BGRA pixels, top-down.
    pixels: Vec<u32>,
}

impl Canvas {
    fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; (width * height) as usize],
        }
    }

    #[inline]
    fn blend_pixel(&mut self, x: i32, y: i32, c: Rgba, coverage: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height || coverage <= 0.0 {
            return;
        }
        let sa = (c.3 as f32 / 255.0) * coverage.clamp(0.0, 1.0);
        if sa <= 0.001 {
            return;
        }
        let idx = (y * self.width + x) as usize;
        let dst = self.pixels[idx];
        let db = (dst & 0xFF) as f32;
        let dg = ((dst >> 8) & 0xFF) as f32;
        let dr = ((dst >> 16) & 0xFF) as f32;
        let da = ((dst >> 24) & 0xFF) as f32;

        let inv = 1.0 - sa;
        let ob = (c.2 as f32 * sa + db * inv).round().clamp(0.0, 255.0) as u32;
        let og = (c.1 as f32 * sa + dg * inv).round().clamp(0.0, 255.0) as u32;
        let or = (c.0 as f32 * sa + dr * inv).round().clamp(0.0, 255.0) as u32;
        let oa = (255.0 * sa + da * inv).round().clamp(0.0, 255.0) as u32;

        self.pixels[idx] = ob | (og << 8) | (or << 16) | (oa << 24);
    }

    fn fill_rounded_rect_grad(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        radius: f32,
        top: Rgba,
        bottom: Rgba,
        border: Option<Rgba>,
    ) {
        let min_x = (x0.floor() as i32 - 1).max(0);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_x = (x1.ceil() as i32 + 1).min(self.width - 1);
        let max_y = (y1.ceil() as i32 + 1).min(self.height - 1);
        let hw = (x1 - x0) * 0.5;
        let hh = (y1 - y0) * 0.5;
        let cx = x0 + hw;
        let cy = y0 + hh;
        let r = radius.min(hw).min(hh).max(0.0);
        let h_span = (y1 - y0).max(1.0);

        for py in min_y..=max_y {
            let t = ((py as f32 + 0.5 - y0) / h_span).clamp(0.0, 1.0);
            let fill = Rgba(
                (top.0 as f32 + (bottom.0 as f32 - top.0 as f32) * t).round() as u8,
                (top.1 as f32 + (bottom.1 as f32 - top.1 as f32) * t).round() as u8,
                (top.2 as f32 + (bottom.2 as f32 - top.2 as f32) * t).round() as u8,
                (top.3 as f32 + (bottom.3 as f32 - top.3 as f32) * t).round() as u8,
            );
            let dy = (py as f32 + 0.5 - cy).abs() - (hh - r);
            for px in min_x..=max_x {
                let dx = (px as f32 + 0.5 - cx).abs() - (hw - r);
                let dist = (dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0)) - r;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, fill, cov);
                }
                if let Some(bc) = border {
                    let ring = (1.0 - (dist + 0.6).abs()).clamp(0.0, 1.0) * cov;
                    if ring > 0.0 {
                        self.blend_pixel(px, py, bc, ring);
                    }
                }
            }
        }
    }

    fn fill_circle(&mut self, cx: f32, cy: f32, radius: f32, c: Rgba) {
        let min_x = ((cx - radius - 1.0).floor() as i32).max(0);
        let max_x = ((cx + radius + 1.0).ceil() as i32).min(self.width - 1);
        let min_y = ((cy - radius - 1.0).floor() as i32).max(0);
        let max_y = ((cy + radius + 1.0).ceil() as i32).min(self.height - 1);
        for py in min_y..=max_y {
            for px in min_x..=max_x {
                let d = (px as f32 + 0.5 - cx).hypot(py as f32 + 0.5 - cy) - radius;
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    fn draw_hline(&mut self, x0: i32, x1: i32, y: i32, c: Rgba) {
        for x in x0..=x1 {
            self.blend_pixel(x, y, c, 1.0);
        }
    }

    fn draw_vline(&mut self, x: i32, y0: i32, y1: i32, c: Rgba) {
        for y in y0..=y1 {
            self.blend_pixel(x, y, c, 1.0);
        }
    }

    fn draw_line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, thickness: f32, c: Rgba) {
        let half = thickness * 0.5;
        let min_x = (x0.min(x1) - half - 1.5).floor() as i32;
        let max_x = (x0.max(x1) + half + 1.5).ceil() as i32;
        let min_y = (y0.min(y1) - half - 1.5).floor() as i32;
        let max_y = (y0.max(y1) + half + 1.5).ceil() as i32;
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;

        for py in min_y.max(0)..=max_y.min(self.height - 1) {
            for px in min_x.max(0)..=max_x.min(self.width - 1) {
                let fx = px as f32 + 0.5;
                let fy = py as f32 + 0.5;
                let t = if len_sq > 0.0001 {
                    (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let proj_x = x0 + t * dx;
                let proj_y = y0 + t * dy;
                let dist = (fx - proj_x).hypot(fy - proj_y) - half;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(px, py, c, cov);
                }
            }
        }
    }

    fn draw_sparkline(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        down: &[f32],
        up: &[f32],
        down_color: Rgba,
        up_color: Rgba,
        s: f32,
    ) {
        if w < 8.0 || h < 6.0 {
            return;
        }
        let n = down.len().max(up.len());
        if n < 2 {
            // Subtle flat baseline when no history yet
            let by = (y + h - 2.0).round() as i32;
            self.draw_hline(
                x.round() as i32,
                (x + w).round() as i32,
                by,
                Rgba(down_color.0, down_color.1, down_color.2, 70),
            );
            return;
        }

        let mut max_v: f32 = 8192.0; // 8 KB/s floor so idle stays calm
        for &v in down.iter().chain(up.iter()) {
            if v > max_v {
                max_v = v;
            }
        }

        let point_at = |series: &[f32], i: usize| -> (f32, f32) {
            let v = series.get(i).copied().unwrap_or(0.0).max(0.0);
            let px = x + (i as f32 / (n - 1) as f32) * w;
            let py = y + h - 1.5 - (v / max_v).clamp(0.0, 1.0) * (h - 3.0);
            (px, py)
        };

        // Soft vertical gradient fill under download curve
        let ix0 = x.floor() as i32;
        let ix1 = (x + w).ceil() as i32;
        let iy1 = (y + h).ceil() as i32;
        for px in ix0.max(0)..=ix1.min(self.width - 1) {
            let frac = ((px as f32 - x) / w).clamp(0.0, 1.0) * (n - 1) as f32;
            let i0 = (frac.floor() as usize).min(n - 1);
            let i1 = (i0 + 1).min(n - 1);
            let f = frac - i0 as f32;
            let v0 = down.get(i0).copied().unwrap_or(0.0);
            let v1 = down.get(i1).copied().unwrap_or(0.0);
            let v = v0 + (v1 - v0) * f;
            let top_y = (y + h - 1.5 - (v / max_v).clamp(0.0, 1.0) * (h - 3.0)).ceil() as i32;
            for py in top_y.max(y.floor() as i32)..=iy1.min(self.height - 1) {
                let gy = ((py as f32 - y) / h).clamp(0.0, 1.0);
                let alpha = ((1.0 - gy) * 76.0).round() as u8;
                self.blend_pixel(
                    px,
                    py,
                    Rgba(down_color.0, down_color.1, down_color.2, alpha),
                    1.0,
                );
            }
        }

        // Download & upload antialiased curves
        let dn_thick = (1.45 * s).clamp(1.2, 2.4);
        let up_thick = (1.10 * s).clamp(1.0, 1.8);
        let up_soft = Rgba(up_color.0, up_color.1, up_color.2, 195);
        for i in 0..(n - 1) {
            let (ax, ay) = point_at(down, i);
            let (bx, by) = point_at(down, i + 1);
            self.draw_line_aa(ax, ay, bx, by, dn_thick, down_color);
            if !up.is_empty() {
                let (ux0, uy0) = point_at(up, i);
                let (ux1, uy1) = point_at(up, i + 1);
                self.draw_line_aa(ux0, uy0, ux1, uy1, up_thick, up_soft);
            }
        }
    }

    fn apply_global_opacity(&mut self, opacity_percent: i32) {
        if opacity_percent >= 100 {
            return;
        }
        let f = opacity_percent.clamp(30, 100) as f32 / 100.0;
        for px in &mut self.pixels {
            let b = ((*px & 0xFF) as f32 * f).round() as u32;
            let g = (((*px >> 8) & 0xFF) as f32 * f).round() as u32;
            let r = (((*px >> 16) & 0xFF) as f32 * f).round() as u32;
            let a = (((*px >> 24) & 0xFF) as f32 * f).round() as u32;
            *px = b | (g << 8) | (r << 16) | (a << 24);
        }
    }
}

struct TextBrush {
    dc: HDC,
    bitmap: HBITMAP,
    bits: *const u32,
    w: i32,
    h: i32,
}

impl TextBrush {
    unsafe fn new(w: i32, h: i32) -> Option<Self> {
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(null_mut(), screen);
        if dc.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            },
            bmiColors: [std::mem::zeroed()],
        };
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        SelectObject(dc, bitmap as HGDIOBJ);
        SetBkMode(dc, OPAQUE as i32);
        SetBkColor(dc, 0x0000_0000);
        SetTextColor(dc, 0x00FF_FFFF);
        Some(Self {
            dc,
            bitmap,
            bits: bits as *const u32,
            w,
            h,
        })
    }

    unsafe fn draw(
        &self,
        canvas: &mut Canvas,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        font_px: i32,
        weight: i32,
        right_align: bool,
        color: Rgba,
        shadow: Option<Rgba>,
    ) {
        if text.is_empty() || w <= 2 || h <= 2 {
            return;
        }
        let rw = w.min(self.w);
        let rh = h.min(self.h);

        // Clear only the scratch region we'll paint into
        let pixels = std::slice::from_raw_parts_mut(self.bits as *mut u32, (self.w * self.h) as usize);
        for row in 0..rh {
            let start = (row * self.w) as usize;
            pixels[start..start + rw as usize].fill(0);
        }

        let face = wide("Segoe UI");
        let font: HFONT = CreateFontW(
            -font_px.max(9),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            OUT_DEFAULT_PRECIS as u32,
            CLIP_DEFAULT_PRECIS as u32,
            ANTIALIASED_QUALITY as u32,
            (DEFAULT_PITCH | FF_DONTCARE) as u32,
            face.as_ptr(),
        );
        let old = SelectObject(self.dc, font as HGDIOBJ);

        let mut wide_text = wide(text);
        let text_len = wide_text.len().saturating_sub(1) as i32;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: rw,
            bottom: rh,
        };
        let align = if right_align { DT_RIGHT } else { DT_LEFT };
        DrawTextW(
            self.dc,
            wide_text.as_mut_ptr(),
            text_len,
            &mut rect,
            align | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );

        SelectObject(self.dc, old);
        DeleteObject(font as HGDIOBJ);

        let src = std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize);
        if let Some(sh) = shadow {
            for row in 0..rh {
                let row_off = (row * self.w) as usize;
                for col in 0..rw {
                    let px = src[row_off + col as usize];
                    let cov = (px & 0xFF).max((px >> 8) & 0xFF).max((px >> 16) & 0xFF);
                    if cov > 0 {
                        canvas.blend_pixel(x + col, y + row + 1, sh, cov as f32 / 255.0);
                    }
                }
            }
        }
        for row in 0..rh {
            let row_off = (row * self.w) as usize;
            for col in 0..rw {
                let px = src[row_off + col as usize];
                let cov = (px & 0xFF).max((px >> 8) & 0xFF).max((px >> 16) & 0xFF);
                if cov > 0 {
                    canvas.blend_pixel(x + col, y + row, color, cov as f32 / 255.0);
                }
            }
        }
    }
}

impl Drop for TextBrush {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.bitmap as HGDIOBJ);
            DeleteDC(self.dc);
        }
    }
}

fn fmt_bytes(bytes: u64) -> (String, &'static str) {
    if bytes < 1024 {
        return (bytes.to_string(), "B");
    }
    let kb = bytes as f64 / 1024.0;
    if kb < 1024.0 {
        let v = if kb < 100.0 {
            format!("{kb:.1}")
        } else {
            format!("{kb:.0}")
        };
        return (v, "KB");
    }
    let mb = kb / 1024.0;
    if mb < 1024.0 {
        let v = if mb < 10.0 {
            format!("{mb:.2}")
        } else {
            format!("{mb:.1}")
        };
        return (v, "MB");
    }
    let gb = mb / 1024.0;
    if gb < 1024.0 {
        return (format!("{gb:.2}"), "GB");
    }
    (format!("{:.2}", gb / 1024.0), "TB")
}

fn fmt_str(bytes: u64, suffix: &str) -> String {
    let (v, u) = fmt_bytes(bytes);
    format!("{v} {u}{suffix}")
}

fn render_overlay(
    d: &OverlayData,
    w: i32,
    h: i32,
    s: f32,
    hovering: bool,
    layered_passthrough: bool,
) -> Canvas {
    let mut canvas = Canvas::new(w, h);
    let pal = palette_for(d.theme, layered_passthrough);

    let radius = match d.layout {
        LayoutKind::Pill => h as f32 * 0.5,
        LayoutKind::Compact | LayoutKind::Card => {
            if layered_passthrough || build_number() < WINDOWS_11_BUILD {
                12.0 * s
            } else {
                8.0 * dpi_scale(OVERLAY_HWND.load(Ordering::Acquire))
            }
        }
    };

    // Main rounded surface with delicate hairline border
    canvas.fill_rounded_rect_grad(
        0.0,
        0.0,
        w as f32,
        h as f32,
        radius,
        pal.bg_top,
        pal.bg_bottom,
        Some(pal.border),
    );
    // Subtle top edge glass gleam
    let gleam_inset = (radius * 0.75).round() as i32;
    if w > gleam_inset * 2 + 4 {
        canvas.draw_hline(gleam_inset, w - gleam_inset, 1, pal.top_gleam);
    }

    let brush = unsafe { TextBrush::new(w, h) };
    let Some(brush) = brush else {
        canvas.apply_global_opacity(d.opacity);
        return canvas;
    };

    let any = d.show_speed
        || d.show_total
        || d.show_proxy_total
        || d.show_sparkline
        || d.show_tun
        || d.show_node;

    unsafe {
        if !any {
            let msg = if d.zh {
                "请在设置中勾选显示项"
            } else {
                "Select metrics in settings"
            };
            brush.draw(
                &mut canvas,
                msg,
                (12.0 * s) as i32,
                0,
                w - (24.0 * s) as i32,
                h,
                (12.0 * s) as i32,
                FW_NORMAL as i32,
                false,
                pal.muted,
                pal.text_shadow,
            );
        } else {
            match d.layout {
                LayoutKind::Pill => paint_pill(&mut canvas, &brush, d, &pal, w, h, s),
                LayoutKind::Compact => paint_compact(&mut canvas, &brush, d, &pal, w, h, s),
                LayoutKind::Card => paint_card(&mut canvas, &brush, d, &pal, w, h, s),
            }
        }
    }

    // Subtle bottom-right resize grip when hovered and unlocked
    if hovering && !d.locked {
        let g = pal.muted;
        let grip_c = Rgba(g.0, g.1, g.2, 130);
        let m = 4.0 * s;
        canvas.draw_line_aa(
            w as f32 - m - 7.0 * s,
            h as f32 - m,
            w as f32 - m,
            h as f32 - m - 7.0 * s,
            1.1 * s,
            grip_c,
        );
        canvas.draw_line_aa(
            w as f32 - m - 3.5 * s,
            h as f32 - m,
            w as f32 - m,
            h as f32 - m - 3.5 * s,
            1.1 * s,
            grip_c,
        );
    }

    canvas.apply_global_opacity(d.opacity);
    canvas
}

unsafe fn paint_tun_chip(
    canvas: &mut Canvas,
    brush: &TextBrush,
    d: &OverlayData,
    pal: &Palette,
    x: f32,
    y: f32,
    s: f32,
) -> f32 {
    let cw = 44.0 * s;
    let ch = 17.0 * s;
    canvas.fill_rounded_rect_grad(
        x,
        y,
        x + cw,
        y + ch,
        ch * 0.5,
        pal.chip_bg,
        pal.chip_bg,
        Some(pal.chip_border),
    );
    let dot_c = if d.tun_enabled && d.running {
        pal.tun_on
    } else {
        pal.tun_off
    };
    canvas.fill_circle(x + 7.5 * s, y + ch * 0.5, 2.7 * s, dot_c);
    brush.draw(
        canvas,
        "TUN",
        (x + 13.0 * s) as i32,
        y as i32,
        (30.0 * s) as i32,
        ch as i32,
        (10.5 * s) as i32,
        FW_SEMIBOLD as i32,
        false,
        pal.text,
        pal.text_shadow,
    );
    cw
}

unsafe fn paint_pill(
    canvas: &mut Canvas,
    brush: &TextBrush,
    d: &OverlayData,
    pal: &Palette,
    w: i32,
    h: i32,
    s: f32,
) {
    let mut x = 11.0 * s;
    let mut first = true;
    let mut sep = |canvas: &mut Canvas, x: &mut f32| {
        if !first {
            *x += 3.0 * s;
            canvas.draw_vline(
                x.round() as i32,
                (8.0 * s) as i32,
                h - (8.0 * s) as i32,
                pal.divider,
            );
            *x += 6.0 * s;
        }
        first = false;
    };

    if d.show_tun {
        sep(canvas, &mut x);
        let cw = paint_tun_chip(canvas, brush, d, pal, x, (h as f32 - 17.0 * s) * 0.5, s);
        x += cw + 2.0 * s;
    }

    if d.show_speed {
        sep(canvas, &mut x);
        let dn = fmt_str(d.speed_down, "/s");
        let up = fmt_str(d.speed_up, "/s");
        brush.draw(
            canvas,
            "↓",
            x as i32,
            0,
            (10.0 * s) as i32,
            h,
            (12.0 * s) as i32,
            FW_BOLD as i32,
            false,
            pal.down,
            pal.text_shadow,
        );
        x += 10.0 * s;
        brush.draw(
            canvas,
            &dn,
            x as i32,
            0,
            (66.0 * s) as i32,
            h,
            (12.0 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        x += 68.0 * s;
        brush.draw(
            canvas,
            "↑",
            x as i32,
            0,
            (10.0 * s) as i32,
            h,
            (12.0 * s) as i32,
            FW_BOLD as i32,
            false,
            pal.up,
            pal.text_shadow,
        );
        x += 10.0 * s;
        brush.draw(
            canvas,
            &up,
            x as i32,
            0,
            (66.0 * s) as i32,
            h,
            (12.0 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        x += 68.0 * s;
    }

    if d.show_proxy_total {
        sep(canvas, &mut x);
        let label = if d.zh { "代理" } else { "Proxy" };
        let lw = if d.zh { 26.0 * s } else { 32.0 * s };
        brush.draw(
            canvas,
            label,
            x as i32,
            0,
            lw as i32,
            h,
            (11.0 * s) as i32,
            FW_MEDIUM as i32,
            false,
            pal.proxy,
            pal.text_shadow,
        );
        x += lw + 2.0 * s;
        let val = fmt_str(d.proxy_up.saturating_add(d.proxy_down), "");
        brush.draw(
            canvas,
            &val,
            x as i32,
            0,
            (64.0 * s) as i32,
            h,
            (11.5 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        x += 64.0 * s;
    }

    if d.show_total {
        sep(canvas, &mut x);
        let prefix = if d.zh { "总 " } else { "All " };
        let val = format!("{prefix}{}", fmt_str(d.total_up.saturating_add(d.total_down), ""));
        brush.draw(
            canvas,
            &val,
            x as i32,
            0,
            (80.0 * s) as i32,
            h,
            (11.0 * s) as i32,
            FW_NORMAL as i32,
            false,
            pal.muted,
            pal.text_shadow,
        );
        x += 80.0 * s;
    }

    if d.show_sparkline {
        sep(canvas, &mut x);
        canvas.draw_sparkline(
            x,
            (h as f32 - 18.0 * s) * 0.5,
            44.0 * s,
            18.0 * s,
            &d.history_down,
            &d.history_up,
            pal.down,
            pal.up,
            s,
        );
        x += 46.0 * s;
    }

    if d.show_node {
        sep(canvas, &mut x);
        let node = if d.node_name.is_empty() {
            if d.zh { "直连/未选" } else { "Direct" }
        } else {
            &d.node_name
        };
        let remain = (w as f32 - x - 12.0 * s).max(40.0);
        brush.draw(
            canvas,
            node,
            x as i32,
            0,
            remain as i32,
            h,
            (11.0 * s) as i32,
            FW_NORMAL as i32,
            false,
            pal.muted,
            pal.text_shadow,
        );
    }

    if d.locked {
        brush.draw(
            canvas,
            "🔒",
            w - (22.0 * s) as i32,
            0,
            (16.0 * s) as i32,
            h,
            (10.0 * s) as i32,
            FW_NORMAL as i32,
            true,
            pal.muted,
            pal.text_shadow,
        );
    }
}

unsafe fn paint_compact(
    canvas: &mut Canvas,
    brush: &TextBrush,
    d: &OverlayData,
    pal: &Palette,
    w: i32,
    _h: i32,
    s: f32,
) {
    let pad = 12.0 * s;
    let inner_w = w as f32 - pad * 2.0;
    let mut y = 9.0 * s;

    let has_header = d.show_tun || d.show_node || d.locked;
    if has_header {
        let mut hx = pad;
        if d.show_tun {
            let cw = paint_tun_chip(canvas, brush, d, pal, hx, y + 2.0 * s, s);
            hx += cw + 6.0 * s;
        }
        let right_reserve = (if d.show_sparkline { 52.0 * s } else { 0.0 })
            + (if d.locked { 16.0 * s } else { 0.0 });
        if d.show_node {
            let node = if d.node_name.is_empty() {
                if d.zh { "直连/未选" } else { "Direct" }
            } else {
                &d.node_name
            };
            let avail = (w as f32 - pad - right_reserve - hx).max(30.0);
            brush.draw(
                canvas,
                node,
                hx as i32,
                y as i32,
                avail as i32,
                (20.0 * s) as i32,
                (11.0 * s) as i32,
                FW_NORMAL as i32,
                false,
                pal.muted,
                pal.text_shadow,
            );
        }
        if d.show_sparkline {
            let sx = w as f32 - pad - (if d.locked { 16.0 * s } else { 0.0 }) - 48.0 * s;
            canvas.draw_sparkline(
                sx,
                y + 2.5 * s,
                48.0 * s,
                16.0 * s,
                &d.history_down,
                &d.history_up,
                pal.down,
                pal.up,
                s,
            );
        }
        if d.locked {
            brush.draw(
                canvas,
                "🔒",
                (w as f32 - pad - 14.0 * s) as i32,
                y as i32,
                (14.0 * s) as i32,
                (20.0 * s) as i32,
                (10.0 * s) as i32,
                FW_NORMAL as i32,
                true,
                pal.muted,
                pal.text_shadow,
            );
        }
        y += 22.0 * s;
    }

    if d.show_speed {
        if has_header {
            y += 6.0 * s;
        }
        let col_w = (inner_w - 8.0 * s) * 0.5;
        let dn_lbl = if d.zh { "↓ 下行" } else { "↓ Down" };
        let up_lbl = if d.zh { "↑ 上行" } else { "↑ Up" };

        brush.draw(
            canvas,
            dn_lbl,
            pad as i32,
            y as i32,
            col_w as i32,
            (14.0 * s) as i32,
            (10.5 * s) as i32,
            FW_MEDIUM as i32,
            false,
            pal.down,
            pal.text_shadow,
        );
        brush.draw(
            canvas,
            up_lbl,
            (pad + col_w + 8.0 * s) as i32,
            y as i32,
            col_w as i32,
            (14.0 * s) as i32,
            (10.5 * s) as i32,
            FW_MEDIUM as i32,
            false,
            pal.up,
            pal.text_shadow,
        );

        let dn_txt = fmt_str(d.speed_down, "/s");
        let up_txt = fmt_str(d.speed_up, "/s");
        brush.draw(
            canvas,
            &dn_txt,
            pad as i32,
            (y + 15.0 * s) as i32,
            col_w as i32,
            (22.0 * s) as i32,
            (14.5 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        brush.draw(
            canvas,
            &up_txt,
            (pad + col_w + 8.0 * s) as i32,
            (y + 15.0 * s) as i32,
            col_w as i32,
            (22.0 * s) as i32,
            (14.5 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        y += 38.0 * s;
    }

    if d.show_sparkline && !has_header {
        if d.show_speed {
            y += 6.0 * s;
        }
        canvas.draw_sparkline(
            pad,
            y,
            inner_w,
            20.0 * s,
            &d.history_down,
            &d.history_up,
            pal.down,
            pal.up,
            s,
        );
        y += 22.0 * s;
    }

    if d.show_total || d.show_proxy_total {
        if has_header || d.show_speed || d.show_sparkline {
            y += 4.0 * s;
            canvas.draw_hline(
                pad as i32,
                (w as f32 - pad) as i32,
                y.round() as i32,
                pal.divider,
            );
            y += 4.0 * s;
        }
        if d.show_total {
            let lbl = if d.zh { "累计流量" } else { "Total" };
            let val = format!("↓{} / ↑{}", fmt_str(d.total_down, ""), fmt_str(d.total_up, ""));
            brush.draw(
                canvas,
                lbl,
                pad as i32,
                y as i32,
                (58.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_NORMAL as i32,
                false,
                pal.muted,
                pal.text_shadow,
            );
            brush.draw(
                canvas,
                &val,
                (pad + 58.0 * s) as i32,
                y as i32,
                (inner_w - 58.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_NORMAL as i32,
                true,
                pal.text,
                pal.text_shadow,
            );
            y += 18.0 * s;
        }
        if d.show_proxy_total {
            let lbl = if d.zh { "代理累计" } else { "Proxy" };
            let sum = d.proxy_up.saturating_add(d.proxy_down);
            let val = format!("{} (↓{})", fmt_str(sum, ""), fmt_str(d.proxy_down, ""));
            brush.draw(
                canvas,
                lbl,
                pad as i32,
                y as i32,
                (58.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_MEDIUM as i32,
                false,
                pal.proxy,
                pal.text_shadow,
            );
            brush.draw(
                canvas,
                &val,
                (pad + 58.0 * s) as i32,
                y as i32,
                (inner_w - 58.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_SEMIBOLD as i32,
                true,
                pal.text,
                pal.text_shadow,
            );
        }
    }
}

unsafe fn paint_card(
    canvas: &mut Canvas,
    brush: &TextBrush,
    d: &OverlayData,
    pal: &Palette,
    w: i32,
    _h: i32,
    s: f32,
) {
    let pad = 13.0 * s;
    let inner_w = w as f32 - pad * 2.0;
    let mut y = 10.0 * s;

    // Header row
    let mut hx = pad;
    if d.show_tun {
        let cw = paint_tun_chip(canvas, brush, d, pal, hx, y + 2.0 * s, s);
        hx += cw + 6.0 * s;
    } else {
        canvas.fill_circle(hx + 4.0 * s, y + 10.5 * s, 3.0 * s, pal.up);
        hx += 11.0 * s;
        brush.draw(
            canvas,
            "FlClash",
            hx as i32,
            y as i32,
            (54.0 * s) as i32,
            (20.0 * s) as i32,
            (11.5 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        hx += 52.0 * s;
    }

    let status_w = 56.0 * s;
    if d.show_node {
        let node = if d.node_name.is_empty() {
            if d.zh { "直连/未选" } else { "Direct" }
        } else {
            &d.node_name
        };
        let avail = (w as f32 - pad - status_w - hx).max(30.0);
        brush.draw(
            canvas,
            node,
            hx as i32,
            y as i32,
            avail as i32,
            (20.0 * s) as i32,
            (11.0 * s) as i32,
            FW_NORMAL as i32,
            false,
            pal.muted,
            pal.text_shadow,
        );
    }

    let status = if d.locked {
        if d.zh { "🔒 已锁定" } else { "🔒 Locked" }
    } else if d.zh {
        "实时监测"
    } else {
        "Live"
    };
    brush.draw(
        canvas,
        status,
        (w as f32 - pad - status_w) as i32,
        y as i32,
        status_w as i32,
        (20.0 * s) as i32,
        (10.5 * s) as i32,
        FW_NORMAL as i32,
        true,
        pal.muted,
        pal.text_shadow,
    );
    y += 22.0 * s;

    if d.show_speed {
        y += 8.0 * s;
        let gap = 7.0 * s;
        let cw = (inner_w - gap) * 0.5;
        let ch = 48.0 * s;
        let r = 9.0 * s;
        canvas.fill_rounded_rect_grad(
            pad,
            y,
            pad + cw,
            y + ch,
            r,
            pal.chip_bg,
            pal.chip_bg,
            Some(pal.chip_border),
        );
        canvas.fill_rounded_rect_grad(
            pad + cw + gap,
            y,
            pad + inner_w,
            y + ch,
            r,
            pal.chip_bg,
            pal.chip_bg,
            Some(pal.chip_border),
        );

        let dn_lbl = if d.zh { "↓ 下载速度" } else { "↓ Download" };
        let up_lbl = if d.zh { "↑ 上传速度" } else { "↑ Upload" };
        brush.draw(
            canvas,
            dn_lbl,
            (pad + 8.0 * s) as i32,
            (y + 6.0 * s) as i32,
            (cw - 14.0 * s) as i32,
            (14.0 * s) as i32,
            (10.5 * s) as i32,
            FW_MEDIUM as i32,
            false,
            pal.down,
            pal.text_shadow,
        );
        brush.draw(
            canvas,
            up_lbl,
            (pad + cw + gap + 8.0 * s) as i32,
            (y + 6.0 * s) as i32,
            (cw - 14.0 * s) as i32,
            (14.0 * s) as i32,
            (10.5 * s) as i32,
            FW_MEDIUM as i32,
            false,
            pal.up,
            pal.text_shadow,
        );

        brush.draw(
            canvas,
            &fmt_str(d.speed_down, "/s"),
            (pad + 8.0 * s) as i32,
            (y + 21.0 * s) as i32,
            (cw - 14.0 * s) as i32,
            (22.0 * s) as i32,
            (14.5 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        brush.draw(
            canvas,
            &fmt_str(d.speed_up, "/s"),
            (pad + cw + gap + 8.0 * s) as i32,
            (y + 21.0 * s) as i32,
            (cw - 14.0 * s) as i32,
            (22.0 * s) as i32,
            (14.5 * s) as i32,
            FW_SEMIBOLD as i32,
            false,
            pal.text,
            pal.text_shadow,
        );
        y += ch;
    }

    if d.show_sparkline {
        y += 8.0 * s;
        let ch = 44.0 * s;
        canvas.fill_rounded_rect_grad(
            pad,
            y,
            pad + inner_w,
            y + ch,
            9.0 * s,
            pal.chip_bg,
            pal.chip_bg,
            Some(pal.chip_border),
        );
        let lbl = if d.zh { "实时流量波形" } else { "Traffic Wave" };
        brush.draw(
            canvas,
            lbl,
            (pad + 8.0 * s) as i32,
            (y + 4.0 * s) as i32,
            (96.0 * s) as i32,
            (13.0 * s) as i32,
            (10.0 * s) as i32,
            FW_NORMAL as i32,
            false,
            pal.muted,
            pal.text_shadow,
        );
        brush.draw(
            canvas,
            "1s",
            (pad + inner_w - 36.0 * s) as i32,
            (y + 4.0 * s) as i32,
            (28.0 * s) as i32,
            (13.0 * s) as i32,
            (10.0 * s) as i32,
            FW_NORMAL as i32,
            true,
            pal.muted,
            pal.text_shadow,
        );
        canvas.draw_sparkline(
            pad + 8.0 * s,
            y + 18.0 * s,
            inner_w - 16.0 * s,
            21.0 * s,
            &d.history_down,
            &d.history_up,
            pal.down,
            pal.up,
            s,
        );
        y += ch;
    }

    if d.show_total || d.show_proxy_total {
        y += 5.0 * s;
        canvas.draw_hline(
            pad as i32,
            (w as f32 - pad) as i32,
            y.round() as i32,
            pal.divider,
        );
        y += 4.0 * s;

        if d.show_total {
            let lbl = if d.zh { "总上下行" } else { "Total" };
            let val = format!(
                "↓ {} · ↑ {}",
                fmt_str(d.total_down, ""),
                fmt_str(d.total_up, "")
            );
            brush.draw(
                canvas,
                lbl,
                pad as i32,
                y as i32,
                (64.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_NORMAL as i32,
                false,
                pal.muted,
                pal.text_shadow,
            );
            brush.draw(
                canvas,
                &val,
                (pad + 64.0 * s) as i32,
                y as i32,
                (inner_w - 64.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_NORMAL as i32,
                true,
                pal.text,
                pal.text_shadow,
            );
            y += 18.0 * s;
        }
        if d.show_proxy_total {
            let lbl = if d.zh {
                "代理累计 (非直连)"
            } else {
                "Proxy Total"
            };
            let val = fmt_str(d.proxy_up.saturating_add(d.proxy_down), "");
            brush.draw(
                canvas,
                lbl,
                pad as i32,
                y as i32,
                (118.0 * s) as i32,
                (17.0 * s) as i32,
                (11.0 * s) as i32,
                FW_MEDIUM as i32,
                false,
                pal.proxy,
                pal.text_shadow,
            );
            brush.draw(
                canvas,
                &val,
                (pad + 118.0 * s) as i32,
                y as i32,
                (inner_w - 118.0 * s) as i32,
                (17.0 * s) as i32,
                (11.5 * s) as i32,
                FW_SEMIBOLD as i32,
                true,
                pal.text,
                pal.text_shadow,
            );
        }
    }
}

unsafe fn create_dib_from_canvas(screen_dc: HDC, canvas: &Canvas) -> Option<(HDC, HBITMAP)> {
    let mem_dc = CreateCompatibleDC(screen_dc);
    if mem_dc.is_null() {
        return None;
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: canvas.width,
            biHeight: -canvas.height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        },
        bmiColors: [std::mem::zeroed()],
    };
    let mut bits: *mut c_void = null_mut();
    let bitmap = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bitmap.is_null() || bits.is_null() {
        DeleteDC(mem_dc);
        return None;
    }
    std::ptr::copy_nonoverlapping(canvas.pixels.as_ptr(), bits as *mut u32, canvas.pixels.len());
    SelectObject(mem_dc, bitmap as HGDIOBJ);
    Some((mem_dc, bitmap))
}

unsafe fn blit_canvas_to_dc(hdc: HDC, canvas: &Canvas) {
    let Some((mem_dc, bitmap)) = create_dib_from_canvas(hdc, canvas) else {
        return;
    };
    BitBlt(hdc, 0, 0, canvas.width, canvas.height, mem_dc, 0, 0, SRCCOPY);
    DeleteObject(bitmap as HGDIOBJ);
    DeleteDC(mem_dc);
}

unsafe fn present_layered(hwnd: HWND, d: &OverlayData, w: i32, h: i32, s: f32) {
    let canvas = render_overlay(d, w, h, s, false, true);
    let screen_dc = GetDC(null_mut());
    let Some((mem_dc, bitmap)) = create_dib_from_canvas(screen_dc, &canvas) else {
        ReleaseDC(null_mut(), screen_dc);
        return;
    };
    let size = SIZE { cx: w, cy: h };
    let src_pt = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        hwnd,
        screen_dc,
        null(),
        &size,
        mem_dc,
        &src_pt,
        0,
        &blend,
        ULW_ALPHA,
    );
    DeleteObject(bitmap as HGDIOBJ);
    DeleteDC(mem_dc);
    ReleaseDC(null_mut(), screen_dc);
}
