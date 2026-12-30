use crate::StartupFlags;
use crate::cache;
use crate::config::{self, Settings};
use crate::drag_drop::{DropEvent, DropPayloadKind, DropTargetKind, OleDropTarget};
use crate::effects::EffectsState;
use crate::hotkey::{GlobalHotkey, HOTKEY_ID_TOGGLE};
use crate::model::{
    DockEdge, DockLayout, DockMetrics, PinItem, VisibilityMode, benchmark_fixture_pins,
    compute_layout, insertion_index_for_point, is_center_drop_zone, reorder_dest_index,
};
use crate::pacer::FramePacer;
use crate::raw_input;
use crate::render::BgraImage;
use crate::settings_ui::{SettingsCommand, SettingsWindow};
use crate::shell::{self, to_wide};
use crate::tooltip::TooltipWindow;
use crate::tray::{
    CMD_ADD_ITEM, CMD_ADD_SEPARATOR, CMD_AUTO_HIDE_TOGGLE, CMD_COMPARE_SINGLE_LAYER,
    CMD_EDGE_BOTTOM, CMD_EDGE_LEFT, CMD_EDGE_RIGHT, CMD_EDGE_TOP, CMD_EXIT, CMD_LOCK_ITEMS,
    CMD_SETTINGS, CMD_SHOW_HIDE, PIN_CMD_EDIT, PIN_CMD_LAUNCH_AGAIN, PIN_CMD_OPEN, PIN_CMD_REMOVE,
    PIN_CMD_UNDO, TrayIcon, WM_APP_TRAY,
};
use crate::windows_track::{self, TrackedWindow, WinEventTracker};
use std::mem::size_of;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;
use windows::Win32::Foundation::{
    COLORREF, FILETIME, HINSTANCE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
    HGDIOBJ, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{IDropTarget, RegisterDragDrop, RevokeDragDrop};
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetCursorPos,
    GetWindowLongPtrW, HWND_TOPMOST, IDC_ARROW, KillTimer, LWA_ALPHA, LoadCursorW, MB_ICONWARNING,
    MB_OK, MessageBoxW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SW_HIDE,
    SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
    SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA,
    UpdateLayeredWindow, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CREATE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_HOTKEY, WM_INPUT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    WindowFromPoint,
};
use windows::core::PCWSTR;

const TIMER_REVEAL_DWELL: usize = 1;
const TIMER_TOOLTIP_DELAY: usize = 2;
const TIMER_WIN_COALESCE: usize = 3;
const TIMER_HOVER_LEAVE: usize = 4;
const TIMER_OLE_WATCHDOG: usize = 5;
#[allow(dead_code)]
const TOOLTIP_DELAY_MS: u32 = 420;
const WIN_COALESCE_MS: u32 = 120;
const HOVER_LEAVE_GRACE_MS: u32 = 70;
const OLE_WATCHDOG_MS: u32 = 100;
const MK_LBUTTON_FLAG: usize = 0x0001;

const WM_APP_SETTINGS: u32 = 0x8000 + 20;
const WM_APP_DROP: u32 = 0x8000 + 21;
const WM_APP_ANIM_TICK: u32 = 0x8000 + 22;
const WM_APP_WIN_EVENT: u32 = 0x8000 + 23;

const VISUAL_CLASS: &str = "DDotDock.Visual";
const HIT_CLASS: &str = "DDotDock.HitTarget";
const GAP_DROP_CLASS: &str = "DDotDock.GapDrop";
const OVERFLOW_CLASS: &str = "DDotDock.Overflow";
const DRAG_GHOST_CLASS: &str = "DDotDock.DragGhost";

struct HitContext {
    app: *mut DockApp,
    idx: usize,
}

struct HitWindow {
    hwnd: HWND,
    ctx: *mut HitContext,
    _drop_target: Option<IDropTarget>,
}

struct CachedSurface {
    hdc_mem: HDC,
    hbitmap: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut core::ffi::c_void,
    width: u32,
    height: u32,
}

impl CachedSurface {
    fn new() -> Self {
        Self {
            hdc_mem: HDC::default(),
            hbitmap: HBITMAP::default(),
            old_obj: HGDIOBJ::default(),
            bits: null_mut(),
            width: 0,
            height: 0,
        }
    }

    fn ensure(&mut self, hdc_screen: HDC, w: u32, h: u32) -> bool {
        if self.width == w && self.height == h && !self.bits.is_null() {
            return true;
        }
        self.destroy();
        let hdc_mem = unsafe { CreateCompatibleDC(Some(hdc_screen)) };
        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut core::ffi::c_void = null_mut();
        let Ok(dib) =
            (unsafe { CreateDIBSection(Some(hdc_mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) })
        else {
            let _ = unsafe { DeleteDC(hdc_mem) };
            return false;
        };
        if bits.is_null() {
            let _ = unsafe { DeleteObject(HGDIOBJ(dib.0)) };
            let _ = unsafe { DeleteDC(hdc_mem) };
            return false;
        }
        let old_obj = unsafe { SelectObject(hdc_mem, HGDIOBJ(dib.0)) };
        self.hdc_mem = hdc_mem;
        self.hbitmap = dib;
        self.old_obj = old_obj;
        self.bits = bits;
        self.width = w;
        self.height = h;
        true
    }

    fn destroy(&mut self) {
        if !self.hdc_mem.0.is_null() {
            if !self.old_obj.0.is_null() {
                unsafe {
                    let _ = SelectObject(self.hdc_mem, self.old_obj);
                }
                self.old_obj = HGDIOBJ::default();
            }
            if !self.hbitmap.0.is_null() {
                let _ = unsafe { DeleteObject(HGDIOBJ(self.hbitmap.0)) };
                self.hbitmap = HBITMAP::default();
            }
            let _ = unsafe { DeleteDC(self.hdc_mem) };
            self.hdc_mem = HDC::default();
        }
        self.bits = null_mut();
        self.width = 0;
        self.height = 0;
    }
}

impl Drop for CachedSurface {
    fn drop(&mut self) {
        self.destroy();
    }
}

struct DragReorderState {
    source_idx: usize,
    start_x: i32,
    start_y: i32,
    active: bool,
    /// Current insertion slot (`0..=hit_rects.len()`) when cursor is inside the drop zone;
    /// `None` when dragged far away so the preview bar hides cleanly.
    insert_at: Option<usize>,
}

enum OleDropAction {
    None,
    Insert(usize),
    IconOverride(usize),
    OpenWith(usize),
}

struct RemovedUndo {
    index: usize,
    pin: PinItem,
}

pub struct DockApp {
    hinstance: HINSTANCE,
    visual_hwnd: HWND,
    hit_windows: Vec<HitWindow>,
    overflow_hwnd: HWND,
    gap_drop_hwnd: HWND,
    drag_ghost_hwnd: HWND,
    drag_ghost_size: i32,
    drag_ghost_visible: bool,
    drag_ghost_surface: CachedSurface,
    _gap_drop_target: Option<IDropTarget>,
    gap_drop_visible: bool,
    ole_drag_active: bool,
    ole_payload: DropPayloadKind,
    ole_watchdog_active: bool,
    ole_insert_idx: Option<usize>,
    tray: TrayIcon,
    tooltip: Option<Box<TooltipWindow>>,
    tooltip_timer_active: bool,
    tooltip_pending_idx: Option<usize>,
    hover_leave_timer_active: bool,
    surface: CachedSurface,
    pacer: Option<FramePacer>,
    effects: EffectsState,
    reduced_motion: bool,
    win_tracker: Option<WinEventTracker>,
    win_coalesce_active: bool,
    tracked_windows: Vec<TrackedWindow>,
    pin_running: Vec<bool>,
    fullscreen_suppressed: bool,
    hotkey: Option<GlobalHotkey>,
    settings: Settings,
    read_only_future_schema: bool,
    save_error_notified: std::cell::Cell<bool>,
    icons_raw: Vec<BgraImage>,
    icons_rest: Vec<BgraImage>,
    overflow_img: BgraImage,
    shadow_cache: BgraImage,
    layout: DockLayout,
    dpi: u32,
    visible: bool,
    manual_hide: bool,
    raw_input_active: bool,
    dwell_timer_active: bool,
    single_layer_compare: bool,
    taskbar_created_msg: u32,
    wakeup_msg: u32,
    bench_startup: bool,
    bench_logged: bool,
    last_removed: Option<RemovedUndo>,
    reorder: Option<DragReorderState>,
    settings_win: Option<Box<SettingsWindow>>,
    cmd_tx: Sender<SettingsCommand>,
    cmd_rx: Receiver<SettingsCommand>,
    drop_tx: Sender<DropEvent>,
    drop_rx: Receiver<DropEvent>,
}

impl DockApp {
    pub fn new(wakeup_msg: u32, flags: StartupFlags) -> Result<Box<Self>, String> {
        let hinstance: HINSTANCE = unsafe { GetModuleHandleW(None) }
            .map_err(|e| format!("GetModuleHandleW failed: {e}"))?
            .into();

        let register_class = |wc: &WNDCLASSW, name: &str| -> Result<(), String> {
            let atom = unsafe { RegisterClassW(wc) };
            if atom == 0 {
                let err = unsafe { windows::Win32::Foundation::GetLastError() };
                if err != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS {
                    return Err(format!("RegisterClassW({name}) failed: {err:?}"));
                }
            }
            Ok(())
        };

        let arrow = unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default();
        // Keep wide class-name buffers alive until after RegisterClassW (and CreateWindowExW).
        let visual_class_w = to_wide(VISUAL_CLASS);
        let hit_class_w = to_wide(HIT_CLASS);
        let gap_class_w = to_wide(GAP_DROP_CLASS);
        let ovf_class_w = to_wide(OVERFLOW_CLASS);
        let ghost_class_w = to_wide(DRAG_GHOST_CLASS);

        let wc_visual = WNDCLASSW {
            lpfnWndProc: Some(visual_wnd_proc),
            hInstance: hinstance,
            hCursor: arrow,
            lpszClassName: PCWSTR(visual_class_w.as_ptr()),
            ..Default::default()
        };
        let wc_hit = WNDCLASSW {
            lpfnWndProc: Some(hit_wnd_proc),
            hInstance: hinstance,
            hCursor: arrow,
            lpszClassName: PCWSTR(hit_class_w.as_ptr()),
            ..Default::default()
        };
        let wc_gap = WNDCLASSW {
            lpfnWndProc: Some(gap_drop_wnd_proc),
            hInstance: hinstance,
            hCursor: arrow,
            lpszClassName: PCWSTR(gap_class_w.as_ptr()),
            ..Default::default()
        };
        let wc_ovf = WNDCLASSW {
            lpfnWndProc: Some(overflow_wnd_proc),
            hInstance: hinstance,
            hCursor: arrow,
            lpszClassName: PCWSTR(ovf_class_w.as_ptr()),
            ..Default::default()
        };
        let wc_ghost = WNDCLASSW {
            lpfnWndProc: Some(drag_ghost_wnd_proc),
            hInstance: hinstance,
            hCursor: arrow,
            lpszClassName: PCWSTR(ghost_class_w.as_ptr()),
            ..Default::default()
        };
        register_class(&wc_visual, VISUAL_CLASS)?;
        register_class(&wc_hit, HIT_CLASS)?;
        register_class(&wc_gap, GAP_DROP_CLASS)?;
        register_class(&wc_ovf, OVERFLOW_CLASS)?;
        register_class(&wc_ghost, DRAG_GHOST_CLASS)?;

        let cfg_path = config::settings_path();
        let outcome = config::load_settings_from(&cfg_path);
        let mut settings = outcome.settings;
        let read_only_future_schema = outcome.read_only_future_schema;

        if flags.seed_fixture && !read_only_future_schema && settings.pins.is_empty() {
            settings.pins = benchmark_fixture_pins();
            let _ = config::save_settings_to(&cfg_path, &settings, false);
        }

        let dpi = unsafe { GetDpiForSystem() }.max(96);
        let reduced_motion = shell::reduced_motion_enabled();
        let metrics = DockMetrics {
            edge: settings.edge,
            icon_dip: settings.icon_dip,
            gap_dip: settings.gap_dip,
            edge_margin_dip: settings.edge_margin_dip,
            max_zoom: settings.max_zoom,
            ..Default::default()
        };
        let work_area = shell::primary_work_area();
        let auto_tb = shell::is_auto_hide_taskbar_on_edge(settings.edge);
        let layout = compute_layout(settings.pins.len(), work_area, dpi, metrics, auto_tb);

        let taskbar_created_msg =
            unsafe { RegisterWindowMessageW(PCWSTR(to_wide("TaskbarCreated").as_ptr())) };

        let peak_px = ((layout.icon_px as f32) * metrics.max_zoom).ceil() as i32;
        let icons_raw: Vec<BgraImage> = settings
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| shell::load_pin_icon_cached(p, peak_px, i as u32))
            .collect();
        let icons_rest: Vec<BgraImage> = icons_raw
            .iter()
            .map(|raw| raw.resize_bilinear(layout.icon_px as u32, layout.icon_px as u32))
            .collect();
        let overflow_img = BgraImage::overflow_icon(layout.icon_px as u32);
        let shadow_cache =
            BgraImage::soft_shadow(layout.icon_px as u32, layout.shadow_pad_px as u32);

