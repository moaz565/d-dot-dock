use crate::StartupFlags;
use crate::model::{
    DockLayout, DockMetrics, PinItem, benchmark_fixture_pins, compute_bottom_layout,
};
use crate::raw_input;
use crate::render::BgraImage;
use crate::shell;
use crate::tray::{
    CMD_AUTO_HIDE_TOGGLE, CMD_COMPARE_SINGLE_LAYER, CMD_EXIT, CMD_SHOW_HIDE, TrayIcon, WM_APP_TRAY,
};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use windows::Win32::Foundation::{COLORREF, FILETIME, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HGDIOBJ,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA, GetCursorPos,
    GetWindowLongPtrW, HWND_TOPMOST, KillTimer, LWA_ALPHA, PostQuitMessage, RegisterClassW,
    RegisterWindowMessageW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW,
    SetWindowPos, ULW_ALPHA, UpdateLayeredWindow, WM_CREATE, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_INPUT, WM_LBUTTONUP, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

const TIMER_REVEAL_DWELL: usize = 1;
const REVEAL_DWELL_MS: u32 = 250;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub struct DockApp {
    visual_hwnd: HWND,
    hit_hwnds: Vec<HWND>,
    tray: TrayIcon,
    pins: Vec<PinItem>,
    icons_raw: Vec<BgraImage>,
    shadow_cache: BgraImage,
    metrics: DockMetrics,
    layout: DockLayout,
    dpi: u32,
    visible: bool,
    auto_hide: bool,
    manual_hide: bool,
    raw_input_active: bool,
    dwell_timer_active: bool,
    single_layer_compare: bool,
    taskbar_created_msg: u32,
    wakeup_msg: u32,
    bench_startup: bool,
    bench_logged: bool,
}

impl DockApp {
    pub fn new(wakeup_msg: u32, flags: StartupFlags) -> Result<Box<Self>, ()> {
        let hinstance = unsafe { GetModuleHandleW(None) }.map_err(|_| ())?;
        let visual_class = to_wide("PersonalDock.Visual");
        let hit_class = to_wide("PersonalDock.HitTarget");

        let wc_visual = WNDCLASSW {
            lpfnWndProc: Some(visual_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(visual_class.as_ptr()),
            ..Default::default()
        };
        let wc_hit = WNDCLASSW {
            lpfnWndProc: Some(hit_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: PCWSTR(hit_class.as_ptr()),
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc_visual);
            RegisterClassW(&wc_hit);
        }

        let dpi = unsafe { GetDpiForSystem() }.max(96);
        let metrics = DockMetrics::default();
        let pins = benchmark_fixture_pins();
        let work_area = shell::primary_work_area();
        let auto_tb = shell::is_auto_hide_taskbar_bottom();
        let layout = compute_bottom_layout(pins.len(), work_area, dpi, metrics, auto_tb);

        let taskbar_msg_name = to_wide("TaskbarCreated");
        let taskbar_created_msg =
            unsafe { RegisterWindowMessageW(PCWSTR(taskbar_msg_name.as_ptr())) };

        // Load high-res shell icons (up to peak zoomed pixel size).
        let peak_px = ((layout.icon_px as f32) * metrics.max_zoom).ceil() as i32;
        let icons_raw: Vec<BgraImage> = pins
            .iter()
            .enumerate()
            .map(|(i, p)| shell::load_shell_icon(&p.target, peak_px, i as u32))
            .collect();
        let shadow_cache =
            BgraImage::soft_shadow(layout.icon_px as u32, layout.shadow_pad_px as u32);

        let ex_visual =
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
        let visual_hwnd = unsafe {
            CreateWindowExW(
                ex_visual,
                PCWSTR(visual_class.as_ptr()),
                PCWSTR(to_wide("Personal Dock").as_ptr()),
                WS_POPUP,
                layout.visual_rect.left,
                layout.visual_rect.top,
                layout.visual_rect.width(),
                layout.visual_rect.height(),
                None,
                None,
                Some(hinstance.into()),
                None,
            )
        }
        .map_err(|_| ())?;

        let tray = TrayIcon::new(visual_hwnd);

        let mut app = Box::new(Self {
            visual_hwnd,
            hit_hwnds: Vec::with_capacity(pins.len()),
            tray,
            pins,
            icons_raw,
            shadow_cache,
            metrics,
            layout,
            dpi,
            visible: !flags.start_hidden,
            auto_hide: flags.start_hidden,
            manual_hide: false,
            raw_input_active: false,
            dwell_timer_active: false,
            single_layer_compare: false,
            taskbar_created_msg,
            wakeup_msg,
            bench_startup: flags.bench_startup,
            bench_logged: false,
        });

        let app_ptr: *mut DockApp = &mut *app;
        unsafe {
            SetWindowLongPtrW(visual_hwnd, GWLP_USERDATA, app_ptr as isize);
        }

        // Create tiny near-invisible hit windows strictly over each pin icon.
        for (idx, rect) in app.layout.hit_rects.iter().enumerate() {
            let ex_hit = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
            let hit = unsafe {
                CreateWindowExW(
                    ex_hit,
                    PCWSTR(hit_class.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    rect.width(),
                    rect.height(),
                    None,
                    None,
                    Some(hinstance.into()),
                    None,
                )
            }
            .map_err(|_| ())?;

            unsafe {
                // Alpha = 1/255: visually invisible, still hit-testable by Windows.
                let _ = SetLayeredWindowAttributes(hit, COLORREF(0), 1, LWA_ALPHA);
                SetWindowLongPtrW(hit, GWLP_USERDATA, app_ptr as isize);
                SetWindowLongPtrW(
                    hit,
                    windows::Win32::UI::WindowsAndMessaging::GWL_ID,
                    idx as isize,
                );
            }
            app.hit_hwnds.push(hit);
        }

        app.render_visual();
        app.apply_visibility();
        Ok(app)
    }

    pub fn render_visual(&mut self) {
        let w = self.layout.visual_rect.width().max(1) as u32;
        let h = self.layout.visual_rect.height().max(1) as u32;
        let mut canvas = BgraImage::new(w, h);

        for (idx, hit) in self.layout.hit_rects.iter().enumerate() {
            let rel_x = hit.left - self.layout.visual_rect.left;
            let rel_y = hit.top - self.layout.visual_rect.top;
            let pad = self.layout.shadow_pad_px;
            canvas.blit_over(&self.shadow_cache, rel_x - pad, rel_y - pad);

            let icon = self.icons_raw[idx]
                .resize_bilinear(self.layout.icon_px as u32, self.layout.icon_px as u32);
            canvas.blit_over(&icon, rel_x, rel_y);
        }

        let hdc_screen = unsafe { windows::Win32::Graphics::Gdi::GetDC(None) };
        let hdc_mem = unsafe { CreateCompatibleDC(Some(hdc_screen)) };

        let bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut core::ffi::c_void = null_mut();
        if let Ok(dib) =
            unsafe { CreateDIBSection(Some(hdc_mem), &bi, DIB_RGB_COLORS, &mut bits, None, 0) }
        {
            if !bits.is_null() {
                unsafe { canvas.copy_to_dib(bits) };
                let old = unsafe { SelectObject(hdc_mem, HGDIOBJ(dib.0)) };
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
                        Some(hdc_mem),
                        Some(&pt_src),
                        COLORREF(0),
                        Some(&blend),
                        ULW_ALPHA,
                    )
                };
                let _ = unsafe { SelectObject(hdc_mem, old) };
            }
            let _ = unsafe { DeleteObject(HGDIOBJ(dib.0)) };
        }

        let _ = unsafe { DeleteDC(hdc_mem) };
        let _ = unsafe { windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen) };

        if self.bench_startup && !self.bench_logged {
            self.bench_logged = true;
            log_startup_timing();
        }
    }

    fn apply_visibility(&mut self) {
        if self.visible {
            self.cancel_dwell_timer();
            if self.raw_input_active {
                raw_input::unregister_mouse_sink();
                self.raw_input_active = false;
            }
            unsafe {
                let _ = SetWindowPos(
                    self.visual_hwnd,
                    Some(HWND_TOPMOST),
                    self.layout.visual_rect.left,
                    self.layout.visual_rect.top,
                    self.layout.visual_rect.width(),
                    self.layout.visual_rect.height(),
                    SWP_NOACTIVATE,
                );
                let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(
                    self.visual_hwnd,
                    SW_SHOWNOACTIVATE,
                );
            }
            for (idx, hit) in self.hit_hwnds.iter().enumerate() {
                let r = self.layout.hit_rects[idx];
                unsafe {
                    let _ = SetWindowPos(
                        *hit,
                        Some(HWND_TOPMOST),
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
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(*hit, show_cmd);
                }
            }
        } else {
            unsafe {
                let _ =
                    windows::Win32::UI::WindowsAndMessaging::ShowWindow(self.visual_hwnd, SW_HIDE);
            }
            for hit in &self.hit_hwnds {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(*hit, SW_HIDE);
                }
            }
            if self.auto_hide && !self.manual_hide && !self.raw_input_active {
                self.raw_input_active = raw_input::register_mouse_sink(self.visual_hwnd);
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

    fn relayout(&mut self) {
        self.dpi = unsafe { GetDpiForSystem() }.max(96);
        let work = shell::primary_work_area();
        let auto_tb = shell::is_auto_hide_taskbar_bottom();
        self.layout = compute_bottom_layout(self.pins.len(), work, self.dpi, self.metrics, auto_tb);
        self.shadow_cache =
            BgraImage::soft_shadow(self.layout.icon_px as u32, self.layout.shadow_pad_px as u32);
        self.render_visual();
        self.apply_visibility();
    }

    fn handle_raw_input(&mut self) {
        if self.visible || !self.auto_hide || self.manual_hide {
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
                        REVEAL_DWELL_MS,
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

    pub fn cleanup(&mut self) {
        self.cancel_dwell_timer();
        if self.raw_input_active {
            raw_input::unregister_mouse_sink();
            self.raw_input_active = false;
        }
        self.tray.remove();
        for hit in self.hit_hwnds.drain(..) {
            let _ = unsafe { DestroyWindow(hit) };
        }
        if !self.visual_hwnd.0.is_null() {
            let _ = unsafe { DestroyWindow(self.visual_hwnd) };
            self.visual_hwnd = HWND(null_mut());
        }
    }
}

fn log_startup_timing() {
    let mut create = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut create,
            &mut exit,
            &mut kernel,
            &mut user,
        )
    };
    if ok.is_err() {
        return;
    }
    let now = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    let ft_to_u64 = |ft: FILETIME| ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
    let elapsed_ms = ft_to_u64(now).saturating_sub(ft_to_u64(create)) as f64 / 10_000.0;
    let out = format!("startup_to_first_present_ms={elapsed_ms:.2}\n");
    let path = std::env::temp_dir().join("personal-dock-bench.txt");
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
            app.visible = true;
            app.apply_visibility();
            return LRESULT(0);
        }

        match msg {
            WM_APP_TRAY => {
                let evt = (lparam.0 as u32) & 0xFFFF;
                if evt == WM_RBUTTONUP || evt == 0x007B
                /* WM_CONTEXTMENU */
                {
                    let cmd = app.tray.show_context_menu(
                        app.visible,
                        app.auto_hide,
                        app.single_layer_compare,
                    );
                    match cmd {
                        CMD_SHOW_HIDE => {
                            app.visible = !app.visible;
                            app.manual_hide = !app.visible;
                            app.apply_visibility();
                        }
                        CMD_AUTO_HIDE_TOGGLE => {
                            app.auto_hide = !app.auto_hide;
                            if app.auto_hide {
                                app.manual_hide = false;
                                app.visible = false;
                            } else {
                                app.manual_hide = false;
                                app.visible = true;
                            }
                            app.apply_visibility();
                        }
                        CMD_COMPARE_SINGLE_LAYER => {
                            app.toggle_single_layer_compare();
                        }
                        CMD_EXIT => {
                            app.cleanup();
                            unsafe { PostQuitMessage(0) };
                        }
                        _ => {}
                    }
                } else if evt == WM_LBUTTONUP {
                    app.manual_hide = false;
                    app.visible = true;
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
                if !app.visible && app.auto_hide && !app.manual_hide {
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
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                app.relayout();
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
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut DockApp;
    if !ptr.is_null() {
        let app = unsafe { &mut *ptr };
        let idx =
            unsafe { GetWindowLongPtrW(hwnd, windows::Win32::UI::WindowsAndMessaging::GWL_ID) }
                as usize;

        match msg {
            WM_LBUTTONUP => {
                if let Some(pin) = app.pins.get(idx) {
                    shell::launch_target(&pin.target, &pin.args);
                }
                return LRESULT(0);
            }
            WM_RBUTTONUP => {
                let cmd = app.tray.show_context_menu(
                    app.visible,
                    app.auto_hide,
                    app.single_layer_compare,
                );
                if cmd == CMD_EXIT {
                    app.cleanup();
                    unsafe { PostQuitMessage(0) };
                } else if cmd == CMD_SHOW_HIDE {
                    app.visible = !app.visible;
                    app.manual_hide = !app.visible;
                    app.apply_visibility();
                } else if cmd == CMD_AUTO_HIDE_TOGGLE {
                    app.auto_hide = !app.auto_hide;
                    app.visible = !app.auto_hide;
                    app.manual_hide = false;
                    app.apply_visibility();
                } else if cmd == CMD_COMPARE_SINGLE_LAYER {
                    app.toggle_single_layer_compare();
                }
                return LRESULT(0);
            }
            _ => {}
        }
    }
    let _ = null::<u8>();
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
