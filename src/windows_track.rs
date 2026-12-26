use crate::model::{PinItem, PinKind, RectPx};
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{
    IShellItem2, IShellLinkW, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
    SHCreateItemFromParsingName, SHQueryUserNotificationState, SLGP_RAWPATH, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SW_RESTORE,
    SetForegroundWindow, ShowWindow, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
    WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, Interface, PCWSTR, PWSTR};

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

// PKEY_Link_TargetParsingPath {B9B4B3FC-2B51-4A42-B5D8-324146AFBF25}, 2
const PKEY_LINK_TARGET_PARSING_PATH: windows::Win32::Foundation::PROPERTYKEY =
    windows::Win32::Foundation::PROPERTYKEY {
        fmtid: windows::core::GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afbf25),
        pid: 2,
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
    let aumid = query_window_aumid(hwnd)
        .or_else(|| query_process_aumid(pid))
        .unwrap_or_default();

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

/// Falls back to querying the process token's AUMID when a window does not set
/// `PKEY_AppUserModel_ID` on its own `IPropertyStore` (common for packaged/MSIX apps
/// launched from Windows Search or Start rather than the dock).
fn query_process_aumid(pid: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut len = 0u32;
    let res = unsafe { GetApplicationUserModelId(handle, &mut len, None) };
    // ERROR_INSUFFICIENT_BUFFER (122) tells us the required buffer size.
    if res.0 != 122 || len == 0 || len > 512 {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(handle);
        }
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    let ok = unsafe { GetApplicationUserModelId(handle, &mut len, Some(PWSTR(buf.as_mut_ptr()))) };
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(handle);
    }
    if ok.is_err() {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len.saturating_sub(1) as usize]);
    if s.is_empty() { None } else { Some(s) }
}

#[derive(Clone, Debug, Default)]
struct ResolvedTarget {
    exe_path: String,
    args: String,
}

/// Process-lifetime cache for resolved `.lnk` shortcuts and `shell:AppsFolder\<aumid>`
/// targets so `window_matches_pin` avoids repeating COM shell lookups on every window event.
fn resolved_target_cache() -> &'static Mutex<HashMap<String, Option<ResolvedTarget>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<ResolvedTarget>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Resolves a `.lnk` shortcut's target executable and arguments (cached) so pins created
/// from Start Menu or Desktop shortcuts match running windows launched from Windows Search.
fn resolve_lnk_cached(lnk_path: &str) -> Option<ResolvedTarget> {
    let key = format!("lnk:{}", normalize_path(lnk_path));
    if let Ok(guard) = resolved_target_cache().lock()
        && let Some(cached) = guard.get(&key)
    {
        return cached.clone();
    }
    let res = resolve_lnk_uncached(lnk_path);
    if let Ok(mut guard) = resolved_target_cache().lock() {
        guard.insert(key, res.clone());
    }
    res
}

fn resolve_lnk_uncached(lnk_path: &str) -> Option<ResolvedTarget> {
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let persist: IPersistFile = link.cast().ok()?;
    let wide = crate::shell::to_wide(lnk_path);
    unsafe { persist.Load(PCWSTR(wide.as_ptr()), STGM_READ) }.ok()?;
    let mut path_buf = [0u16; 1024];
    let _ = unsafe {
        link.GetPath(
            &mut path_buf,
            std::ptr::null_mut(),
            SLGP_RAWPATH.0 as u32,
        )
    };
    let path_len = path_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(path_buf.len());
    let exe_path = String::from_utf16_lossy(&path_buf[..path_len]);
    let mut args_buf = [0u16; 1024];
    let _ = unsafe { link.GetArguments(&mut args_buf) };
    let args_len = args_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(args_buf.len());
    let args = String::from_utf16_lossy(&args_buf[..args_len]);
    if exe_path.is_empty() && args.is_empty() {
        None
    } else {
        Some(ResolvedTarget { exe_path, args })
    }
}

/// Resolves `shell:AppsFolder\<aumid>` to its underlying target executable path (cached)
/// so packaged/Start-menu pins can match Win32 child windows by executable path.
fn resolve_apps_folder_cached(aumid: &str) -> Option<ResolvedTarget> {
    let key = format!("aumid:{}", aumid.to_ascii_lowercase());
    if let Ok(guard) = resolved_target_cache().lock()
        && let Some(cached) = guard.get(&key)
    {
        return cached.clone();
    }
    let res = resolve_apps_folder_uncached(aumid);
    if let Ok(mut guard) = resolved_target_cache().lock() {
        guard.insert(key, res.clone());
    }
    res
}