        // Non-topmost so normal app windows (Discord, browsers, etc.) naturally cover the dock;
        // it sits right above the Desktop wallpaper and reappears when windows move away.
        let ex_visual = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let ex_ghost = ex_visual | WS_EX_TOPMOST;
        let visual_title_w = to_wide("D-Dot Dock");
        let visual_hwnd = unsafe {
            CreateWindowExW(
                ex_visual,
                PCWSTR(visual_class_w.as_ptr()),
                PCWSTR(visual_title_w.as_ptr()),
                WS_POPUP,
                layout.visual_rect.left,
                layout.visual_rect.top,
                layout.visual_rect.width(),
                layout.visual_rect.height(),
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW({VISUAL_CLASS}) failed: {e}"))?;

        let ex_hit = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let gap_drop_hwnd = unsafe {
            CreateWindowExW(
                ex_hit,
                PCWSTR(gap_class_w.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                layout.visual_rect.left,
                layout.visual_rect.top,
                layout.visual_rect.width(),
                layout.visual_rect.height(),
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW({GAP_DROP_CLASS}) failed: {e}"))?;
        let overflow_hwnd = unsafe {
            CreateWindowExW(
                ex_hit,
                PCWSTR(ovf_class_w.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                10,
                10,
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW({OVERFLOW_CLASS}) failed: {e}"))?;
        unsafe {
            let _ = SetLayeredWindowAttributes(gap_drop_hwnd, COLORREF(0), 1, LWA_ALPHA);
            let _ = SetLayeredWindowAttributes(overflow_hwnd, COLORREF(0), 1, LWA_ALPHA);
        }

        let drag_ghost_hwnd = unsafe {
            CreateWindowExW(
                ex_ghost,
                PCWSTR(ghost_class_w.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                layout.icon_px.max(16),
                layout.icon_px.max(16),
                None,
                None,
                Some(hinstance),
                None,
            )
        }
        .map_err(|e| format!("CreateWindowExW({DRAG_GHOST_CLASS}) failed: {e}"))?;

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (drop_tx, drop_rx) = mpsc::channel();

        let gap_dt: IDropTarget = OleDropTarget::new(
            DropTargetKind::GapOverlay,
            drop_tx.clone(),
            visual_hwnd,
            WM_APP_DROP,
        )
        .into();
        let gap_dt_opt = if unsafe { RegisterDragDrop(gap_drop_hwnd, &gap_dt) }.is_ok() {
            Some(gap_dt)
        } else {
            None
        };

        let tray = TrayIcon::new(visual_hwnd);
        let tooltip = TooltipWindow::new(hinstance);
        let pacer = Some(FramePacer::new(visual_hwnd, WM_APP_ANIM_TICK));
        let effects = EffectsState::new(layout.visible_count);
        let win_tracker = Some(WinEventTracker::start(visual_hwnd, WM_APP_WIN_EVENT));
        let mut hotkey = GlobalHotkey::new(visual_hwnd);
        if settings.hotkey_enabled
            && let Err(msg) = hotkey.register(settings.hotkey_mods, settings.hotkey_vk)
        {
            unsafe {
                let _ = MessageBoxW(
                    Some(visual_hwnd),
                    PCWSTR(to_wide(&msg).as_ptr()),
                    PCWSTR(to_wide("D-Dot Dock — Hotkey Conflict").as_ptr()),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }
        let tracked_windows = windows_track::enumerate_user_windows();
        let pin_running: Vec<bool> = settings
            .pins
            .iter()
            .map(|p| {
                tracked_windows
                    .iter()
                    .any(|w| windows_track::window_matches_pin(w, p))
            })
            .collect();

        settings.auto_hide = settings.auto_hide || flags.start_hidden;
        let fullscreen_suppressed =
            windows_track::is_any_fullscreen(&tracked_windows).unwrap_or(false);
        let initial_visible = !flags.start_hidden && !fullscreen_suppressed;

        let mut app = Box::new(Self {
            hinstance,
            visual_hwnd,
            hit_windows: Vec::new(),
            overflow_hwnd,
            gap_drop_hwnd,
            drag_ghost_hwnd,
            drag_ghost_size: layout.icon_px.max(16),
            drag_ghost_visible: false,
            drag_ghost_surface: CachedSurface::new(),
            _gap_drop_target: gap_dt_opt,
            gap_drop_visible: false,
            ole_drag_active: false,
            ole_payload: DropPayloadKind::AppOrPin,
            ole_watchdog_active: false,
            ole_insert_idx: None,
            tray,
            tooltip,
            tooltip_timer_active: false,
            tooltip_pending_idx: None,
            hover_leave_timer_active: false,
            surface: CachedSurface::new(),
            pacer,
            effects,
            reduced_motion,
            win_tracker,
            win_coalesce_active: false,
            tracked_windows,
            pin_running,
            fullscreen_suppressed,
            hotkey: Some(hotkey),
            settings,
            read_only_future_schema,
            save_error_notified: std::cell::Cell::new(false),
            icons_raw,
            icons_rest,
            overflow_img,
            shadow_cache,
            layout,
            dpi,
            visible: initial_visible,
            manual_hide: false,
            raw_input_active: false,
            dwell_timer_active: false,
            single_layer_compare: false,
            taskbar_created_msg,
            wakeup_msg,
            bench_startup: flags.bench_startup,
            bench_logged: false,
            last_removed: None,
            reorder: None,
            settings_win: None,
            cmd_tx,
            cmd_rx,
            drop_tx,
            drop_rx,
        });

        let app_ptr: *mut DockApp = &mut *app;
        unsafe {
            SetWindowLongPtrW(visual_hwnd, GWLP_USERDATA, app_ptr as isize);
            SetWindowLongPtrW(gap_drop_hwnd, GWLP_USERDATA, app_ptr as isize);
            SetWindowLongPtrW(overflow_hwnd, GWLP_USERDATA, app_ptr as isize);
        }

        app.rebuild_hit_windows();
        app.render_visual();
        app.apply_visibility();

        if let Some(ref notice) = outcome.notice {
            unsafe {
                let _ = MessageBoxW(
                    Some(visual_hwnd),
                    PCWSTR(to_wide(notice).as_ptr()),
                    PCWSTR(to_wide("D-Dot Dock — Settings Recovery").as_ptr()),
                    MB_OK | MB_ICONWARNING,
                );
            }
        }

        if (app.settings.pins.is_empty() && !flags.bench_startup) || flags.open_settings {
            app.open_settings(None, outcome.notice.as_deref());
        }

        Ok(app)
    }

    fn metrics(&self) -> DockMetrics {
        DockMetrics {
            edge: self.settings.edge,
            icon_dip: self.settings.icon_dip,
            gap_dip: self.settings.gap_dip,
            edge_margin_dip: self.settings.edge_margin_dip,
            max_zoom: self.settings.max_zoom,
            ..Default::default()
        }
    }

    fn persist_settings(&self) {
        if let Err(err) = config::save_settings_to(
            &config::settings_path(),
            &self.settings,
            self.read_only_future_schema,
        ) {
            log_save_error(&err);
            // Notify at most once per failure streak so repeated saves never spam the user.
            if !self.save_error_notified.replace(true) {
                self.tray.show_warning_balloon(
                    "D-Dot Dock",
                    "Could not save settings. Check save-errors.log in the settings folder.",
                );
            }
        } else {
            self.save_error_notified.set(false);
        }
    }

    fn reload_icons(&mut self) {
        let peak_px = ((self.layout.icon_px as f32) * self.settings.max_zoom).ceil() as i32;
        self.icons_raw = self
            .settings
            .pins
            .iter()
            .enumerate()
            .map(|(i, p)| shell::load_pin_icon_cached(p, peak_px, i as u32))
            .collect();
        self.rebuild_rest_icons();
    }

    fn rebuild_rest_icons(&mut self) {
        let sz = self.layout.icon_px.max(16) as u32;
        self.icons_rest = self
            .icons_raw
            .iter()
            .map(|raw| raw.resize_bilinear(sz, sz))
            .collect();
        self.overflow_img = BgraImage::overflow_icon(sz);
    }

    fn rebuild_hit_windows(&mut self) {
        for mut hw in self.hit_windows.drain(..) {
            if hw._drop_target.take().is_some() {
                let _ = unsafe { RevokeDragDrop(hw.hwnd) };
            }
            unsafe {
                SetWindowLongPtrW(hw.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hw.hwnd);
                if !hw.ctx.is_null() {
                    drop(Box::from_raw(hw.ctx));
                }
            }
        }

        let app_ptr: *mut DockApp = self;
        for (idx, rect) in self.layout.hit_rects.iter().enumerate() {
            let ex_hit = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            let Ok(hit) = (unsafe {
                CreateWindowExW(
                    ex_hit,
                    PCWSTR(to_wide(HIT_CLASS).as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    None,
                    None,
                    Some(self.hinstance),
                    None,
                )
            }) else {
                continue;
            };

            let ctx = Box::into_raw(Box::new(HitContext { app: app_ptr, idx }));
            unsafe {
                let _ = SetLayeredWindowAttributes(hit, COLORREF(0), 1, LWA_ALPHA);
                SetWindowLongPtrW(hit, GWLP_USERDATA, ctx as isize);
            }

            let dt: IDropTarget = OleDropTarget::new(
                DropTargetKind::Pin(idx),
                self.drop_tx.clone(),
                self.visual_hwnd,
                WM_APP_DROP,
            )
            .into();
            let dt_opt = if unsafe { RegisterDragDrop(hit, &dt) }.is_ok() {
                Some(dt)
            } else {
                None
            };

            self.hit_windows.push(HitWindow {
                hwnd: hit,
                ctx,
                _drop_target: dt_opt,
            });
        }
        self.effects.resize(self.layout.hit_rects.len());
    }

    pub fn render_visual(&mut self) {
        let w = self.layout.visual_rect.width().max(1) as u32;
        let h = self.layout.visual_rect.height().max(1) as u32;
        let mut canvas = BgraImage::new(w, h);
        let now = Instant::now();
        let pad = self.layout.shadow_pad_px;
        let base_sz = self.layout.icon_px;
        let n = self.layout.hit_rects.len();

        // Collect per-icon animation transforms and compute smooth neighbor spreading along the dock axis.
        let mut transforms = Vec::with_capacity(n);
        let mut grows = Vec::with_capacity(n);
        for idx in 0..n {
            let is_sep = self
                .settings
                .pins
                .get(idx)
                .is_some_and(PinItem::is_separator);
            let t = if is_sep {
                (1.0, 0, 0)
            } else {
                self.effects
                    .transform_for(idx, now, base_sz, self.settings.hover_effect)
            };
            let draw_sz = ((base_sz as f32) * t.0).round().max(16.0) as i32;
            grows.push(if is_sep { 0 } else { draw_sz - base_sz });
            transforms.push((t, draw_sz));
        }

        // Sequential centered spreading: lay out icons with smooth cumulative growth
        // so there is NEVER a discrete anchor jump when moving between icons.
        let total_grow: i32 = grows.iter().sum();
        let mut acc_grow = 0i32;
        let mut spread_offsets = Vec::with_capacity(n);
        for &g in &grows {
            // Offset of this icon's center relative to its rest position:
            // starts at -total_grow/2 + acc_grow + g/2
            let offset = -total_grow / 2 + acc_grow + g / 2;
            spread_offsets.push(offset);
            acc_grow += g;
        }

        for (idx, hit) in self.layout.hit_rects.iter().enumerate() {
            let ((scale, cross_inward, swing_main), draw_sz) = transforms[idx];
            let grow = grows[idx];
            let spread = spread_offsets[idx];

            let mut rel_x = hit.left - self.layout.visual_rect.left;
            let mut rel_y = hit.top - self.layout.visual_rect.top;

            // Anchor icons along the monitor edge and grow/bounce INWARD toward screen center.
            match self.layout.edge {
                DockEdge::Bottom => {
                    rel_x = rel_x - grow / 2 + spread + swing_main;
                    rel_y = rel_y - grow - cross_inward;
                }
                DockEdge::Top => {
                    rel_x = rel_x - grow / 2 + spread + swing_main;
                    rel_y += cross_inward;
                }
                DockEdge::Left => {
                    rel_x += cross_inward;
                    rel_y = rel_y - grow / 2 + spread + swing_main;
                }
                DockEdge::Right => {
                    rel_x = rel_x - grow - cross_inward;
                    rel_y = rel_y - grow / 2 + spread + swing_main;
                }
            }

            let is_sep = self
                .settings
                .pins
                .get(idx)
                .is_some_and(PinItem::is_separator);
            if is_sep {
                self.draw_separator(&mut canvas, hit, spread);
                continue;
            }

            // Blit shadow behind the icon (pre-rendered, zero per-frame blur).
            let shadow_x = if self.layout.edge.is_horizontal() {
                hit.left - self.layout.visual_rect.left + spread - pad
            } else {
                hit.left - self.layout.visual_rect.left - pad
            };
            let shadow_y = if self.layout.edge.is_horizontal() {
                hit.top - self.layout.visual_rect.top - pad
            } else {
                hit.top - self.layout.visual_rect.top + spread - pad
            };
            canvas.blit_over(&self.shadow_cache, shadow_x, shadow_y);

            if (scale - 1.0).abs() < 0.01 {
                if let Some(rest) = self.icons_rest.get(idx) {
                    canvas.blit_over(rest, rel_x, rel_y);
                }
            } else if let Some(raw) = self.icons_raw.get(idx) {
                let zoomed = raw.resize_bilinear(draw_sz as u32, draw_sz as u32);
                canvas.blit_over(&zoomed, rel_x, rel_y);
            }

            // High-contrast running indicator dot (white core + dark outline for any background).
            if self.pin_running.get(idx).copied().unwrap_or(false) {
                let mut dot_hit = *hit;
                if self.layout.edge.is_horizontal() {
                    dot_hit.left += spread;
                    dot_hit.right += spread;
                } else {
                    dot_hit.top += spread;
                    dot_hit.bottom += spread;
                }
                self.draw_running_dot(&mut canvas, &dot_hit);
            }
        }

        // Draw overflow button if pins exceed available span.
        if let Some(ovf) = self.layout.overflow_rect {
            let rx = ovf.left - self.layout.visual_rect.left;
            let ry = ovf.top - self.layout.visual_rect.top;
            canvas.blit_over(&self.shadow_cache, rx - pad, ry - pad);
            canvas.blit_over(&self.overflow_img, rx, ry);
        }

        let preview_idx = self
            .reorder
            .as_ref()
            .filter(|r| r.active)
            .and_then(|r| {
                r.insert_at
                    .filter(|&ins| reorder_dest_index(r.source_idx, ins) != r.source_idx)
            })
            .or_else(|| self.ole_insert_idx.filter(|_| self.ole_drag_active));
        if let Some(ins) = preview_idx {
            self.draw_insertion_bar(&mut canvas, ins, &spread_offsets);
        }

        let hdc_screen = unsafe { windows::Win32::Graphics::Gdi::GetDC(None) };
        if self.surface.ensure(hdc_screen, w, h) {
            unsafe { canvas.copy_to_dib(self.surface.bits) };
            let pt_dst = POINT {
                x: self.layout.visual_rect.left,
                y: self.layout.visual_rect.top,
            };
            let size = SIZE {
                cx: w as i32,
                cy: h as i32,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };

            let _ = unsafe {
                UpdateLayeredWindow(
                    self.visual_hwnd,
                    Some(hdc_screen),
                    Some(&pt_dst),
                    Some(&size),
                    Some(self.surface.hdc_mem),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            };
        }

        let _ = unsafe { windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen) };

        if self.bench_startup && !self.bench_logged {
            self.bench_logged = true;
            log_startup_timing();
        }
    }

    fn draw_separator(&self, canvas: &mut BgraImage, hit: &crate::model::RectPx, spread: i32) {
        let cw = canvas.width as i32;
        let ch = canvas.height as i32;
        let horiz = self.layout.edge.is_horizontal();
        if horiz {
            // Vertical divider line on Top/Bottom docks.
            let cx = hit.left + hit.width() / 2 - self.layout.visual_rect.left + spread;
            let y0 = hit.top - self.layout.visual_rect.top + (hit.height() as f32 * 0.16) as i32;
            let y1 = hit.bottom - self.layout.visual_rect.top - (hit.height() as f32 * 0.16) as i32;
            for y in y0..y1 {
                if y < 0 || y >= ch {
                    continue;
                }
                for dx in -1..=1 {
                    let x = cx + dx;
                    if x < 0 || x >= cw {
                        continue;
                    }
                    let idx = ((y * cw + x) * 4) as usize;
                    if dx == 0 {
                        canvas.pixels[idx..idx + 4].copy_from_slice(&[235, 235, 235, 210]);
                    } else {
                        canvas.pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 95]);
                    }
                }
            }
        } else {
            // Horizontal divider line on Left/Right docks (matches Nexus reference).
            let cy = hit.top + hit.height() / 2 - self.layout.visual_rect.top + spread;
            let x0 = hit.left - self.layout.visual_rect.left + (hit.width() as f32 * 0.14) as i32;
            let x1 = hit.right - self.layout.visual_rect.left - (hit.width() as f32 * 0.14) as i32;
            for x in x0..x1 {
                if x < 0 || x >= cw {
                    continue;
                }
                for dy in -1..=1 {
                    let y = cy + dy;
                    if y < 0 || y >= ch {
                        continue;
                    }
                    let idx = ((y * cw + x) * 4) as usize;
                    if dy == 0 {
                        canvas.pixels[idx..idx + 4].copy_from_slice(&[235, 235, 235, 210]);
                    } else {
                        canvas.pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 95]);
                    }
                }
            }
        }
    }

    fn draw_running_dot(&self, canvas: &mut BgraImage, hit: &crate::model::RectPx) {
        let (cx, cy) = match self.layout.edge {
            DockEdge::Bottom => (
                hit.left + hit.width() / 2 - self.layout.visual_rect.left,
                hit.bottom - self.layout.visual_rect.top + 6,
            ),
            DockEdge::Top => (
                hit.left + hit.width() / 2 - self.layout.visual_rect.left,
                hit.top - self.layout.visual_rect.top - 6,
            ),
            DockEdge::Left => (
                hit.left - self.layout.visual_rect.left - 6,
                hit.top + hit.height() / 2 - self.layout.visual_rect.top,
            ),
            DockEdge::Right => (
                hit.right - self.layout.visual_rect.left + 6,
                hit.top + hit.height() / 2 - self.layout.visual_rect.top,
            ),
        };
        let [r, g, b] = config::parse_hex_color(&self.settings.indicator_color)
            .unwrap_or([255, 255, 255]);
        // Pick a contrasting outline so both bright and very dark user-chosen colors stay visible.
        let lum = 0.299 * (r as f32) + 0.587 * (g as f32) + 0.114 * (b as f32);
        let outline = if lum < 64.0 {
            [255, 255, 255, 190]
        } else {
            [0, 0, 0, 210]
        };
        // BgraImage stores pixels in premultiplied BGRA byte order.
        let core = [b, g, r, 255];
        let cw = canvas.width as i32;
        let ch = canvas.height as i32;
        for dy in -4..=4 {
            for dx in -4..=4 {
                let d2 = dx * dx + dy * dy;
                if d2 > 14 {
                    continue;
                }
                let x = cx + dx;
                let y = cy + dy;
                if x < 0 || x >= cw || y < 0 || y >= ch {
                    continue;
                }
                let idx = ((y * cw + x) * 4) as usize;
                if d2 <= 6 {
                    canvas.pixels[idx..idx + 4].copy_from_slice(&core);
                } else {
                    canvas.pixels[idx..idx + 4].copy_from_slice(&outline);
                }
            }
        }
    }

    fn refresh_windows_state(&mut self) {
        let prev_running = self.pin_running.clone();
        self.tracked_windows = windows_track::enumerate_user_windows();
        self.pin_running = self
            .settings
            .pins
            .iter()
            .map(|p| {
                self.tracked_windows
                    .iter()
                    .any(|w| windows_track::window_matches_pin(w, p))
            })
            .collect();

        let mut changed = prev_running != self.pin_running;
        for (i, &is_run) in self.pin_running.iter().enumerate() {
            if is_run && !prev_running.get(i).copied().unwrap_or(false) {
                self.effects.stop_launch_bounce(i);
                changed = true;
            }
        }

        // Fullscreen suppression (never confuses maximized windows with fullscreen,
        // and keeps dock hidden if any non-minimized window is fullscreen even when
        // clicking taskbar, WiFi/battery/clock, Search, or opening another app).
        let mut visibility_applied = false;
        if let Some(fs) = windows_track::is_any_fullscreen(&self.tracked_windows)
            && fs != self.fullscreen_suppressed
        {
            self.fullscreen_suppressed = fs;
            if fs {
                self.visible = false;
            } else if !self.manual_hide && self.settings.visibility_mode != VisibilityMode::AutoHide
            {
                self.visible = true;
            }
            self.apply_visibility();
            visibility_applied = true;
        }

        // Dodge visibility mode (event-driven, zero polling).
        if !visibility_applied
            && !self.fullscreen_suppressed
            && !self.manual_hide
            && self.settings.visibility_mode == VisibilityMode::Dodge
        {
            let overlaps =
                windows_track::any_window_overlaps(&self.tracked_windows, self.layout.visual_rect);
            let want_visible = !overlaps;
            if self.visible != want_visible {
                self.visible = want_visible;
                self.apply_visibility();
                visibility_applied = true;
            }
        }

        // Keep the dock immediately above the desktop (Progman/WorkerW) so Show Desktop
        // (3-finger swipe down / Win+D) never covers the dock: Windows raises the desktop
        // host in Z-order during Show Desktop, which would otherwise hide a non-topmost dock
        // until an app or the Start button is clicked. Normal app windows still sit above it.
        if !visibility_applied
            && self.visible
            && !self.fullscreen_suppressed
            && !self.settings.pins.is_empty()
            && windows_track::is_desktop_above_hwnd(self.visual_hwnd)
        {
            self.apply_visibility();
        }

        if changed {
            self.render_visual();
        }
    }

    fn handle_pin_left_click(&mut self, idx: usize) {
        let Some(pin) = self.settings.pins.get(idx).cloned() else {
            return;
        };
        if pin.is_separator() {
            return;
        }
        let matches: Vec<TrackedWindow> = self
            .tracked_windows
            .iter()
            .filter(|w| windows_track::window_matches_pin(w, &pin))
            .cloned()
            .collect();

        match matches.len() {
            0 => {
                self.effects.trigger_click_bounce(
                    idx,
                    self.settings.click_effect,
                    self.reduced_motion,
                );
                self.effects.trigger_launch_bounce(
                    idx,
                    self.settings.launch_effect,
                    self.reduced_motion,
                );
                self.start_animation();
                shell::launch_pin(&pin, None);
            }
            1 => {
                self.effects.trigger_click_bounce(
                    idx,
                    self.settings.click_effect,
                    self.reduced_motion,
                );
                self.start_animation();
                windows_track::focus_window(matches[0].hwnd);
            }
            _ => {
                let titles: Vec<String> = matches.iter().map(|m| m.title.clone()).collect();
                if let Some(pick) = self.tray.show_window_picker_menu(&titles)
                    && let Some(chosen) = matches.get(pick)
                {
                    windows_track::focus_window(chosen.hwnd);
                }
            }
        }
    }

    /// Draws the insertion bar using the frame's live `spread_offsets` so it stays aligned
    /// with the visible gaps between icons even while magnification is settling back to rest.
    fn draw_insertion_bar(&self, canvas: &mut BgraImage, insert_idx: usize, spread_offsets: &[i32]) {
        let horiz = self.layout.edge.is_horizontal();
        let spread_at = |i: usize| spread_offsets.get(i).copied().unwrap_or(0);
        let pos = if self.layout.hit_rects.is_empty() {
            if horiz {
                (canvas.width as i32) / 2
            } else {
                (canvas.height as i32) / 2
            }
        } else if insert_idx == 0 {
            let s0 = spread_at(0);
            if horiz {
                self.layout.hit_rects[0].left + s0 - self.layout.visual_rect.left - 5
            } else {
                self.layout.hit_rects[0].top + s0 - self.layout.visual_rect.top - 5
            }
        } else if insert_idx >= self.layout.hit_rects.len() {
            let last_idx = self.layout.hit_rects.len() - 1;
            let last = &self.layout.hit_rects[last_idx];
            let sl = spread_at(last_idx);
            if horiz {
                last.right + sl - self.layout.visual_rect.left + 3
            } else {
                last.bottom + sl - self.layout.visual_rect.top + 3
            }
        } else {
            let prev = &self.layout.hit_rects[insert_idx - 1];
            let next = &self.layout.hit_rects[insert_idx];
            let sp = spread_at(insert_idx - 1);
            let sn = spread_at(insert_idx);
            if horiz {
                (prev.right + sp + next.left + sn) / 2 - self.layout.visual_rect.left
            } else {
                (prev.bottom + sp + next.top + sn) / 2 - self.layout.visual_rect.top
            }
        };

        let p0 = self.layout.shadow_pad_px;
        let p1 = if horiz {
            (canvas.height as i32 - self.layout.shadow_pad_px).max(p0 + 1)
        } else {
            (canvas.width as i32 - self.layout.shadow_pad_px).max(p0 + 1)
        };

        for cross in p0..p1 {
            for d in -1..=2 {
                let (x, y) = if horiz {
                    (pos + d, cross)
                } else {
                    (cross, pos + d)
                };
                if x < 0 || x >= canvas.width as i32 || y < 0 || y >= canvas.height as i32 {
                    continue;
                }
                let idx = ((y * canvas.width as i32 + x) * 4) as usize;
                if d == 0 || d == 1 {
                    canvas.pixels[idx..idx + 4].copy_from_slice(&[255, 255, 255, 240]);
                } else {
                    canvas.pixels[idx..idx + 4].copy_from_slice(&[0, 0, 0, 180]);
                }
            }
        }
    }

    fn start_animation(&self) {
        if let Some(ref pacer) = self.pacer {
            pacer.set_active(true);
        }
    }

    /// Returns `true` only if the top-level window directly under `pt` is one of the dock's
    /// hit-target windows. When a popup menu, Settings window, or flyout covers the dock,
    /// `WM_MOUSELEAVE` may not fire or may be missed while modal UI runs; checking
    /// `WindowFromPoint` prevents icons from staying stuck magnified.
    fn is_cursor_on_hit_window(&self, pt: POINT) -> bool {
        let under = unsafe { WindowFromPoint(pt) };
        if under.0.is_null() {
            return false;
        }
        self.hit_windows.iter().any(|hw| hw.hwnd == under)
    }

    /// Re-synchronizes hover magnification to the live cursor position and top-most window.
    /// Called after opening Settings or closing modal click/context menus because those
    /// transitions can swallow `WM_MOUSELEAVE` and leave the dock frozen in a zoomed state.
    fn sync_hover_to_cursor(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() || !self.is_cursor_on_hit_window(pt) {
            self.set_hover(None, None);
        } else if let Some(i) = self
            .layout
            .hit_rects
            .iter()
            .position(|r| r.contains(pt.x, pt.y))
        {
            self.set_hover(Some(i), Some(pt));
            let id = unsafe {
                SetTimer(
                    Some(self.visual_hwnd),
                    TIMER_HOVER_LEAVE,
                    HOVER_LEAVE_GRACE_MS,
                    None,
                )
            };
            self.hover_leave_timer_active = id != 0;
        }
    }

    fn set_hover(&mut self, idx: Option<usize>, cursor_pt: Option<POINT>) {
        // Freeze magnification during incoming OLE drags so targets don't move,
        // while still allowing `None` so icons can settle cleanly back to rest.
        if self.gap_drop_visible && idx.is_some() {
            return;
        }
        if idx.is_some() && self.hover_leave_timer_active {
            let _ = unsafe { KillTimer(Some(self.visual_hwnd), TIMER_HOVER_LEAVE) };
            self.hover_leave_timer_active = false;
        }

        let cursor_u = cursor_pt.and_then(|pt| {
            let first = self.layout.hit_rects.first()?;
            let pitch = (self.layout.icon_px + self.layout.gap_px).max(1) as f32;
            let first_center = if self.layout.edge.is_horizontal() {
                first.left as f32 + first.width() as f32 * 0.5
            } else {
                first.top as f32 + first.height() as f32 * 0.5
            };
            let pos = if self.layout.edge.is_horizontal() {
                pt.x as f32
            } else {
                pt.y as f32
            };
            Some((pos - first_center) / pitch)
        });

        let prev_hovered = self.effects.hovered;
        self.effects.set_hover_continuous(
            idx,
            cursor_u.or(idx.map(|i| i as f32)),
            self.settings.hover_effect,
            self.settings.max_zoom,
            self.reduced_motion,
        );
        self.start_animation();
        let _ = prev_hovered;
    }

    /// Uploads an arbitrary `BgraImage` to the click-through drag ghost window centered at `(x, y)`.
    fn present_drag_ghost_image(&mut self, img: &BgraImage, x: i32, y: i32) {
        let w = img.width.max(1);
        let h = img.height.max(1);
        self.drag_ghost_size = w as i32;
        let left = x - (w as i32) / 2;
        let top = y - (h as i32) / 2;

        let hdc_screen = unsafe { windows::Win32::Graphics::Gdi::GetDC(None) };
        if self.drag_ghost_surface.ensure(hdc_screen, w, h) {
            unsafe { img.copy_to_dib(self.drag_ghost_surface.bits) };
            let pt_dst = POINT { x: left, y: top };
            let size = SIZE {
                cx: w as i32,
                cy: h as i32,
            };
            let pt_src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 220,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = unsafe {
                UpdateLayeredWindow(
                    self.drag_ghost_hwnd,
                    Some(hdc_screen),
                    Some(&pt_dst),
                    Some(&size),
                    Some(self.drag_ghost_surface.hdc_mem),
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
            };
        }
        let _ = unsafe { windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen) };
        unsafe {
            let _ = SetWindowPos(
                self.drag_ghost_hwnd,
                Some(HWND_TOPMOST),
                left,
                top,
                w as i32,
                h as i32,
                SWP_NOACTIVATE,
            );
            let _ = ShowWindow(self.drag_ghost_hwnd, SW_SHOWNOACTIVATE);
        }
        self.drag_ghost_visible = true;
    }

    /// Shows a translucent click-through ghost copy of `idx`'s icon centered at `(x, y)`
    /// while dragging a pin inside or out of the dock. Separators render a matching divider bar.
    fn show_drag_ghost(&mut self, idx: usize, x: i32, y: i32) {
        if self.settings.pins.get(idx).is_some_and(PinItem::is_separator) {
            let sz = self.layout.icon_px.max(16) as u32;
            let mut img = BgraImage::new(sz, sz);
            let s = sz as i32;
            if self.layout.edge.is_horizontal() {
                let cx = s / 2;
                let y0 = (sz as f32 * 0.16) as i32;
                let y1 = s - y0;
                for yy in y0..y1 {
                    for dx in -1..=1 {
                        let xx = cx + dx;
                        if xx >= 0 && xx < s {
                            let i = ((yy * s + xx) * 4) as usize;
                            let px = if dx == 0 {
                                [235, 235, 235, 225]
                            } else {
                                [0, 0, 0, 120]
                            };
                            img.pixels[i..i + 4].copy_from_slice(&px);
                        }
                    }
                }
            } else {
                let cy = s / 2;
                let x0 = (sz as f32 * 0.14) as i32;
                let x1 = s - x0;
                for xx in x0..x1 {
                    for dy in -1..=1 {
                        let yy = cy + dy;
                        if yy >= 0 && yy < s {
                            let i = ((yy * s + xx) * 4) as usize;
                            let px = if dy == 0 {
                                [235, 235, 235, 225]
                            } else {
                                [0, 0, 0, 120]
                            };
                            img.pixels[i..i + 4].copy_from_slice(&px);
                        }
                    }
                }
            }
            self.present_drag_ghost_image(&img, x, y);
            return;
        }
        let Some(img) = self.icons_rest.get(idx).cloned() else {
            return;
        };
        self.present_drag_ghost_image(&img, x, y);
    }

    fn move_drag_ghost(&self, x: i32, y: i32) {
        if !self.drag_ghost_visible {
            return;
        }
        let half = self.drag_ghost_size / 2;
        unsafe {
            let _ = SetWindowPos(
                self.drag_ghost_hwnd,
                Some(HWND_TOPMOST),
                x - half,
                y - half,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
    }

    fn hide_drag_ghost(&mut self) {
        if self.drag_ghost_visible {
            unsafe {
                let _ = ShowWindow(self.drag_ghost_hwnd, SW_HIDE);
            }
            self.drag_ghost_visible = false;
        }
    }

    fn cancel_tooltip(&mut self) {
        self.tooltip_pending_idx = None;
        if self.tooltip_timer_active {
            let _ = unsafe { KillTimer(Some(self.visual_hwnd), TIMER_TOOLTIP_DELAY) };
            self.tooltip_timer_active = false;
        }
        if let Some(ref mut tip) = self.tooltip {
            tip.hide();
        }
    }

    fn set_gap_drop_overlay(&mut self, show: bool) {
        if self.gap_drop_visible == show {
            if !show {
                self.stop_ole_watchdog();
                self.ole_drag_active = false;
                self.ole_insert_idx = None;
            }
            return;
        }
        self.gap_drop_visible = show;
        unsafe {
            if show {
                self.cancel_tooltip();
                let _ = SetWindowPos(
                    self.gap_drop_hwnd,
                    Some(HWND_TOPMOST),
                    self.layout.visual_rect.left,
                    self.layout.visual_rect.top,
                    self.layout.visual_rect.width(),
                    self.layout.visual_rect.height(),
                    SWP_NOACTIVATE,
                );
                let _ = ShowWindow(self.gap_drop_hwnd, SW_SHOWNOACTIVATE);
                self.start_ole_watchdog();
            } else {
                let _ = ShowWindow(self.gap_drop_hwnd, SW_HIDE);
                self.stop_ole_watchdog();
            }
        }
        if !show {
            self.ole_drag_active = false;
            self.ole_insert_idx = None;
        }
    }

    /// Starts a lightweight timer ONLY while the OLE gap-drop overlay is visible.
    /// Guarantees the overlay and insertion bar clear even if a drag source cancels or
    /// drops outside without delivering `DragLeave`.
    fn start_ole_watchdog(&mut self) {
        if !self.ole_watchdog_active {
            let id = unsafe { SetTimer(Some(self.visual_hwnd), TIMER_OLE_WATCHDOG, OLE_WATCHDOG_MS, None) };
            self.ole_watchdog_active = id != 0;
        }
    }

    fn stop_ole_watchdog(&mut self) {
        if self.ole_watchdog_active {
            let _ = unsafe { KillTimer(Some(self.visual_hwnd), TIMER_OLE_WATCHDOG) };
            self.ole_watchdog_active = false;
        }
    }

    /// Moves a pin and its parallel icon/running-state slots together so reordering is
    /// instant, keeps running indicator dots glued to their apps, and never hits disk icons.
    fn move_pin_in_memory(&mut self, from: usize, to: usize) {
        let len = self.settings.pins.len();
        if from >= len || to >= len || from == to {
            return;
        }
        let p = self.settings.pins.remove(from);
        self.settings.pins.insert(to, p);
        if from < self.pin_running.len() && to <= self.pin_running.len() {
            let run = self.pin_running.remove(from);
            self.pin_running.insert(to, run);
        }
        if from < self.icons_raw.len() && to <= self.icons_raw.len() {
            let raw = self.icons_raw.remove(from);
            self.icons_raw.insert(to, raw);
        }
        if from < self.icons_rest.len() && to <= self.icons_rest.len() {
            let rest = self.icons_rest.remove(from);
            self.icons_rest.insert(to, rest);
        }
    }

    fn is_point_near_dock(&self, x: i32, y: i32) -> bool {
        let pad = 64;
        let vr = self.layout.visual_rect;
        x >= vr.left - pad && x <= vr.right + pad && y >= vr.top - pad && y <= vr.bottom + pad
    }

    /// Single source of truth for both the live OLE drop indicator (`DragOver`) and the
    /// actual drop action (`Drop`), preventing misleading insertion bars or hijacked drops.
    fn compute_ole_drop_action(&self, x: i32, y: i32, payload: DropPayloadKind) -> OleDropAction {
        match payload {
            DropPayloadKind::IconImage if !self.settings.locked => {
                if let Some(hit_idx) = self
                    .layout
                    .hit_rects
                    .iter()
                    .position(|r| is_center_drop_zone(*r, self.layout.edge, x, y))
                    && !self.settings.pins.get(hit_idx).is_some_and(PinItem::is_separator)
                {
                    return OleDropAction::IconOverride(hit_idx);
                }
            }
            DropPayloadKind::Document => {
                if let Some(hit_idx) = self
                    .layout
                    .hit_rects
                    .iter()
                    .position(|r| is_center_drop_zone(*r, self.layout.edge, x, y))
                    && self
                        .settings
                        .pins
                        .get(hit_idx)
                        .is_some_and(shell::pin_accepts_open_with)
                {
                    return OleDropAction::OpenWith(hit_idx);
                }
            }
            DropPayloadKind::AppOrPin | DropPayloadKind::IconImage => {}
        }

        if !self.settings.locked {
            OleDropAction::Insert(insertion_index_for_point(
                &self.layout.hit_rects,
                self.layout.edge,
                x,
                y,
            ))
        } else {
            OleDropAction::None
        }
    }

    fn apply_visibility(&mut self) {
        if self.visible && !self.fullscreen_suppressed && !self.settings.pins.is_empty() {
            self.cancel_dwell_timer();
            if self.raw_input_active {
                raw_input::unregister_mouse_sink();
                self.raw_input_active = false;
            }
            // Exclude our own dock windows so `desktop_insert_after` never returns one of
            // them as `hWndInsertAfter`, and seat all dock layers just above the desktop
            // host (Progman/WorkerW) rather than `HWND_BOTTOM` so Show Desktop never hides it.
            let mut own_hwnds = Vec::with_capacity(self.hit_windows.len() + 2);
            own_hwnds.push(self.visual_hwnd);
            for hw in &self.hit_windows {
                own_hwnds.push(hw.hwnd);
            }
            own_hwnds.push(self.overflow_hwnd);
            let insert_after = windows_track::desktop_insert_after(&own_hwnds);
            unsafe {
                // Place immediately above the desktop (Progman/WorkerW) so normal app windows
                // cover the dock, while Show Desktop (3-finger swipe down / Win+D) never hides it.
                let _ = SetWindowPos(
                    self.visual_hwnd,
                    Some(insert_after),
                    self.layout.visual_rect.left,
                    self.layout.visual_rect.top,
                    self.layout.visual_rect.width(),
                    self.layout.visual_rect.height(),
                    SWP_NOACTIVATE,
                );
                let _ = ShowWindow(self.visual_hwnd, SW_SHOWNOACTIVATE);
            }
            for (idx, hw) in self.hit_windows.iter().enumerate() {
                if let Some(r) = self.layout.hit_rects.get(idx) {
                    unsafe {
                        let _ = SetWindowPos(
                            hw.hwnd,
                            Some(insert_after),
                            r.left,
                            r.top,
                            r.width(),
                            r.height(),
                            SWP_NOACTIVATE,
                        );
                        let show_cmd = if self.single_layer_compare {
                            SW_HIDE
                        } else {
                            SW_SHOWNOACTIVATE
                        };
                        let _ = ShowWindow(hw.hwnd, show_cmd);
                    }
                }
            }
            if let Some(ovf) = self.layout.overflow_rect {
                unsafe {
                    let _ = SetWindowPos(
                        self.overflow_hwnd,
                        Some(insert_after),
                        ovf.left,
                        ovf.top,
                        ovf.width(),
                        ovf.height(),
                        SWP_NOACTIVATE,
                    );
                    let _ = ShowWindow(self.overflow_hwnd, SW_SHOWNOACTIVATE);
                }
            } else {
                unsafe {
                    let _ = ShowWindow(self.overflow_hwnd, SW_HIDE);
                }
            }
        } else {
            self.cancel_tooltip();
            self.hide_drag_ghost();
            if self.reorder.take().is_some() {
                let _ = unsafe { ReleaseCapture() };
            }
            self.set_gap_drop_overlay(false);
            if let Some(ref pacer) = self.pacer {
                pacer.set_active(false);
            }
            unsafe {
                let _ = ShowWindow(self.visual_hwnd, SW_HIDE);
                let _ = ShowWindow(self.overflow_hwnd, SW_HIDE);
            }
            for hw in &self.hit_windows {
                unsafe {
                    let _ = ShowWindow(hw.hwnd, SW_HIDE);
                }
            }
            if self.settings.auto_hide && !self.manual_hide && !self.raw_input_active {
                self.raw_input_active = raw_input::register_mouse_sink(self.visual_hwnd);
            }
        }
    }

    fn relayout(&mut self, rebuild_hits: bool) {
        self.dpi = unsafe { GetDpiForSystem() }.max(96);
        self.reduced_motion = shell::reduced_motion_enabled();
        let work = shell::primary_work_area();
        let auto_tb = shell::is_auto_hide_taskbar_on_edge(self.settings.edge);
        self.layout = compute_layout(
            self.settings.pins.len(),
            work,
            self.dpi,
            self.metrics(),
            auto_tb,
        );
        self.shadow_cache =
            BgraImage::soft_shadow(self.layout.icon_px as u32, self.layout.shadow_pad_px as u32);
        self.rebuild_rest_icons();
        if rebuild_hits || self.hit_windows.len() != self.layout.hit_rects.len() {
            self.rebuild_hit_windows();
        }
        self.render_visual();
        self.apply_visibility();
    }

    fn set_edge(&mut self, edge: DockEdge) {
        self.settings.edge = edge;
        self.persist_settings();
        self.relayout(false);
        self.sync_settings_ui();
    }

    fn sync_settings_ui(&mut self) {
        if let Some(ref mut win) = self.settings_win {
            win.sync_state(&self.settings, self.last_removed.is_some());
        }
    }

    fn open_settings(&mut self, select_idx: Option<usize>, notice: Option<&str>) {
        self.sync_hover_to_cursor();
        if let Some(ref mut win) = self.settings_win {
            win.sync_state(&self.settings, self.last_removed.is_some());
            if let Some(i) = select_idx {
                win.select_index(i);
            }
            win.focus();
            return;
        }
        self.settings_win = SettingsWindow::open(
            &self.settings,
            self.last_removed.is_some(),
            notice,
            self.cmd_tx.clone(),
            self.drop_tx.clone(),
            self.visual_hwnd,
            WM_APP_SETTINGS,
            WM_APP_DROP,
        );
        if let (Some(i), Some(win)) = (select_idx, self.settings_win.as_mut()) {
            win.select_index(i);
        }
    }

    fn process_settings_commands(&mut self) {
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            match cmd {
                SettingsCommand::AddPin(pin) => {
                    if !self.settings.locked {
                        self.settings.pins.push(pin);
                        self.persist_settings();
                        self.reload_icons();
                        self.visible = true;
                        self.relayout(true);
                        self.sync_settings_ui();
                    }
                }
                SettingsCommand::UpdatePin { index, pin } => {
                    if !self.settings.locked && index < self.settings.pins.len() {
                        self.settings.pins[index] = pin;
                        self.persist_settings();
                        self.reload_icons();
                        self.relayout(false);
                        self.sync_settings_ui();
                    }
                }
                SettingsCommand::RemovePin(index) => {
                    if !self.settings.locked && index < self.settings.pins.len() {
                        let pin = self.settings.pins.remove(index);
                        self.last_removed = Some(RemovedUndo { index, pin });
                        self.persist_settings();
                        self.reload_icons();
                        self.relayout(true);
                        self.sync_settings_ui();
                    }
                }
                SettingsCommand::MovePin { from, to } => {
                    if !self.settings.locked
                        && from < self.settings.pins.len()
                        && to < self.settings.pins.len()
                    {
                        self.move_pin_in_memory(from, to);
                        self.persist_settings();
                        self.render_visual();
                        self.sync_settings_ui();
                    }
                }
                SettingsCommand::UndoRemove => {
                    if !self.settings.locked
                        && let Some(undo) = self.last_removed.take()
                    {
                        let idx = undo.index.min(self.settings.pins.len());
                        self.settings.pins.insert(idx, undo.pin);
                        self.persist_settings();
                        self.reload_icons();
                        self.visible = true;
                        self.relayout(true);
                        self.sync_settings_ui();
                    }
                }
                SettingsCommand::SetLocked(locked) => {
                    self.settings.locked = locked;
                    self.persist_settings();
                    self.sync_settings_ui();
                }
                SettingsCommand::UpdateAppearance {
                    edge,
                    hover_effect,
                    click_effect,
                    launch_effect,
                    visibility_mode,
                    icon_dip,
                    gap_dip,
                    edge_margin_dip,
                    indicator_color,
                    max_zoom,
                    anim_speed_ms,
                    reveal_dwell_ms,
                    hide_delay_ms,
                    hotkey_enabled,
                    hotkey_mods,
                    hotkey_vk,
                } => {
                    let old_peak =
                        ((self.layout.icon_px as f32) * self.settings.max_zoom).ceil() as i32;
                    let hotkey_changed = self.settings.hotkey_enabled != hotkey_enabled
                        || self.settings.hotkey_mods != hotkey_mods
                        || self.settings.hotkey_vk != hotkey_vk;

                    self.settings.edge = edge;
                    self.settings.hover_effect = hover_effect;
                    self.settings.click_effect = click_effect;
                    self.settings.launch_effect = launch_effect;
                    self.settings.visibility_mode = visibility_mode;
                    self.settings.auto_hide = visibility_mode == VisibilityMode::AutoHide;
                    self.settings.icon_dip = icon_dip;
                    self.settings.gap_dip = gap_dip;
                    self.settings.edge_margin_dip = edge_margin_dip;
                    self.settings.indicator_color = indicator_color;
                    self.settings.max_zoom = max_zoom;
                    self.settings.anim_speed_ms = anim_speed_ms;
                    self.settings.reveal_dwell_ms = reveal_dwell_ms;
                    self.settings.hide_delay_ms = hide_delay_ms;
                    self.settings.hotkey_enabled = hotkey_enabled;
                    self.settings.hotkey_mods = hotkey_mods;
                    self.settings.hotkey_vk = hotkey_vk;

                    if hotkey_changed && let Some(ref mut hk) = self.hotkey {
                        if hotkey_enabled {
                            if let Err(msg) = hk.register(hotkey_mods, hotkey_vk) {
                                unsafe {
                                    let _ = MessageBoxW(
                                        Some(self.visual_hwnd),
                                        PCWSTR(to_wide(&msg).as_ptr()),
                                        PCWSTR(to_wide("D-Dot Dock — Hotkey Conflict").as_ptr()),
                                        MB_OK | MB_ICONWARNING,
                                    );
                                }
                            }
                        } else {
                            hk.unregister();
                        }
                    }

                    self.persist_settings();
                    let need_hit_rebuild = self.hit_windows.len() != self.settings.pins.len();
                    self.relayout(need_hit_rebuild);
                    let new_peak =
                        ((self.layout.icon_px as f32) * self.settings.max_zoom).ceil() as i32;
                    if new_peak > old_peak {
                        self.reload_icons();
                    }
                    // Always re-render so color-only changes (e.g. indicator dot color) apply immediately.
                    self.render_visual();
                    self.sync_settings_ui();
                }
                SettingsCommand::Closed => {
                    if let Some(mut win) = self.settings_win.take() {
                        win.close_and_cleanup();
                    }
                }
            }
        }
    }

    fn process_drop_events(&mut self) {
        while let Ok(evt) = self.drop_rx.try_recv() {
            match evt {
                DropEvent::Enter {
                    target,
                    x,
                    y,
                    payload,
                } => {
                    if matches!(target, DropTargetKind::Pin(_) | DropTargetKind::GapOverlay) {
                        self.ole_drag_active = true;
                        self.ole_payload = payload;
                        if matches!(target, DropTargetKind::Pin(_)) {
                            // Settle icons back to rest before showing the overlay so hit rects
                            // and the insertion bar line up exactly with the rendered icons.
                            self.set_hover(None, None);
                            self.set_gap_drop_overlay(true);
                        }
                        self.ole_insert_idx = match self.compute_ole_drop_action(x, y, payload) {
                            OleDropAction::Insert(ins) => Some(ins),
                            _ => None,
                        };
                        self.render_visual();
                    }
                }
                DropEvent::Over { target, x, y } => {
                    // Ignore stale `Over` messages after a drag ended or from an occluded Pin
                    // window after `GapOverlay` has taken over; otherwise the bar can get stuck.
                    let relevant = matches!(target, DropTargetKind::GapOverlay)
                        || (matches!(target, DropTargetKind::Pin(_)) && !self.gap_drop_visible);
                    if self.ole_drag_active && relevant {
                        let next = match self.compute_ole_drop_action(x, y, self.ole_payload) {
                            OleDropAction::Insert(ins) => Some(ins),
                            _ => None,
                        };
                        if self.ole_insert_idx != next {
                            self.ole_insert_idx = next;
                            self.render_visual();
                        }
                    }
                }
                DropEvent::Leave { target } => match target {
                    // Showing `gap_drop_hwnd` topmost over a `Pin` window immediately triggers
                    // `Pin::DragLeave` while OLE transfers to `GapOverlay`. Ignoring that
                    // handoff prevents flicker/ping-pong; `GapOverlay::DragLeave` and
                    // `TIMER_OLE_WATCHDOG` handle real exits cleanly.
                    DropTargetKind::Pin(_) => {
                        if !self.gap_drop_visible {
                            self.ole_drag_active = false;
                            self.ole_insert_idx = None;
                            self.render_visual();
                        }
                    }
                    DropTargetKind::GapOverlay => {
                        self.set_gap_drop_overlay(false);
                        self.render_visual();
                        self.sync_hover_to_cursor();
                    }
                    DropTargetKind::SettingsAddZone => {}
                },
                DropEvent::Drop {
                    target,
                    x,
                    y,
                    paths,
                } => {
                    let payload = self.ole_payload;
                    self.set_gap_drop_overlay(false);
                    match target {
                        DropTargetKind::SettingsAddZone => {
                            if !self.settings.locked {
                                for p in paths {
                                    let label = config::derive_label(&p, "");
                                    let target = shell::adopt_desktop_shortcut(&p);
                                    self.settings.pins.push(PinItem::new_path(label, target));
                                }
                                self.persist_settings();
                                self.reload_icons();
                                self.visible = true;
                                self.relayout(true);
                                self.sync_settings_ui();
                            }
                        }
                        DropTargetKind::Pin(pin_idx) => self.handle_pin_drop(pin_idx, &paths),
                        DropTargetKind::GapOverlay => {
                            match self.compute_ole_drop_action(x, y, payload) {
                                OleDropAction::IconOverride(hit_idx)
                                | OleDropAction::OpenWith(hit_idx) => {
                                    self.handle_pin_drop(hit_idx, &paths);
                                }
                                OleDropAction::Insert(start_ins) => {
                                    if !self.settings.locked {
                                        for (offset, p) in paths.into_iter().enumerate() {
                                            let label = config::derive_label(&p, "");
                                            let target = shell::adopt_desktop_shortcut(&p);
                                            let pos =
                                                (start_ins + offset).min(self.settings.pins.len());
                                            self.settings
                                                .pins
                                                .insert(pos, PinItem::new_path(label, target));
                                        }
                                        self.persist_settings();
                                        self.reload_icons();
                                        self.relayout(true);
                                        self.sync_settings_ui();
                                    }
                                }
                                OleDropAction::None => {}
                            }
                        }
                    }
                    self.render_visual();
                    self.sync_hover_to_cursor();
                }
            }
        }
    }

    fn handle_pin_drop(&mut self, pin_idx: usize, paths: &[String]) {
        let Some(first) = paths.first() else {
            return;
        };
        let p = Path::new(first);
        if cache::is_supported_icon_image(p) && !self.settings.locked {
            if let Some(pin) = self.settings.pins.get_mut(pin_idx)
                && let Ok(copy_path) = cache::store_icon_copy(p, &pin.id)
            {
                pin.icon_override = copy_path.to_string_lossy().into_owned();
                self.persist_settings();
                self.reload_icons();
                self.sync_settings_ui();
            }
            return;
        }
        if let Some(pin) = self.settings.pins.get(pin_idx)
            && shell::pin_accepts_open_with(pin)
        {
            for doc in paths {
                shell::launch_pin(pin, Some(doc));
            }
        }
    }

    fn toggle_single_layer_compare(&mut self) {
        self.single_layer_compare = !self.single_layer_compare;
        unsafe {
            let ex = GetWindowLongPtrW(self.visual_hwnd, GWL_EXSTYLE) as u32;
            let new_ex = if self.single_layer_compare {
                ex & !WS_EX_TRANSPARENT.0
            } else {
                ex | WS_EX_TRANSPARENT.0
            };
            SetWindowLongPtrW(self.visual_hwnd, GWL_EXSTYLE, new_ex as isize);
            let _ = SetWindowPos(
                self.visual_hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        self.apply_visibility();
    }

    fn handle_raw_input(&mut self) {
        if self.visible
            || self.fullscreen_suppressed
            || !self.settings.auto_hide
            || self.manual_hide
        {
            return;
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        if self.layout.reveal_rect.contains(pt.x, pt.y) {
            if !self.dwell_timer_active {
                let id = unsafe {
                    SetTimer(
                        Some(self.visual_hwnd),
                        TIMER_REVEAL_DWELL,
                        self.settings.reveal_dwell_ms,
                        None,
                    )
                };
                self.dwell_timer_active = id != 0;
            }
        } else {
            self.cancel_dwell_timer();
        }
    }

    fn cancel_dwell_timer(&mut self) {
        if self.dwell_timer_active {
            let _ = unsafe { KillTimer(Some(self.visual_hwnd), TIMER_REVEAL_DWELL) };
            self.dwell_timer_active = false;
        }
    }

    fn show_tray_menu(&mut self) {
        let cmd = self.tray.show_context_menu(
            self.visible,
            self.settings.locked,
            self.settings.auto_hide,
            self.settings.edge,
            self.single_layer_compare,
        );
        match cmd {
            CMD_SETTINGS => self.open_settings(None, None),
            CMD_ADD_ITEM => {
                if !self.settings.locked
                    && let Some(p) = shell::pick_file(self.visual_hwnd, false)
                {
                    let label = config::derive_label(&p, "");
                    self.settings.pins.push(PinItem::new_path(label, p));
                    self.persist_settings();
                    self.reload_icons();
                    self.visible = true;
                    self.relayout(true);
                    self.sync_settings_ui();
                }
            }
            CMD_ADD_SEPARATOR => {
                if !self.settings.locked {
                    self.settings.pins.push(PinItem::new_separator());
                    self.persist_settings();
                    self.reload_icons();
                    self.visible = true;
                    self.relayout(true);
                    self.sync_settings_ui();
                }
            }
            CMD_SHOW_HIDE => {
                self.visible = !self.visible;
                self.manual_hide = !self.visible;
                self.apply_visibility();
            }
            CMD_LOCK_ITEMS => {
                self.settings.locked = !self.settings.locked;
                self.persist_settings();
                self.sync_settings_ui();
            }
            CMD_EDGE_BOTTOM => self.set_edge(DockEdge::Bottom),
            CMD_EDGE_TOP => self.set_edge(DockEdge::Top),
            CMD_EDGE_LEFT => self.set_edge(DockEdge::Left),
            CMD_EDGE_RIGHT => self.set_edge(DockEdge::Right),
            CMD_AUTO_HIDE_TOGGLE => {
                self.settings.auto_hide = !self.settings.auto_hide;
                self.manual_hide = false;
                self.visible = !self.settings.auto_hide;
                self.persist_settings();
                self.apply_visibility();
            }
            CMD_COMPARE_SINGLE_LAYER => self.toggle_single_layer_compare(),
            CMD_EXIT => {
                self.cleanup();
                unsafe { PostQuitMessage(0) };
            }
            _ => {}
        }
    }

    pub fn cleanup(&mut self) {
        self.cancel_dwell_timer();
        self.cancel_tooltip();
        self.hide_drag_ghost();
        self.drag_ghost_surface.destroy();
        self.stop_ole_watchdog();
        if self.hover_leave_timer_active {
            let _ = unsafe { KillTimer(Some(self.visual_hwnd), TIMER_HOVER_LEAVE) };
            self.hover_leave_timer_active = false;
        }
        self.surface.destroy();
        if self.win_coalesce_active {
            let _ = unsafe { KillTimer(Some(self.visual_hwnd), TIMER_WIN_COALESCE) };
            self.win_coalesce_active = false;
        }
        self.win_tracker.take();
        if let Some(mut hk) = self.hotkey.take() {
            hk.unregister();
        }
        self.pacer.take();
        if let Some(mut tip) = self.tooltip.take() {
            tip.cleanup();
        }
        if let Some(mut win) = self.settings_win.take() {
            win.close_and_cleanup();
        }
        if self.raw_input_active {
            raw_input::unregister_mouse_sink();
            self.raw_input_active = false;
        }
        self.tray.remove();
        for mut hw in self.hit_windows.drain(..) {
            if hw._drop_target.take().is_some() {
                let _ = unsafe { RevokeDragDrop(hw.hwnd) };
            }
            unsafe {
                SetWindowLongPtrW(hw.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hw.hwnd);
                if !hw.ctx.is_null() {
                    drop(Box::from_raw(hw.ctx));
                }
            }
        }
        if self._gap_drop_target.take().is_some() {
            let _ = unsafe { RevokeDragDrop(self.gap_drop_hwnd) };
        }
        if !self.gap_drop_hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.gap_drop_hwnd) };
            self.gap_drop_hwnd = HWND(null_mut());
        }
        if !self.overflow_hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.overflow_hwnd) };
            self.overflow_hwnd = HWND(null_mut());
        }
        if !self.drag_ghost_hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.drag_ghost_hwnd) };
            self.drag_ghost_hwnd = HWND(null_mut());
        }
        if !self.visual_hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.visual_hwnd) };
            self.visual_hwnd = HWND(null_mut());
        }
    }
}

