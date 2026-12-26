use crate::model::{PinItem, PinKind, RectPx};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SW_RESTORE,
    SetForegroundWindow, ShowWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

const EVENT_SYSTEM_FOREGROUND: u32 = 0x0003;
const EVENT_SYSTEM_MOVESIZEEND: u32 = 0x000B;
const EVENT_SYSTEM_MINIMIZESTART: u32 = 0x0016;
const EVENT_SYSTEM_MINIMIZEEND: u32 = 0x0017;
const EVENT_OBJECT_HIDE: u32 = 0x8003;
const EVENT_OBJECT_LOCATIONCHANGE: u32 = 0x800B;
const EVENT_OBJECT_DESTROY: u32 = 0x8001;

// PKEY_AppUserModel_ID {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, 5
const PKEY_AUMID: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };

static NOTIFY_HWND: AtomicUsize = AtomicUsize::new(0);
static NOTIFY_MSG: AtomicU32 = AtomicU32::new(0);

#[derive(Debug, Clone)]
pub struct TrackedWindow {
    pub hwnd: HWND,
    #[allow(dead_code)]
    pub pid: u32,
    pub title: String,
    pub exe_path: String,
    pub aumid: String,
    pub rect: RectPx,
    pub minimized: bool,
}

pub struct WinEventTracker {
    hooks: Vec<HWINEVENTHOOK>,
}

impl WinEventTracker {
    pub fn start(notify_hwnd: HWND, notify_msg: u32) -> Self {
        NOTIFY_HWND.store(notify_hwnd.0 as usize, Ordering::Release);
        NOTIFY_MSG.store(notify_msg, Ordering::Release);

        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        ];

        let mut hooks = Vec::new();
        for (min, max) in ranges {
            let h = unsafe { SetWinEventHook(min, max, None, Some(win_event_proc), 0, 0, flags) };
            if !h.0.is_null() {
                hooks.push(h);
            }
        }
        Self { hooks }
    }
}

impl Drop for WinEventTracker {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
    }
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Only care about top-level window events (OBJID_WINDOW == 0).
    if id_object != 0 {
        return;
    }
    let hw = NOTIFY_HWND.load(Ordering::Acquire);
    let msg = NOTIFY_MSG.load(Ordering::Acquire);
    if hw != 0 && msg != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hw as *mut _)), msg, WPARAM(0), LPARAM(0));
        }
    }
}

/// Enumerates all eligible, non-cloaked, top-level user windows (excluding our own PID).
pub fn enumerate_user_windows() -> Vec<TrackedWindow> {
    struct Ctx {
        own_pid: u32,
        out: Vec<TrackedWindow>,
    }
    let mut ctx = Ctx {
        own_pid: std::process::id(),
        out: Vec::new(),
    };

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut Ctx) };
        if let Some(tw) = inspect_window(hwnd, ctx.own_pid) {
            ctx.out.push(tw);
        }
        BOOL(1)
    }

    unsafe {
        let _ = EnumWindows(Some(enum_cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.out
}

fn inspect_window(hwnd: HWND, own_pid: u32) -> Option<TrackedWindow> {
    if unsafe { !IsWindowVisible(hwnd).as_bool() } {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 || pid == own_pid {
        return None;
    }
    // Skip owned windows and tool windows (hidden helpers, tooltips, palettes).
    let owner = unsafe { GetWindow(hwnd, windows::Win32::UI::WindowsAndMessaging::GW_OWNER) };
    if owner.is_ok_and(|o| !o.0.is_null()) {
        return None;
    }
    let ex = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex & WS_EX_TOOLWINDOW.0) != 0 {
        return None;
    }
    // Skip DWM-cloaked windows (suspended UWP apps, other virtual desktops).
    let mut cloaked: u32 = 0;
    let _ = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut _ as *mut c_void,
            size_of::<u32>() as u32,
        )
    };
    if cloaked != 0 {
        return None;
    }

    // Skip desktop shell classes.
    let class = get_class_name(hwnd);
    if matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return None;
    }

    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return None;
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) };
    let title = String::from_utf16_lossy(&buf[..got as usize]);

    let mut rc = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd, &mut rc) };
    let minimized = unsafe { IsIconic(hwnd).as_bool() };
    let exe_path = query_process_path(pid).unwrap_or_default();
    let aumid = query_window_aumid(hwnd).unwrap_or_default();

    Some(TrackedWindow {
        hwnd,
        pid,
        title,
        exe_path,
        aumid,
        rect: RectPx {
            left: rc.left,
            top: rc.top,
            right: rc.right,
            bottom: rc.bottom,
        },
        minimized,
    })
}

fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn query_process_path(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
    };
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(handle);
    }
    ok.ok()?;
    Some(String::from_utf16_lossy(&buf[..size as usize]))
}