fn resolve_apps_folder_uncached(aumid: &str) -> Option<ResolvedTarget> {
    let parsing = format!("shell:AppsFolder\\{aumid}");
    let wide = crate::shell::to_wide(&parsing);
    let item: IShellItem2 =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }.ok()?;
    let pw = unsafe { item.GetString(&PKEY_LINK_TARGET_PARSING_PATH) }.ok()?;
    let mut len = 0usize;
    unsafe {
        while *pw.0.add(len) != 0 {
            len += 1;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(pw.0, len));
        windows::Win32::System::Com::CoTaskMemFree(Some(pw.0 as *const _));
        if s.is_empty() {
            None
        } else {
            Some(ResolvedTarget {
                exe_path: s,
                args: String::new(),
            })
        }
    }
}

/// Extracts `<App.exe>` from Squirrel/Electron launcher arguments (`Update.exe --processStart <App.exe>`)
/// so pins pointing to `Update.exe` still show a running dot for the actual spawned app.
fn extract_squirrel_process_start(args: &str) -> Option<&str> {
    let marker = "--processstart";
    let lower = args.to_ascii_lowercase();
    let pos = lower.find(marker)?;
    let rest = args[pos + marker.len()..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let token = if let Some(stripped) = rest.strip_prefix('"') {
        stripped.split('"').next()?
    } else {
        rest.split_whitespace().next()?
    };
    if token.is_empty() { None } else { Some(token) }
}

/// Matches a running window against an executable target path, including Windows 11
/// execution-alias/redirect stubs, Squirrel `Update.exe` launchers, and UWP stub hosts.
fn exe_matches_target(win: &TrackedWindow, exe_target: &str, args: &str) -> bool {
    if !win.exe_path.is_empty() && normalize_path(&win.exe_path) == normalize_path(exe_target) {
        return true;
    }
    // Handle Windows 11 redirect stubs (e.g. System32\notepad.exe -> WindowsApps\...\Notepad.exe)
    // by matching the executable filename (still strictly exe-only, never window titles).
    if let (Some(pin_name), Some(win_name)) = (
        Path::new(exe_target).file_name().and_then(|s| s.to_str()),
        Path::new(&win.exe_path)
            .file_name()
            .and_then(|s| s.to_str()),
    ) {
        if pin_name.eq_ignore_ascii_case(win_name) {
            return true;
        }
        // Squirrel/Electron launchers use Update.exe --processStart <App.exe>
        if pin_name.eq_ignore_ascii_case("update.exe")
            && let Some(real_exe) = extract_squirrel_process_start(args)
            && let Some(real_name) = Path::new(real_exe).file_name().and_then(|s| s.to_str())
            && real_name.eq_ignore_ascii_case(win_name)
        {
            return true;
        }
    }
    // Handle UWP stub launchers (e.g. calc.exe -> ApplicationFrameHost hosting WindowsCalculator AUMID).
    let pin_stem = Path::new(exe_target)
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

/// Returns true if `window` matches `pin` by AUMID first, then by resolved executable path.
/// Ordinary documents/folders are NOT marked as running just because their handler is open.
pub fn window_matches_pin(win: &TrackedWindow, pin: &PinItem) -> bool {
    match pin.kind {
        PinKind::Separator => false,
        PinKind::PackagedApp => {
            if pin.aumid.is_empty() {
                return false;
            }
            if !win.aumid.is_empty() && win.aumid.eq_ignore_ascii_case(&pin.aumid) {
                return true;
            }
            if win.exe_path.is_empty() {
                return false;
            }
            // Win32 AppsFolder AUMIDs often end with `\...\app.exe`
            if pin.aumid.to_ascii_lowercase().ends_with(".exe")
                && let (Some(pin_name), Some(win_name)) = (
                    Path::new(&pin.aumid).file_name().and_then(|s| s.to_str()),
                    Path::new(&win.exe_path)
                        .file_name()
                        .and_then(|s| s.to_str()),
                )
                && pin_name.eq_ignore_ascii_case(win_name)
            {
                return true;
            }
            // Store/MSIX AUMIDs: `<PackageName>_<hash>!<AppId>` -> `WindowsApps\<PackageName>_...\...`
            if let Some((pkg_family, _)) = pin.aumid.split_once('!') {
                let pkg_name = pkg_family
                    .split_once('_')
                    .map_or(pkg_family, |(name, _)| name);
                let win_lower = win.exe_path.to_ascii_lowercase();
                if !pkg_name.is_empty()
                    && win_lower.contains("\\windowsapps\\")
                    && win_lower.contains(&pkg_name.to_ascii_lowercase())
                {
                    return true;
                }
            }
            // Simple Win32 AUMIDs like `Chrome` or `MSEdge` matching `<stem>.exe`
            if !pin.aumid.contains('\\')
                && !pin.aumid.contains('!')
                && let Some(win_stem) = Path::new(&win.exe_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                && pin.aumid.eq_ignore_ascii_case(win_stem)
            {
                return true;
            }
            // Resolve `shell:AppsFolder\<aumid>` target path if available.
            if let Some(resolved) = resolve_apps_folder_cached(&pin.aumid)
                && !resolved.exe_path.is_empty()
                && exe_matches_target(win, &resolved.exe_path, &resolved.args)
            {
                return true;
            }
            false
        }
        PinKind::Path => {
            if !pin.aumid.is_empty()
                && !win.aumid.is_empty()
                && win.aumid.eq_ignore_ascii_case(&pin.aumid)
            {
                return true;
            }
            if win.exe_path.is_empty() && win.aumid.is_empty() {
                return false;
            }
            let ext = Path::new(&pin.target)
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            match ext.as_deref() {
                Some("exe") => exe_matches_target(win, &pin.target, &pin.args),
                Some("lnk") => {
                    if let Some(resolved) = resolve_lnk_cached(&pin.target)
                        && Path::new(&resolved.exe_path)
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
                    {
                        let args = if pin.args.is_empty() {
                            &resolved.args
                        } else {
                            &pin.args
                        };
                        return exe_matches_target(win, &resolved.exe_path, args);
                    }
                    false
                }
                _ => false,
            }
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

/// Detects fullscreen apps (including borderless games/video) using foreground state AND
/// all visible non-minimized user windows so clicking the taskbar, WiFi/battery/clock flyouts,
/// Search, or opening another app from Search never reveals the dock while something is fullscreen.
pub fn is_any_fullscreen(tracked_windows: &[TrackedWindow]) -> Option<bool> {
    if tracked_windows.iter().any(|w| {
        !w.minimized
            && !is_shell_overlay_class(&get_class_name(w.hwnd))
            && is_hwnd_covering_monitor(w.hwnd)
    }) {
        return Some(true);
    }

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

        // Squirrel launcher matching: Update.exe --processStart Discord.exe -> Discord.exe
        let mut discord_pin = PinItem::new_path(
            "Discord",
            "C:\\Users\\Me\\AppData\\Local\\Discord\\Update.exe",
        );
        discord_pin.args = "--processStart Discord.exe".into();
        let discord_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 5,
            title: "Discord".into(),
            exe_path: "C:\\Users\\Me\\AppData\\Local\\Discord\\app-1.0\\Discord.exe".into(),
            aumid: String::new(),
            rect: RectPx::default(),
            minimized: false,
        };
        assert!(window_matches_pin(&discord_win, &discord_pin));

        // Store/MSIX PackagedApp matching via WindowsApps path when window AUMID is empty
        let msix_pin = PinItem::new_packaged_app(
            "Notepad",
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
        );
        assert!(window_matches_pin(&store_np_win, &msix_pin));

        // Win32 AppsFolder AUMID ending in .exe or stem
        let chrome_pin = PinItem::new_packaged_app("Chrome", "Chrome");
        let chrome_win = TrackedWindow {
            hwnd: HWND::default(),
            pid: 6,
            title: "New Tab - Google Chrome".into(),
            exe_path: "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe".into(),
            aumid: String::new(),
            rect: RectPx::default(),
            minimized: false,
        };
        assert!(window_matches_pin(&chrome_win, &chrome_pin));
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