fn log_save_error(err: &std::io::Error) {
    use std::io::Write;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = config::settings_dir().join("save-errors.log");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(file, "[{ts}] Failed to save settings: {err}");
    }
}

fn log_startup_timing() {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    if unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    }
    .is_err()
    {
        return;
    }
    let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    let ft_to_u64 = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    let elapsed_ms = ft_to_u64(now).saturating_sub(ft_to_u64(create)) as f64 / 10_000.0;
    let out = format!("startup_to_first_present_ms={elapsed_ms:.2}\n");
    let path = std::env::temp_dir().join("d-dot-dock-bench.txt");
    let _ = std::fs::write(path, out);
}

unsafe extern "system" fn visual_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        return LRESULT(0);
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DockApp;
    if !ptr.is_null() {
        let app = unsafe { &mut *ptr };

        if msg == app.taskbar_created_msg && app.taskbar_created_msg != 0 {
            app.tray.add();
            return LRESULT(0);
        }
        if msg == app.wakeup_msg && app.wakeup_msg != 0 {
            app.manual_hide = false;
            if !app.fullscreen_suppressed {
                app.visible = true;
            }
            app.apply_visibility();
            app.open_settings(None, None);
            return LRESULT(0);
        }

        match msg {
            WM_APP_ANIM_TICK => {
                let keep_going = app.effects.step(
                    Instant::now(),
                    app.settings.anim_speed_ms,
                    app.settings.hover_effect,
                    app.reduced_motion,
                );
                app.render_visual();
                if !keep_going && let Some(ref pacer) = app.pacer {
                    pacer.set_active(false);
                }
                return LRESULT(0);
            }
            WM_APP_WIN_EVENT => {
                if !app.win_coalesce_active {
                    let id = unsafe {
                        SetTimer(
                            Some(app.visual_hwnd),
                            TIMER_WIN_COALESCE,
                            WIN_COALESCE_MS,
                            None,
                        )
                    };
                    app.win_coalesce_active = id != 0;
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_WIN_COALESCE => {
                let _ = unsafe { KillTimer(Some(app.visual_hwnd), TIMER_WIN_COALESCE) };
                app.win_coalesce_active = false;
                app.refresh_windows_state();
                return LRESULT(0);
            }
            WM_HOTKEY if wparam.0 as i32 == HOTKEY_ID_TOGGLE => {
                if !app.fullscreen_suppressed {
                    app.visible = !app.visible;
                    app.manual_hide = !app.visible;
                    app.apply_visibility();
                }
                return LRESULT(0);
            }
            WM_APP_SETTINGS => {
                app.process_settings_commands();
                return LRESULT(0);
            }
            WM_APP_DROP => {
                app.process_drop_events();
                return LRESULT(0);
            }
            WM_APP_TRAY => {
                let evt = (lparam.0 as u32) & 0xFFFF;
                if evt == WM_RBUTTONUP || evt == 0x007B {
                    app.show_tray_menu();
                } else if evt == WM_LBUTTONUP {
                    app.manual_hide = false;
                    if !app.fullscreen_suppressed {
                        app.visible = true;
                    }
                    app.apply_visibility();
                }
                return LRESULT(0);
            }
            WM_INPUT => {
                app.handle_raw_input();
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            WM_TIMER if wparam.0 == TIMER_REVEAL_DWELL => {
                app.cancel_dwell_timer();
                if !app.visible
                    && !app.fullscreen_suppressed
                    && app.settings.auto_hide
                    && !app.manual_hide
                {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok()
                        && app.layout.reveal_rect.contains(pt.x, pt.y)
                    {
                        app.visible = true;
                        app.apply_visibility();
                    }
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_OLE_WATCHDOG => {
                let mut pt = POINT::default();
                let cursor_ok = unsafe { GetCursorPos(&mut pt) }.is_ok()
                    && app.is_point_near_dock(pt.x, pt.y);
                let btn_down = unsafe {
                    (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
                        || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0
                };
                if !cursor_ok || !btn_down {
                    app.set_gap_drop_overlay(false);
                    app.render_visual();
                    app.sync_hover_to_cursor();
                }
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_TOOLTIP_DELAY => {
                let _ = unsafe { KillTimer(Some(app.visual_hwnd), TIMER_TOOLTIP_DELAY) };
                app.tooltip_timer_active = false;
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == TIMER_HOVER_LEAVE => {
                let _ = unsafe { KillTimer(Some(app.visual_hwnd), TIMER_HOVER_LEAVE) };
                app.hover_leave_timer_active = false;
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok() && !app.layout.hit_rects.is_empty() {
                    let on_any_hit = app
                        .layout
                        .hit_rects
                        .iter()
                        .position(|r| r.contains(pt.x, pt.y));
                    if let Some(i) = on_any_hit {
                        if app.is_cursor_on_hit_window(pt) {
                            app.set_hover(Some(i), Some(pt));
                            let id = unsafe {
                                SetTimer(
                                    Some(app.visual_hwnd),
                                    TIMER_HOVER_LEAVE,
                                    HOVER_LEAVE_GRACE_MS,
                                    None,
                                )
                            };
                            app.hover_leave_timer_active = id != 0;
                        } else {
                            // Another window (e.g. Settings or a menu) covers the dock here.
                            app.set_hover(None, None);
                        }
                        return LRESULT(0);
                    }
                    // Keep wave active while crossing gaps between icons (never blocks clicks!).
                    let left = app.layout.hit_rects.first().unwrap().left;
                    let top = app.layout.hit_rects.first().unwrap().top;
                    let right = app.layout.hit_rects.last().unwrap().right;
                    let bottom = app.layout.hit_rects.last().unwrap().bottom;
                    let in_strip = pt.x >= left && pt.x < right && pt.y >= top && pt.y < bottom;
                    if in_strip {
                        let nearest = app
                            .layout
                            .hit_rects
                            .iter()
                            .enumerate()
                            .min_by_key(|(_, r)| {
                                let cx = r.left + r.width() / 2;
                                let cy = r.top + r.height() / 2;
                                (pt.x - cx).abs() + (pt.y - cy).abs()
                            })
                            .map(|(i, _)| i);
                        app.set_hover(nearest, Some(pt));
                        let id = unsafe {
                            SetTimer(
                                Some(app.visual_hwnd),
                                TIMER_HOVER_LEAVE,
                                HOVER_LEAVE_GRACE_MS,
                                None,
                            )
                        };
                        app.hover_leave_timer_active = id != 0;
                        return LRESULT(0);
                    }
                }
                app.set_hover(None, None);
                return LRESULT(0);
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                app.relayout(false);
                return LRESULT(0);
            }
            WM_DESTROY => {
                unsafe { PostQuitMessage(0) };
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn hit_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ctx_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut HitContext;
    if !ctx_ptr.is_null() {
        let ctx = unsafe { &*ctx_ptr };
        let app = unsafe { &mut *ctx.app };
        let idx = ctx.idx;

        match msg {
            WM_LBUTTONDOWN => {
                app.cancel_tooltip();
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                app.reorder = Some(DragReorderState {
                    source_idx: idx,
                    start_x: pt.x,
                    start_y: pt.y,
                    active: false,
                    insert_at: None,
                });
                unsafe { SetCapture(hwnd) };
                return LRESULT(0);
            }
            WM_MOUSEMOVE => {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }

                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                if app.reorder.is_some() {
                    // If the left button was released outside without firing WM_LBUTTONUP,
                    // cancel immediately so the insertion bar never stays stuck on screen.
                    if (wparam.0 & MK_LBUTTON_FLAG) == 0 {
                        app.reorder = None;
                        app.hide_drag_ghost();
                        let _ = unsafe { ReleaseCapture() };
                        app.render_visual();
                        app.sync_hover_to_cursor();
                        return LRESULT(0);
                    }
                    let mut became_active = false;
                    let mut source_idx_for_ghost = None;
                    let mut need_render = false;
                    let near_dock = app.is_point_near_dock(pt.x, pt.y);
                    if let Some(ref mut r) = app.reorder {
                        let moved = (pt.x - r.start_x).abs() > 6 || (pt.y - r.start_y).abs() > 6;
                        if !app.settings.locked && (r.active || moved) {
                            if !r.active {
                                r.active = true;
                                became_active = true;
                                source_idx_for_ghost = Some(r.source_idx);
                            }
                            let new_ins = if near_dock {
                                Some(insertion_index_for_point(
                                    &app.layout.hit_rects,
                                    app.layout.edge,
                                    pt.x,
                                    pt.y,
                                ))
                            } else {
                                None
                            };
                            if r.insert_at != new_ins {
                                r.insert_at = new_ins;
                                need_render = true;
                            }
                        }
                    }
                    if became_active {
                        // Return icons to rest so visual gaps match hit rects during reorder.
                        // Show a ghost bar for separators as well as icons so both feel draggable.
                        app.set_hover(None, None);
                        if let Some(src) = source_idx_for_ghost {
                            app.show_drag_ghost(src, pt.x, pt.y);
                        }
                    } else if app.drag_ghost_visible {
                        app.move_drag_ghost(pt.x, pt.y);
                    }
                    if need_render {
                        app.render_visual();
                    }
                } else {
                    app.set_hover(Some(idx), Some(pt));
                }
                return LRESULT(0);
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                // Any lost mouse capture (Alt+Tab, popup, taskbar click, fullscreen transition)
                // must clear reorder state immediately so the insertion bar cannot stay stuck.
                app.hide_drag_ghost();
                if app.reorder.take().is_some() {
                    app.render_visual();
                    app.sync_hover_to_cursor();
                }
                return LRESULT(0);
            }
            WM_MOUSELEAVE => {
                if app.effects.hovered == Some(idx) && !app.hover_leave_timer_active {
                    let id = unsafe {
                        SetTimer(
                            Some(app.visual_hwnd),
                            TIMER_HOVER_LEAVE,
                            HOVER_LEAVE_GRACE_MS,
                            None,
                        )
                    };
                    app.hover_leave_timer_active = id != 0;
                }
                return LRESULT(0);
            }
            WM_KEYDOWN if wparam.0 as i32 == VK_ESCAPE.0 as i32 => {
                app.hide_drag_ghost();
                if app.reorder.take().is_some() {
                    let _ = unsafe { ReleaseCapture() };
                    app.render_visual();
                }
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                // Take `reorder` BEFORE calling `ReleaseCapture()` because `ReleaseCapture()`
                // synchronously dispatches `WM_CAPTURECHANGED`, which clears `app.reorder`.
                let reorder = app.reorder.take();
                app.hide_drag_ghost();
                let _ = unsafe { ReleaseCapture() };
                if let Some(r) = reorder {
                    if r.active && !app.settings.locked {
                        let mut pt = POINT::default();
                        let _ = unsafe { GetCursorPos(&mut pt) };
                        if r.source_idx < app.settings.pins.len() {
                            if app.is_point_near_dock(pt.x, pt.y) {
                                if let Some(ins) = r.insert_at {
                                    let dest = reorder_dest_index(r.source_idx, ins);
                                    if dest != r.source_idx && dest < app.settings.pins.len() {
                                        app.move_pin_in_memory(r.source_idx, dest);
                                        app.persist_settings();
                                        app.sync_settings_ui();
                                    }
                                }
                                app.render_visual();
                            } else {
                                // Dragged outside the dock drop zone while unlocked: remove it
                                // immediately for snappy feedback, then create & position the
                                // Desktop shortcut off the UI thread with SHChangeNotify.
                                let pin = app.settings.pins.remove(r.source_idx);
                                let pin_for_desktop = pin.clone();
                                let drop_x = pt.x;
                                let drop_y = pt.y;
                                app.last_removed = Some(RemovedUndo {
                                    index: r.source_idx,
                                    pin,
                                });
                                app.persist_settings();
                                app.reload_icons();
                                app.relayout(true);
                                app.sync_settings_ui();

                                if !pin_for_desktop.is_separator() {
                                    std::thread::spawn(move || {
                                        unsafe {
                                            let _ = windows::Win32::System::Com::CoInitializeEx(
                                                None,
                                                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
                                            );
                                        }
                                        if let Some(lnk_path) =
                                            shell::create_desktop_shortcut(&pin_for_desktop)
                                            && !shell::position_desktop_icon(
                                                &lnk_path, drop_x, drop_y,
                                            )
                                        {
                                            std::thread::sleep(std::time::Duration::from_millis(
                                                120,
                                            ));
                                            let _ = shell::position_desktop_icon(
                                                &lnk_path, drop_x, drop_y,
                                            );
                                        }
                                        unsafe {
                                            windows::Win32::System::Com::CoUninitialize();
                                        }
                                    });
                                }
                            }
                        } else {
                            app.render_visual();
                        }
                    } else {
                        app.handle_pin_left_click(idx);
                    }
                }
                app.sync_hover_to_cursor();
                return LRESULT(0);
            }
            WM_MBUTTONUP => {
                if let Some(pin) = app.settings.pins.get(idx)
                    && !pin.is_separator()
                {
                    app.effects.trigger_launch_bounce(
                        idx,
                        app.settings.launch_effect,
                        app.reduced_motion,
                    );
                    app.start_animation();
                    shell::launch_pin(pin, None);
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                app.cancel_tooltip();
                let cmd = app
                    .tray
                    .show_pin_menu(app.settings.locked, app.last_removed.is_some());
                match cmd {
                    PIN_CMD_OPEN | PIN_CMD_LAUNCH_AGAIN => {
                        if let Some(pin) = app.settings.pins.get(idx) {
                            shell::launch_pin(pin, None);
                        }
                    }
                    PIN_CMD_EDIT => {
                        if !app.settings.locked {
                            app.open_settings(Some(idx), None);
                        }
                    }
                    PIN_CMD_REMOVE => {
                        // Right-click removal remains allowed even when the dock is locked.
                        if idx < app.settings.pins.len() {
                            let pin = app.settings.pins.remove(idx);
                            app.last_removed = Some(RemovedUndo { index: idx, pin });
                            app.persist_settings();
                            app.reload_icons();
                            app.relayout(true);
                            app.sync_settings_ui();
                        }
                    }
                    PIN_CMD_UNDO => {
                        if !app.settings.locked
                            && let Some(undo) = app.last_removed.take()
                        {
                            let ins = undo.index.min(app.settings.pins.len());
                            app.settings.pins.insert(ins, undo.pin);
                            app.persist_settings();
                            app.reload_icons();
                            app.relayout(true);
                            app.sync_settings_ui();
                        }
                    }
                    _ => {}
                }
                app.sync_hover_to_cursor();
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn overflow_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DockApp;
    if !ptr.is_null() && msg == WM_LBUTTONUP {
        let app = unsafe { &mut *ptr };
        if let Some(chosen) = app
            .tray
            .show_overflow_menu(&app.settings.pins, app.layout.visible_count)
            && let Some(pin) = app.settings.pins.get(chosen)
        {
            shell::launch_pin(pin, None);
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn gap_drop_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn drag_ghost_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