fn query_window_aumid(hwnd: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(hwnd) }.ok()?;
    let pv = unsafe { store.GetValue(&PKEY_AUMID) }.ok()?;
    let s = pv.to_string();
    if s.is_empty() { None } else { Some(s) }
}

/// Returns true if `window` matches `pin` by AUMID first, then by resolved executable path.
/// Ordinary documents/folders are NOT marked as running just because their handler is open.
pub fn window_matches_pin(win: &TrackedWindow, pin: &PinItem) -> bool {
    match pin.kind {
        PinKind::Separator => false,
        PinKind::PackagedApp => {
            !pin.aumid.is_empty()
                && !win.aumid.is_empty()
                && win.aumid.eq_ignore_ascii_case(&pin.aumid)
        }
        PinKind::Path => {
            let ext = Path::new(&pin.target)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            // Only direct executables match running windows (never documents/folders).
            if ext.as_deref() != Some("exe") {
                return false;
            }
            if !pin.aumid.is_empty()
                && !win.aumid.is_empty()
                && win.aumid.eq_ignore_ascii_case(&pin.aumid)
            {
                return true;
            }
            if win.exe_path.is_empty() && win.aumid.is_empty() {
                return false;
            }
            if !win.exe_path.is_empty()
                && normalize_path(&win.exe_path) == normalize_path(&pin.target)
            {
                return true;
            }
            // Handle Windows 11 redirect stubs (e.g. System32\notepad.exe -> WindowsApps\...\Notepad.exe)
            // by matching the executable filename (still strictly exe-only, never window titles).
            if let (Some(pin_name), Some(win_name)) = (
                Path::new(&pin.target).file_name().and_then(|s| s.to_str()),
                Path::new(&win.exe_path)
                    .file_name()
                    .and_then(|s| s.to_str()),
            ) && pin_name.eq_ignore_ascii_case(win_name)
            {
                return true;
            }
            // Handle UWP stub launchers (e.g. calc.exe -> ApplicationFrameHost hosting WindowsCalculator AUMID).
            let pin_stem = Path::new(&pin.target)
                .file_stem()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            if pin_stem == "calc" && win.aumid.to_ascii_lowercase().contains("windowscalculator") {
                return true;
            }
            if pin_stem == "notepad" && win.aumid.to_ascii_lowercase().contains("windowsnotepad") {
                return true;
            }
            false
        }
    }
}

fn normalize_path(p: &str) -> String {
    p.trim().replace('/', "\\").to_ascii_lowercase()
}

/// Activates or restores a window, leaving an already-foreground window untouched.
pub fn focus_window(hwnd: HWND) {
    let fg = unsafe { GetForegroundWindow() };
    let root = unsafe { GetAncestor(hwnd, windows::Win32::UI::WindowsAndMessaging::GA_ROOT) };
    if fg == hwnd || fg == root {
        return;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Pure overlap helper for Dodge visibility mode.
pub fn rects_overlap(a: RectPx, b: RectPx) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

/// Returns true if any non-minimized eligible window overlaps `dock_rect`.
pub fn any_window_overlaps(windows: &[TrackedWindow], dock_rect: RectPx) -> bool {
    windows
        .iter()
        .any(|w| !w.minimized && rects_overlap(w.rect, dock_rect))
}

/// Pure helper distinguishing true fullscreen from a maximized window (which fits work area).
pub fn is_rect_fullscreen(win_rect: RectPx, monitor_rect: RectPx) -> bool {
    win_rect.left <= monitor_rect.left
        && win_rect.top <= monitor_rect.top
        && win_rect.right >= monitor_rect.right
        && win_rect.bottom >= monitor_rect.bottom
}

/// Desktop and taskbar classes: NEVER fullscreen (returning `Some(false)` restores the dock
/// immediately after 3-finger swipe down / Win+D / minimizing or closing a fullscreen app).
pub fn is_desktop_or_taskbar_class(class: &str) -> bool {
    matches!(
        class,
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

/// Transient shell overlays (Alt+Tab, Task View, Start Menu): preserve prior fullscreen state.
pub fn is_shell_overlay_class(class: &str) -> bool {
    matches!(
        class,
        "XamlExplorerHostIslandWindow"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
            | "Windows.UI.Core.CoreWindow"
            | "TaskListThumbnailWnd"
    )
}

/// Detects fullscreen foreground apps (including borderless games/video) using BOTH
/// `SHQueryUserNotificationState` and monitor-bounds comparison (never confusing maximized).
/// - Returns `Some(false)` on desktop/taskbar so 3-finger swipe / Win+D restores the dock.
/// - Returns `None` on transient shell overlays (Alt+Tab / Task View) to preserve prior state.
pub fn is_foreground_fullscreen() -> Option<bool> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return Some(false);
    }
    let cls = get_class_name(fg);
    if is_desktop_or_taskbar_class(&cls) {
        return Some(false);
    }
    if is_shell_overlay_class(&cls) {
        return None;
    }
    if let Ok(state) = unsafe { SHQueryUserNotificationState() }
        && (state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_BUSY)
        && is_hwnd_covering_monitor(fg)
    {
        return Some(true);
    }
    Some(is_hwnd_covering_monitor(fg))
}

fn is_hwnd_covering_monitor(hwnd: HWND) -> bool {
    if unsafe { IsIconic(hwnd).as_bool() } {
        return false;
    }
    let mut wrc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wrc) }.is_err() {
        return false;
    }
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { !GetMonitorInfoW(mon, &mut mi).as_bool() } {
        return false;
    }
    let win_r = RectPx {
        left: wrc.left,
        top: wrc.top,
        right: wrc.right,
        bottom: wrc.bottom,
    };
    let mon_r = RectPx {
        left: mi.rcMonitor.left,
        top: mi.rcMonitor.top,
        right: mi.rcMonitor.right,
        bottom: mi.rcMonitor.bottom,
    };
    is_rect_fullscreen(win_r, mon_r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_exe_and_aumid_but_not_documents() {
        let exe_pin = PinItem::new_path("Notepad", "C:\\Windows\\System32\\notepad.exe");
        let doc_pin = PinItem::new_path("Notes", "C:\\Users\\Me\\notes.txt");
        let app_pin =
            PinItem::new_packaged_app("Calc", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");

        let np_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 1,
            title: "Untitled - Notepad".into(),
            exe_path: "c:\\windows\\system32\\notepad.exe".into(),
            aumid: String::new(),
            rect: RectPx::default(),
            minimized: false,
        };
        let calc_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 2,
            title: "Calculator".into(),
            exe_path: "C:\\Program Files\\WindowsApps\\calc.exe".into(),
            aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
            rect: RectPx::default(),
            minimized: false,
        };

        assert!(window_matches_pin(&np_win, &exe_pin));
        assert!(!window_matches_pin(&np_win, &doc_pin));
        assert!(window_matches_pin(&calc_win, &app_pin));
        assert!(!window_matches_pin(&calc_win, &exe_pin));

        // Win11 redirect stub matching: System32\calc.exe -> ApplicationFrameHost w/ WindowsCalculator AUMID
        let calc_stub = PinItem::new_path("Calculator", "C:\\Windows\\System32\\calc.exe");
        let uwp_calc_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 3,
            title: "Calculator".into(),
            exe_path: "C:\\Windows\\System32\\ApplicationFrameHost.exe".into(),
            aumid: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into(),
            rect: RectPx::default(),
            minimized: false,
        };
        assert!(window_matches_pin(&uwp_calc_win, &calc_stub));

        // Win11 redirect stub matching: System32\notepad.exe -> WindowsApps\...\Notepad.exe
        let store_np_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 4,
            title: "Untitled - Notepad".into(),
            exe_path:
                "C:\\Program Files\\WindowsApps\\Microsoft.WindowsNotepad_11\\Notepad\\Notepad.exe"
                    .into(),
            aumid: String::new(),
            rect: RectPx::default(),
            minimized: false,
        };
        assert!(window_matches_pin(&store_np_win, &exe_pin));
    }

    #[test]
    fn fullscreen_distinguishes_maximized_from_fullscreen() {
        let mon = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let maximized = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let fullscreen = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert!(!is_rect_fullscreen(maximized, mon));
        assert!(is_rect_fullscreen(fullscreen, mon));
    }

    #[test]
    fn shell_overlays_excluded_from_fullscreen() {
        assert!(is_shell_overlay_class("XamlExplorerHostIslandWindow"));
        assert!(is_shell_overlay_class("MultitaskingViewFrame"));
        assert!(!is_shell_overlay_class("Shell_TrayWnd"));
        assert!(is_desktop_or_taskbar_class("Shell_TrayWnd"));
        assert!(is_desktop_or_taskbar_class("Progman"));
        assert!(is_desktop_or_taskbar_class("WorkerW"));
        assert!(!is_desktop_or_taskbar_class("Notepad"));
        assert!(!is_shell_overlay_class("Notepad"));
    }

    #[test]
    fn dodge_overlap_ignores_minimized_windows() {
        let dock = RectPx {
            left: 700,
            top: 960,
            right: 1200,
            bottom: 1026,
        };
        let min_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 1,
            title: "App".into(),
            exe_path: String::new(),
            aumid: String::new(),
            rect: RectPx {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1032,
            },
            minimized: true,
        };
        let over_win = TrackedWindow {
            minimized: false,
            ..min_win.clone()
        };
        assert!(!any_window_overlaps(&[min_win], dock));
        assert!(any_window_overlaps(&[over_win], dock));
    }
}
