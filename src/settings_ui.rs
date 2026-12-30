use crate::autostart;
use crate::config::{self, Settings};
use crate::drag_drop::{DropEvent, DropTargetKind, OleDropTarget};
use crate::hotkey;
use crate::model::{
    ClickEffect, DockEdge, HoverEffect, LaunchEffect, PinItem, PinKind, VisibilityMode,
};
use crate::shell::{self, InstalledApp, to_wide};
use std::sync::mpsc::Sender;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    COLOR_BTNFACE, CreateSolidBrush, DEFAULT_GUI_FONT, DeleteObject, GetStockObject, HBRUSH,
    InvalidateRect,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{IDropTarget, RegisterDragDrop, RevokeDragDrop};
use windows::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
use windows::Win32::UI::WindowsAndMessaging::{
    BM_GETCHECK, BM_SETCHECK, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING, CB_GETCURSEL,
    CB_SETCURSEL, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL,
    GWLP_USERDATA, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, LB_ADDSTRING,
    LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL, LBS_NOTIFY, LoadIconW, MB_ICONINFORMATION, MB_OK,
    MessageBoxW, RegisterClassW, SW_SHOW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowTextW, ShowWindow, WM_CLOSE, WM_COMMAND, WM_CREATE, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CAPTION, WS_CHILD, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
    WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::core::PCWSTR;

const IDC_LIST: i32 = 2001;
const IDC_ADD_FILE: i32 = 2002;
const IDC_ADD_FOLDER: i32 = 2003;
const IDC_ADD_APP: i32 = 2004;
const IDC_ADD_SEP: i32 = 2005;
const IDC_EDIT_LABEL: i32 = 2010;
const IDC_EDIT_TARGET: i32 = 2011;
const IDC_EDIT_ARGS: i32 = 2012;
const IDC_EDIT_WORKDIR: i32 = 2013;
const IDC_EDIT_ICON: i32 = 2014;
const IDC_BROWSE_ICON: i32 = 2015;
const IDC_SAVE_PIN: i32 = 2016;
const IDC_REMOVE_PIN: i32 = 2017;
const IDC_MOVE_UP: i32 = 2018;
const IDC_MOVE_DOWN: i32 = 2019;
const IDC_UNDO: i32 = 2020;
const IDC_LOCK: i32 = 2021;
const IDC_OPEN_FOLDER: i32 = 2022;
const IDC_STATUS: i32 = 2024;

// Stage 3 appearance & effects controls
const IDC_EDGE: i32 = 2030;
const IDC_HOVER_EFF: i32 = 2031;
const IDC_CLICK_EFF: i32 = 2032;
const IDC_LAUNCH_EFF: i32 = 2033;
const IDC_ICON_SIZE: i32 = 2034;
const IDC_GAP_SIZE: i32 = 2035;
const IDC_MAX_ZOOM: i32 = 2036;
const IDC_APPLY_PREFS: i32 = 2037;
const IDC_VIS_MODE: i32 = 2038;
const IDC_AUTOSTART: i32 = 2039;
const IDC_ANIM_SPEED: i32 = 2040;
const IDC_REVEAL_DWELL: i32 = 2041;
const IDC_HIDE_DELAY: i32 = 2042;
const IDC_HOTKEY_ENABLED: i32 = 2043;
const IDC_HOTKEY_MODS: i32 = 2044;
const IDC_HOTKEY_KEY: i32 = 2045;
const IDC_EDGE_GAP: i32 = 2046;
const IDC_DOT_COLOR_SWATCH: i32 = 2047;
const IDC_DOT_COLOR_BTN: i32 = 2048;
const WM_APP_AUTOSTART_QUERY: u32 = 0x8000 + 41;
const WM_APP_AUTOSTART_SET_DONE: u32 = 0x8000 + 42;

const IDC_APP_LIST: i32 = 2101;
const IDC_APP_OK: i32 = 2102;
const IDC_APP_CANCEL: i32 = 2103;

pub enum SettingsCommand {
    AddPin(PinItem),
    UpdatePin {
        index: usize,
        pin: PinItem,
    },
    RemovePin(usize),
    MovePin {
        from: usize,
        to: usize,
    },
    UndoRemove,
    SetLocked(bool),
    UpdateAppearance {
        edge: DockEdge,
        hover_effect: HoverEffect,
        click_effect: ClickEffect,
        launch_effect: LaunchEffect,
        visibility_mode: VisibilityMode,
        icon_dip: f32,
        gap_dip: f32,
        edge_margin_dip: f32,
        indicator_color: String,
        max_zoom: f32,
        anim_speed_ms: u32,
        reveal_dwell_ms: u32,
        hide_delay_ms: u32,
        hotkey_enabled: bool,
        hotkey_mods: u32,
        hotkey_vk: u32,
    },
    Closed,
}

pub struct SettingsWindow {
    hwnd: HWND,
    list: HWND,
    lbl_edit: HWND,
    tgt_edit: HWND,
    args_edit: HWND,
    wdir_edit: HWND,
    icon_edit: HWND,
    lock_chk: HWND,
    autostart_chk: HWND,
    edge_cb: HWND,
    hover_cb: HWND,
    click_cb: HWND,
    launch_cb: HWND,
    vis_cb: HWND,
    size_edit: HWND,
    gap_edit: HWND,
    edge_gap_lbl: HWND,
    edge_gap_edit: HWND,
    dot_color_swatch: HWND,
    dot_color_brush: HBRUSH,
    dot_color: String,
    custom_colors: [COLORREF; 16],
    zoom_edit: HWND,
    anim_edit: HWND,
    reveal_edit: HWND,
    hide_edit: HWND,
    hk_chk: HWND,
    hk_mods_cb: HWND,
    hk_key_edit: HWND,
    status: HWND,
    _drop_target: Option<IDropTarget>,
    pins_snapshot: Vec<PinItem>,
    locked: bool,
    autostart_known: Option<bool>,
    can_undo: bool,
    selected: Option<usize>,
    cmd_tx: Sender<SettingsCommand>,
    notify_hwnd: HWND,
    notify_msg: u32,
}

impl SettingsWindow {
    #[allow(clippy::too_many_arguments)]
    pub fn open(
        settings: &Settings,
        can_undo: bool,
        notice: Option<&str>,
        cmd_tx: Sender<SettingsCommand>,
        drop_tx: Sender<DropEvent>,
        notify_hwnd: HWND,
        notify_msg: u32,
        drop_msg: u32,
    ) -> Option<Box<Self>> {
        let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }.ok()?.into();
        let class_name = to_wide("DDotDock.Settings");
        let app_icon = unsafe { LoadIconW(Some(hinst), PCWSTR(1usize as *const u16)) }.unwrap_or_default();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(settings_wnd_proc),
            hInstance: hinst,
            hIcon: app_icon,
            hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut _),
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        let atom = unsafe { RegisterClassW(&wc) };
        if atom == 0
            && unsafe { windows::Win32::Foundation::GetLastError() }
                != windows::Win32::Foundation::ERROR_CLASS_ALREADY_EXISTS
        {
            return None;
        }

        // Tool window style: keeps Settings out of taskbar and Alt+Tab while still accepting focus.
        // Created hidden first, populated, then shown so it never flashes blank.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                PCWSTR(class_name.as_ptr()),
                PCWSTR(to_wide("D-Dot Dock — Settings").as_ptr()),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
                160,
                80,
                700,
                635,
                None,
                None,
                Some(hinst),
                None,
            )
        }
        .ok()?;

        let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };

        let mk_ctrl = |class: &str,
                       text: &str,
                       style: u32,
                       x: i32,
                       y: i32,
                       w: i32,
                       h: i32,
                       id: i32|
         -> HWND {
            let ex = if class == "EDIT" || class == "LISTBOX" {
                windows::Win32::UI::WindowsAndMessaging::WS_EX_CLIENTEDGE
            } else {
                Default::default()
            };
            let hw = unsafe {
                CreateWindowExW(
                    ex,
                    PCWSTR(to_wide(class).as_ptr()),
                    PCWSTR(to_wide(text).as_ptr()),
                    windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
                    x,
                    y,
                    w,
                    h,
                    Some(hwnd),
                    Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                        id as isize as *mut _,
                    )),
                    Some(hinst),
                    None,
                )
            }
            .unwrap_or_default();
            unsafe {
                SendMessageW(
                    hw,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
            hw
        };

        let base = (WS_CHILD | WS_VISIBLE).0;
        // Caption makes it explicit that shortcuts can be dropped straight into the pins list.
        mk_ctrl(
            "STATIC",
            "Pins — drop shortcuts here to pin:",
            base,
            16,
            14,
            245,
            18,
            0,
        );
        let list = mk_ctrl(
            "LISTBOX",
            "",
            base | WS_BORDER.0 | WS_VSCROLL.0 | WS_TABSTOP.0 | LBS_NOTIFY as u32,
            16,
            34,
            245,
            322,
            IDC_LIST,
        );

        mk_ctrl(
            "BUTTON",
            "Add File...",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            16,
            366,
            78,
            28,
            IDC_ADD_FILE,
        );
        mk_ctrl(
            "BUTTON",
            "Add Folder...",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            99,
            366,
            80,
            28,
            IDC_ADD_FOLDER,
        );
        mk_ctrl(
            "BUTTON",
            "Add App...",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            184,
            366,
            77,
            28,
            IDC_ADD_APP,
        );

        mk_ctrl(
            "BUTTON",
            "Move Up",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            16,
            400,
            78,
            26,
            IDC_MOVE_UP,
        );
        mk_ctrl(
            "BUTTON",
            "Move Down",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            99,
            400,
            80,
            26,
            IDC_MOVE_DOWN,
        );
        mk_ctrl(
            "BUTTON",
            "Undo Remove",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            184,
            400,
            77,
            26,
            IDC_UNDO,
        );

        // Separate drop zone removed: the pins listbox itself is now the OLE drop target.
        mk_ctrl(
            "BUTTON",
            "Add Separator",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            16,
            434,
            245,
            28,
            IDC_ADD_SEP,
        );

        // Right column: pin editor
        mk_ctrl("STATIC", "Label:", base, 280, 20, 85, 20, 0);
        let lbl_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            370,
            16,
            300,
            24,
            IDC_EDIT_LABEL,
        );
        mk_ctrl("STATIC", "Target / AUMID:", base, 280, 52, 85, 20, 0);
        let tgt_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            370,
            48,
            300,
            24,
            IDC_EDIT_TARGET,
        );
        mk_ctrl("STATIC", "Arguments:", base, 280, 84, 85, 20, 0);
        let args_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            370,
            80,
            300,
            24,
            IDC_EDIT_ARGS,
        );
        mk_ctrl("STATIC", "Work Dir:", base, 280, 116, 85, 20, 0);
        let wdir_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            370,
            112,
            300,
            24,
            IDC_EDIT_WORKDIR,
        );
        mk_ctrl("STATIC", "Custom Icon:", base, 280, 148, 85, 20, 0);
        let icon_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            370,
            144,
            224,
            24,
            IDC_EDIT_ICON,
        );
        mk_ctrl(
            "BUTTON",
            "Browse...",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            600,
            143,
            70,
            26,
            IDC_BROWSE_ICON,
        );

        mk_ctrl(
            "BUTTON",
            "Save Changes",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            370,
            180,
            110,
            28,
            IDC_SAVE_PIN,
        );
        mk_ctrl(
            "BUTTON",
            "Remove Pin",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            490,
            180,
            100,
            28,
            IDC_REMOVE_PIN,
        );

        // Appearance & effects section
        mk_ctrl("STATIC", "Edge:", base, 280, 228, 70, 20, 0);
        let edge_cb = mk_ctrl(
            "COMBOBOX",
            "",
            base | CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            355,
            224,
            110,
            120,
            IDC_EDGE,
        );
        for lbl in ["Bottom", "Top", "Left", "Right"] {
            unsafe {
                SendMessageW(
                    edge_cb,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(to_wide(lbl).as_ptr() as isize)),
                );
            }
        }

        mk_ctrl("STATIC", "Hover:", base, 480, 228, 55, 20, 0);
        let hover_cb = mk_ctrl(
            "COMBOBOX",
            "",
            base | CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            540,
            224,
            130,
            120,
            IDC_HOVER_EFF,
        );
        for lbl in ["None", "Magnify", "Swing"] {
            unsafe {
                SendMessageW(
                    hover_cb,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(to_wide(lbl).as_ptr() as isize)),
                );
            }
        }

        mk_ctrl("STATIC", "Click:", base, 280, 262, 70, 20, 0);
        let click_cb = mk_ctrl(
            "COMBOBOX",
            "",
            base | CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            355,
            258,
            110,
            100,
            IDC_CLICK_EFF,
        );
        for lbl in ["None", "Bounce"] {
            unsafe {
                SendMessageW(
                    click_cb,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(to_wide(lbl).as_ptr() as isize)),
                );
            }
        }

        mk_ctrl("STATIC", "Launch:", base, 480, 262, 55, 20, 0);
        let launch_cb = mk_ctrl(
            "COMBOBOX",
            "",
            base | CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            540,
            258,
            130,
            100,
            IDC_LAUNCH_EFF,
        );
        for lbl in ["None", "Bounce"] {
            unsafe {
                SendMessageW(
                    launch_cb,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(to_wide(lbl).as_ptr() as isize)),
                );
            }
        }

        mk_ctrl("STATIC", "Icon DIP:", base, 280, 298, 65, 20, 0);
        let size_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            350,
            294,
            52,
            24,
            IDC_ICON_SIZE,
        );
        mk_ctrl("STATIC", "Gap:", base, 415, 298, 35, 20, 0);
        let gap_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            452,
            294,
            48,
            24,
            IDC_GAP_SIZE,
        );
        mk_ctrl("STATIC", "Zoom:", base, 512, 298, 42, 20, 0);
        let zoom_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            558,
            294,
            52,
            24,
            IDC_MAX_ZOOM,
        );

        mk_ctrl("STATIC", "Anim ms:", base, 280, 330, 58, 20, 0);
        let anim_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            342,
            326,
            52,
            24,
            IDC_ANIM_SPEED,
        );
        mk_ctrl("STATIC", "Reveal ms:", base, 405, 330, 65, 20, 0);
        let reveal_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            474,
            326,
            52,
            24,
            IDC_REVEAL_DWELL,
        );
        mk_ctrl("STATIC", "Hide ms:", base, 536, 330, 56, 20, 0);
        let hide_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            596,
            326,
            56,
            24,
            IDC_HIDE_DELAY,
        );

        let hk_chk = mk_ctrl(
            "BUTTON",
            "Hotkey:",
            base | BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            280,
            362,
            72,
            24,
            IDC_HOTKEY_ENABLED,
        );
        let hk_mods_cb = mk_ctrl(
            "COMBOBOX",
            "",
            base | CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            356,
            360,
            120,
            140,
            IDC_HOTKEY_MODS,
        );
        for (lbl, _) in hotkey::MOD_PRESETS {
            unsafe {
                SendMessageW(
                    hk_mods_cb,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(to_wide(lbl).as_ptr() as isize)),
                );
            }
        }
        mk_ctrl("STATIC", "Key:", base, 490, 364, 34, 20, 0);
        let hk_key_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            526,
            360,
            80,
            24,
            IDC_HOTKEY_KEY,
        );

        let edge_gap_lbl = mk_ctrl("STATIC", "Bottom edge gap:", base, 280, 396, 114, 20, 0);
        let edge_gap_edit = mk_ctrl(
            "EDIT",
            "",
            base | WS_BORDER.0 | WS_TABSTOP.0,
            396,
            392,
            44,
            24,
            IDC_EDGE_GAP,
        );
        mk_ctrl("STATIC", "Dot color:", base, 454, 396, 62, 20, 0);
        let dot_color_swatch = mk_ctrl(
            "STATIC",
            "",
            base | WS_BORDER.0,
            518,
            392,
            44,
            24,
            IDC_DOT_COLOR_SWATCH,
        );
        mk_ctrl(
            "BUTTON",
            "Pick Color...",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            570,
            391,
            100,
            26,
            IDC_DOT_COLOR_BTN,
        );

        mk_ctrl(
            "BUTTON",
            "Apply Appearance & Effects",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            280,
            430,
            200,
            28,
            IDC_APPLY_PREFS,
        );
        mk_ctrl(
            "BUTTON",
            "Open Settings Folder",
            base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            495,
            430,
            175,
            28,
            IDC_OPEN_FOLDER,
        );

        let lock_chk = mk_ctrl(
            "BUTTON",
            "Lock items",
            base | BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            280,
            472,
            110,
            24,
            IDC_LOCK,
        );
        let autostart_chk = mk_ctrl(
            "BUTTON",
            "Start at sign-in",
            base | BS_AUTOCHECKBOX as u32 | WS_TABSTOP.0,
            400,
            472,
            130,
            24,
            IDC_AUTOSTART,
        );
        mk_ctrl("STATIC", "Mode:", base, 534, 476, 38, 20, 0);
        let vis_cb = mk_ctrl(
            "COMBOBOX",
            "",
            base | CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            574,
            472,
            96,
            100,
            IDC_VIS_MODE,
        );
        for lbl in ["Always", "Auto-hide", "Dodge"] {
            unsafe {
                SendMessageW(
                    vis_cb,
                    CB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(to_wide(lbl).as_ptr() as isize)),
                );
            }
        }

        let status = mk_ctrl(
            "STATIC",
            notice.unwrap_or("Ready. Closing Settings does not exit the dock."),
            base,
            280,
            512,
            390,
            70,
            IDC_STATUS,
        );

        // Register OLE drag-and-drop directly on the pins listbox so users can drop
        // shortcuts into the list itself instead of a separate tiny drop box.
        let dt: IDropTarget = OleDropTarget::new(
            DropTargetKind::SettingsAddZone,
            drop_tx,
            notify_hwnd,
            drop_msg,
        )
        .into();
        let dt_opt = if unsafe { RegisterDragDrop(list, &dt) }.is_ok() {
            Some(dt)
        } else {
            None
        };

        let init_rgb = config::parse_hex_color(&settings.indicator_color)
            .unwrap_or([255, 255, 255]);
        let dot_color_brush = unsafe {
            CreateSolidBrush(COLORREF(
                u32::from(init_rgb[0])
                    | (u32::from(init_rgb[1]) << 8)
                    | (u32::from(init_rgb[2]) << 16),
            ))
        };

        let mut win = Box::new(Self {
            hwnd,
            list,
            lbl_edit,
            tgt_edit,
            args_edit,
            wdir_edit,
            icon_edit,
            lock_chk,
            autostart_chk,
            edge_cb,
            hover_cb,
            click_cb,
            launch_cb,
            vis_cb,
            size_edit,
            gap_edit,
            edge_gap_lbl,
            edge_gap_edit,
            dot_color_swatch,
            dot_color_brush,
            dot_color: config::format_hex_color(init_rgb),
            custom_colors: [COLORREF(0x00FF_FFFF); 16],
            zoom_edit,
            anim_edit,
            reveal_edit,
            hide_edit,
            hk_chk,
            hk_mods_cb,
            hk_key_edit,
            status,
            _drop_target: dt_opt,
            pins_snapshot: settings.pins.clone(),
            locked: settings.locked,
            autostart_known: None,
            can_undo,
            selected: None,
            cmd_tx,
            notify_hwnd,
            notify_msg,
        });

        win.sync_state(settings, can_undo);
        let ptr: *mut SettingsWindow = &mut *win;
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
        }

        // Query Task Scheduler off the UI thread so Settings opens instantaneously.
        let hwnd_raw = hwnd.0 as usize;
        std::thread::spawn(move || {
            let enabled = autostart::is_enabled();
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(HWND(hwnd_raw as *mut _)),
                    WM_APP_AUTOSTART_QUERY,
                    WPARAM(usize::from(enabled)),
                    LPARAM(0),
                );
            }
        });
        Some(win)
    }

    pub fn focus(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    pub fn select_index(&mut self, idx: usize) {
        if idx < self.pins_snapshot.len() {
            self.selected = Some(idx);
            unsafe {
                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(idx)), Some(LPARAM(0)));
            }
            self.populate_fields(idx);
        }
    }

    pub fn set_status(&self, msg: &str) {
        unsafe {
            let _ = SetWindowTextW(self.status, PCWSTR(to_wide(msg).as_ptr()));
        }
    }

    pub fn sync_state(&mut self, settings: &Settings, can_undo: bool) {
        self.pins_snapshot = settings.pins.clone();
        self.locked = settings.locked;
        self.can_undo = can_undo;

        unsafe {
            SendMessageW(self.list, LB_RESETCONTENT, Some(WPARAM(0)), Some(LPARAM(0)));
            for p in &self.pins_snapshot {
                let tag = if p.kind == PinKind::PackagedApp {
                    "[App] "
                } else {
                    ""
                };
                let text = to_wide(&format!("{tag}{}", p.label));
                SendMessageW(
                    self.list,
                    LB_ADDSTRING,
                    Some(WPARAM(0)),
                    Some(LPARAM(text.as_ptr() as isize)),
                );
            }
            SendMessageW(
                self.lock_chk,
                BM_SETCHECK,
                Some(WPARAM(usize::from(settings.locked))),
                Some(LPARAM(0)),
            );
            if let Some(enabled) = self.autostart_known {
                SendMessageW(
                    self.autostart_chk,
                    BM_SETCHECK,
                    Some(WPARAM(usize::from(enabled))),
                    Some(LPARAM(0)),
                );
            }
            let v_idx = match settings.visibility_mode {
                VisibilityMode::Always => 0,
                VisibilityMode::AutoHide => 1,
                VisibilityMode::Dodge => 2,
            };
            SendMessageW(
                self.vis_cb,
                CB_SETCURSEL,
                Some(WPARAM(v_idx)),
                Some(LPARAM(0)),
            );
            SendMessageW(
                self.edge_cb,
                CB_SETCURSEL,
                Some(WPARAM(settings.edge.as_index())),
                Some(LPARAM(0)),
            );
            let h_idx = match settings.hover_effect {
                HoverEffect::None => 0,
                HoverEffect::Magnify => 1,
                HoverEffect::Swing => 2,
            };
            SendMessageW(
                self.hover_cb,
                CB_SETCURSEL,
                Some(WPARAM(h_idx)),
                Some(LPARAM(0)),
            );
            SendMessageW(
                self.click_cb,
                CB_SETCURSEL,
                Some(WPARAM(usize::from(
                    settings.click_effect == ClickEffect::Bounce,
                ))),
                Some(LPARAM(0)),
            );
            SendMessageW(
                self.launch_cb,
                CB_SETCURSEL,
                Some(WPARAM(usize::from(
                    settings.launch_effect == LaunchEffect::Bounce,
                ))),
                Some(LPARAM(0)),
            );
            let _ = SetWindowTextW(
                self.size_edit,
                PCWSTR(to_wide(&format!("{:.0}", settings.icon_dip)).as_ptr()),
            );
            let _ = SetWindowTextW(
                self.gap_edit,
                PCWSTR(to_wide(&format!("{:.0}", settings.gap_dip)).as_ptr()),
            );
            let _ = SetWindowTextW(
                self.edge_gap_lbl,
                PCWSTR(to_wide(&format!("{} edge gap:", settings.edge.label())).as_ptr()),
            );
            let _ = SetWindowTextW(
                self.edge_gap_edit,
                PCWSTR(to_wide(&format!("{:.0}", settings.edge_margin_dip)).as_ptr()),
            );
            self.set_dot_color(&settings.indicator_color);
            let _ = SetWindowTextW(
                self.zoom_edit,
                PCWSTR(to_wide(&format!("{:.2}", settings.max_zoom)).as_ptr()),
            );
            let _ = SetWindowTextW(
                self.anim_edit,
                PCWSTR(to_wide(&settings.anim_speed_ms.to_string()).as_ptr()),
            );
            let _ = SetWindowTextW(
                self.reveal_edit,
                PCWSTR(to_wide(&settings.reveal_dwell_ms.to_string()).as_ptr()),
            );
            let _ = SetWindowTextW(
                self.hide_edit,
                PCWSTR(to_wide(&settings.hide_delay_ms.to_string()).as_ptr()),
            );
            SendMessageW(
                self.hk_chk,
                BM_SETCHECK,
                Some(WPARAM(usize::from(settings.hotkey_enabled))),
                Some(LPARAM(0)),
            );
            SendMessageW(
                self.hk_mods_cb,
                CB_SETCURSEL,
                Some(WPARAM(hotkey::mods_to_preset_index(settings.hotkey_mods))),
                Some(LPARAM(0)),
            );
            let _ = SetWindowTextW(
                self.hk_key_edit,
                PCWSTR(to_wide(&hotkey::vk_to_label(settings.hotkey_vk)).as_ptr()),
            );
        }

        if let Some(sel) = self.selected
            && sel < self.pins_snapshot.len()
        {
            unsafe {
                SendMessageW(self.list, LB_SETCURSEL, Some(WPARAM(sel)), Some(LPARAM(0)));
            }
            self.populate_fields(sel);
        } else if !self.pins_snapshot.is_empty() {
            self.select_index(0);
        } else {
            self.selected = None;
            self.clear_fields();
        }
    }

    fn populate_fields(&self, idx: usize) {
        if let Some(p) = self.pins_snapshot.get(idx) {
            unsafe {
                let _ = SetWindowTextW(self.lbl_edit, PCWSTR(to_wide(&p.label).as_ptr()));
                let src = if p.kind == PinKind::PackagedApp {
                    &p.aumid
                } else {
                    &p.target
                };
                let _ = SetWindowTextW(self.tgt_edit, PCWSTR(to_wide(src).as_ptr()));
                let _ = SetWindowTextW(self.args_edit, PCWSTR(to_wide(&p.args).as_ptr()));
                let _ = SetWindowTextW(self.wdir_edit, PCWSTR(to_wide(&p.work_dir).as_ptr()));
                let _ = SetWindowTextW(self.icon_edit, PCWSTR(to_wide(&p.icon_override).as_ptr()));
            }
        }
    }

    fn clear_fields(&self) {
        unsafe {
            let empty = to_wide("");
            for h in [
                self.lbl_edit,
                self.tgt_edit,
                self.args_edit,
                self.wdir_edit,
                self.icon_edit,
            ] {
                let _ = SetWindowTextW(h, PCWSTR(empty.as_ptr()));
            }
        }
    }

    fn send(&self, cmd: SettingsCommand) {
        let _ = self.cmd_tx.send(cmd);
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                Some(self.notify_hwnd),
                self.notify_msg,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    /// Updates the cached indicator color hex and recreates the swatch brush so
    /// `WM_CTLCOLORSTATIC` paints the new color immediately.
    fn set_dot_color(&mut self, hex: &str) {
        let rgb = config::parse_hex_color(hex).unwrap_or([255, 255, 255]);
        self.dot_color = config::format_hex_color(rgb);
        let colorref = COLORREF(
            u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16),
        );
        unsafe {
            let new_brush = CreateSolidBrush(colorref);
            if !self.dot_color_brush.0.is_null() {
                let _ = DeleteObject(self.dot_color_brush.into());
            }
            self.dot_color_brush = new_brush;
            let _ = InvalidateRect(Some(self.dot_color_swatch), None, true);
        }
    }

    pub fn close_and_cleanup(&mut self) {
        if self._drop_target.take().is_some() {
            let _ = unsafe { RevokeDragDrop(self.list) };
        }
        if !self.dot_color_brush.0.is_null() {
            let _ = unsafe { DeleteObject(self.dot_color_brush.into()) };
            self.dot_color_brush = HBRUSH::default();
        }
        if !self.hwnd.0.is_null() {
            unsafe {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

impl Drop for SettingsWindow {
    fn drop(&mut self) {
        self.close_and_cleanup();
    }
}

fn get_edit_text(hwnd: HWND) -> String {
    let len = unsafe { GetWindowTextLengthW(hwnd) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let got = unsafe { GetWindowTextW(hwnd, &mut buf) };
    String::from_utf16_lossy(&buf[..got as usize])
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_CREATE {
        return LRESULT(0);
    }
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut SettingsWindow;
    if !ptr.is_null() {
        let win = unsafe { &mut *ptr };
        match msg {
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == IDC_LIST && code == 1 {
                    let sel = unsafe {
                        SendMessageW(win.list, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0
                    };
                    if sel >= 0 {
                        win.selected = Some(sel as usize);
                        win.populate_fields(sel as usize);
                    }
                    return LRESULT(0);
                }
                if id == IDC_EDGE && code == 1 {
                    let e_idx = unsafe {
                        SendMessageW(win.edge_cb, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0
                    }
                    .max(0) as usize;
                    let edge = DockEdge::from_index(e_idx);
                    unsafe {
                        let _ = SetWindowTextW(
                            win.edge_gap_lbl,
                            PCWSTR(to_wide(&format!("{} edge gap:", edge.label())).as_ptr()),
                        );
                    }
                    return LRESULT(0);
                }

                match id {
                    IDC_ADD_FILE => {
                        if win.locked {
                            win.set_status("Dock is locked. Unlock to add items.");
                            return LRESULT(0);
                        }
                        if let Some(p) = shell::pick_file(hwnd, false) {
                            let label = config::derive_label(&p, "");
                            win.send(SettingsCommand::AddPin(PinItem::new_path(label, p)));
                            win.set_status("Added file/shortcut pin.");
                        }
                    }
                    IDC_ADD_FOLDER => {
                        if win.locked {
                            win.set_status("Dock is locked. Unlock to add items.");
                            return LRESULT(0);
                        }
                        if let Some(p) = shell::pick_folder(hwnd) {
                            let label = config::derive_label(&p, "");
                            win.send(SettingsCommand::AddPin(PinItem::new_path(label, p)));
                            win.set_status("Added folder pin.");
                        }
                    }
                    IDC_ADD_APP => {
                        if win.locked {
                            win.set_status("Dock is locked. Unlock to add items.");
                            return LRESULT(0);
                        }
                        let apps = shell::enumerate_installed_apps_on_demand();
                        if apps.is_empty() {
                            unsafe {
                                let _ = MessageBoxW(
                                    Some(hwnd),
                                    PCWSTR(
                                        to_wide("No installed apps found in shell:AppsFolder.")
                                            .as_ptr(),
                                    ),
                                    PCWSTR(to_wide("Add App").as_ptr()),
                                    MB_OK | MB_ICONINFORMATION,
                                );
                            }
                        } else if let Some(chosen) = show_app_picker_modal(hwnd, &apps) {
                            win.send(SettingsCommand::AddPin(PinItem::new_packaged_app(
                                chosen.label,
                                chosen.aumid,
                            )));
                            win.set_status("Added packaged app pin.");
                        }
                    }
                    IDC_ADD_SEP => {
                        if win.locked {
                            win.set_status("Dock is locked. Unlock to add separators.");
                            return LRESULT(0);
                        }
                        win.send(SettingsCommand::AddPin(PinItem::new_separator()));
                        win.set_status("Added separator — drag it on the dock to position it.");
                    }
                    IDC_BROWSE_ICON => {
                        if let Some(p) = shell::pick_file(hwnd, true) {
                            unsafe {
                                let _ = SetWindowTextW(win.icon_edit, PCWSTR(to_wide(&p).as_ptr()));
                            }
                        }
                    }
                    IDC_SAVE_PIN => {
                        if win.locked {
                            win.set_status("Dock is locked. Unlock to edit items.");
                            return LRESULT(0);
                        }
                        if let Some(idx) = win.selected
                            && let Some(mut pin) = win.pins_snapshot.get(idx).cloned()
                        {
                            pin.label = get_edit_text(win.lbl_edit);
                            let tgt = get_edit_text(win.tgt_edit);
                            if pin.kind == PinKind::PackagedApp {
                                pin.aumid = tgt;
                            } else {
                                pin.target = tgt;
                            }
                            pin.args = get_edit_text(win.args_edit);
                            pin.work_dir = get_edit_text(win.wdir_edit);
                            pin.icon_override = get_edit_text(win.icon_edit);
                            win.send(SettingsCommand::UpdatePin { index: idx, pin });
                            win.set_status("Saved pin changes.");
                        }
                    }
                    IDC_REMOVE_PIN => {
                        if !win.locked
                            && let Some(idx) = win.selected
                        {
                            win.send(SettingsCommand::RemovePin(idx));
                            win.set_status("Removed pin (Undo Remove available).");
                        }
                    }
                    IDC_MOVE_UP => {
                        if !win.locked
                            && let Some(idx) = win.selected
                            && idx > 0
                        {
                            win.selected = Some(idx - 1);
                            win.send(SettingsCommand::MovePin {
                                from: idx,
                                to: idx - 1,
                            });
                        }
                    }
                    IDC_MOVE_DOWN => {
                        if !win.locked
                            && let Some(idx) = win.selected
                            && idx + 1 < win.pins_snapshot.len()
                        {
                            win.selected = Some(idx + 1);
                            win.send(SettingsCommand::MovePin {
                                from: idx,
                                to: idx + 1,
                            });
                        }
                    }
                    IDC_UNDO => {
                        if !win.locked && win.can_undo {
                            win.send(SettingsCommand::UndoRemove);
                            win.set_status("Restored last removed pin.");
                        }
                    }
                    IDC_LOCK => {
                        let checked = unsafe {
                            SendMessageW(
                                win.lock_chk,
                                BM_GETCHECK,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        } == 1;
                        win.send(SettingsCommand::SetLocked(checked));
                    }
                    IDC_AUTOSTART => {
                        let checked = unsafe {
                            SendMessageW(
                                win.autostart_chk,
                                BM_GETCHECK,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        } == 1;
                        win.set_status("Updating Task Scheduler...");
                        let hwnd_raw = hwnd.0 as usize;
                        std::thread::spawn(move || {
                            let ok = autostart::set_enabled(checked).is_ok();
                            let actual = autostart::is_enabled();
                            unsafe {
                                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                                    Some(HWND(hwnd_raw as *mut _)),
                                    WM_APP_AUTOSTART_SET_DONE,
                                    WPARAM(usize::from(actual)),
                                    LPARAM(isize::from(ok)),
                                );
                            }
                        });
                    }
                    IDC_DOT_COLOR_BTN => {
                        let rgb = config::parse_hex_color(&win.dot_color)
                            .unwrap_or([255, 255, 255]);
                        let initial = COLORREF(
                            u32::from(rgb[0])
                                | (u32::from(rgb[1]) << 8)
                                | (u32::from(rgb[2]) << 16),
                        );
                        let mut cc = CHOOSECOLORW {
                            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
                            hwndOwner: hwnd,
                            rgbResult: initial,
                            lpCustColors: win.custom_colors.as_mut_ptr(),
                            Flags: CC_FULLOPEN | CC_RGBINIT,
                            ..Default::default()
                        };
                        if unsafe { ChooseColorW(&mut cc) }.as_bool() {
                            let raw = cc.rgbResult.0;
                            let picked = [
                                (raw & 0xFF) as u8,
                                ((raw >> 8) & 0xFF) as u8,
                                ((raw >> 16) & 0xFF) as u8,
                            ];
                            let hex = config::format_hex_color(picked);
                            win.set_dot_color(&hex);
                            win.set_status(&format!(
                                "Indicator dot color set to {hex}. Click Apply Appearance & Effects to save."
                            ));
                        }
                    }
                    IDC_APPLY_PREFS => {
                        let e_idx = unsafe {
                            SendMessageW(
                                win.edge_cb,
                                CB_GETCURSEL,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        }
                        .max(0) as usize;
                        let h_idx = unsafe {
                            SendMessageW(
                                win.hover_cb,
                                CB_GETCURSEL,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        };
                        let c_idx = unsafe {
                            SendMessageW(
                                win.click_cb,
                                CB_GETCURSEL,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        };
                        let l_idx = unsafe {
                            SendMessageW(
                                win.launch_cb,
                                CB_GETCURSEL,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        };
                        let icon_dip = get_edit_text(win.size_edit)
                            .trim()
                            .parse::<f32>()
                            .unwrap_or(48.0)
                            .clamp(24.0, 96.0);
                        let gap_dip = get_edit_text(win.gap_edit)
                            .trim()
                            .parse::<f32>()
                            .unwrap_or(8.0)
                            .clamp(0.0, 32.0);
                        let edge_margin_dip = get_edit_text(win.edge_gap_edit)
                            .trim()
                            .parse::<f32>()
                            .unwrap_or(0.0)
                            .clamp(0.0, 64.0);
                        let max_zoom = get_edit_text(win.zoom_edit)
                            .trim()
                            .parse::<f32>()
                            .unwrap_or(1.4)
                            .clamp(1.0, 2.2);
                        let anim_speed_ms = get_edit_text(win.anim_edit)
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(160)
                            .clamp(60, 600);
                        let reveal_dwell_ms = get_edit_text(win.reveal_edit)
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(250)
                            .clamp(50, 2000);
                        let hide_delay_ms = get_edit_text(win.hide_edit)
                            .trim()
                            .parse::<u32>()
                            .unwrap_or(600)
                            .clamp(100, 5000);
                        let hotkey_enabled = unsafe {
                            SendMessageW(win.hk_chk, BM_GETCHECK, Some(WPARAM(0)), Some(LPARAM(0)))
                                .0
                        } == 1;
                        let hm_idx = unsafe {
                            SendMessageW(
                                win.hk_mods_cb,
                                CB_GETCURSEL,
                                Some(WPARAM(0)),
                                Some(LPARAM(0)),
                            )
                            .0
                        }
                        .max(0) as usize;
                        let hotkey_mods = hotkey::preset_index_to_mods(hm_idx);
                        let key_text = get_edit_text(win.hk_key_edit);
                        let hotkey_vk = match hotkey::parse_vk_label(&key_text) {
                            Some(vk) => vk,
                            None => {
                                win.set_status(
                                    "Invalid hotkey key. Use Space, Tab, `, A-Z, 0-9, or F1-F12.",
                                );
                                return LRESULT(0);
                            }
                        };
                        let hover_effect = match h_idx {
                            0 => HoverEffect::None,
                            2 => HoverEffect::Swing,
                            _ => HoverEffect::Magnify,
                        };
                        let click_effect = if c_idx == 0 {
                            ClickEffect::None
                        } else {
                            ClickEffect::Bounce
                        };
                        let launch_effect = if l_idx == 0 {
                            LaunchEffect::None
                        } else {
                            LaunchEffect::Bounce
                        };
                        let v_idx = unsafe {
                            SendMessageW(win.vis_cb, CB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0)))
                                .0
                        };
                        let visibility_mode = match v_idx {
                            1 => VisibilityMode::AutoHide,
                            2 => VisibilityMode::Dodge,
                            _ => VisibilityMode::Always,
                        };
                        win.send(SettingsCommand::UpdateAppearance {
                            edge: DockEdge::from_index(e_idx),
                            hover_effect,
                            click_effect,
                            launch_effect,
                            visibility_mode,
                            icon_dip,
                            gap_dip,
                            edge_margin_dip,
                            indicator_color: win.dot_color.clone(),
                            max_zoom,
                            anim_speed_ms,
                            reveal_dwell_ms,
                            hide_delay_ms,
                            hotkey_enabled,
                            hotkey_mods,
                            hotkey_vk,
                        });
                        win.set_status("Applied appearance & effects.");
                    }
                    IDC_OPEN_FOLDER => shell::open_folder(&config::settings_dir()),
                    _ => {}
                }
                return LRESULT(0);
            }
            WM_APP_AUTOSTART_QUERY => {
                let enabled = wparam.0 != 0;
                win.autostart_known = Some(enabled);
                unsafe {
                    SendMessageW(
                        win.autostart_chk,
                        BM_SETCHECK,
                        Some(WPARAM(usize::from(enabled))),
                        Some(LPARAM(0)),
                    );
                }
                return LRESULT(0);
            }
            WM_APP_AUTOSTART_SET_DONE => {
                let actual = wparam.0 != 0;
                let ok = lparam.0 != 0;
                win.autostart_known = Some(actual);
                unsafe {
                    SendMessageW(
                        win.autostart_chk,
                        BM_SETCHECK,
                        Some(WPARAM(usize::from(actual))),
                        Some(LPARAM(0)),
                    );
                }
                if ok {
                    win.set_status(if actual {
                        "Start at sign-in enabled (Task Scheduler)."
                    } else {
                        "Start at sign-in removed."
                    });
                } else {
                    win.set_status("Task Scheduler denied registration.");
                }
                return LRESULT(0);
            }
            WM_CTLCOLORSTATIC => {
                // Paint the indicator dot color preview swatch with its cached solid brush.
                let ctrl = HWND(lparam.0 as *mut _);
                if ctrl == win.dot_color_swatch && !win.dot_color_brush.0.is_null() {
                    return LRESULT(win.dot_color_brush.0 as isize);
                }
            }
            WM_CLOSE => {
                win.send(SettingsCommand::Closed);
                return LRESULT(0);
            }
            WM_DESTROY => return LRESULT(0),
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

struct PickerState {
    done: bool,
    selected: Option<usize>,
    list: HWND,
}

fn show_app_picker_modal(owner: HWND, apps: &[InstalledApp]) -> Option<InstalledApp> {
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }.ok()?.into();
    let cls = to_wide("DDotDock.AppPicker");
    let app_icon = unsafe { LoadIconW(Some(hinst), PCWSTR(1usize as *const u16)) }.unwrap_or_default();
    let wc = WNDCLASSW {
        lpfnWndProc: Some(picker_wnd_proc),
        hInstance: hinst,
        hIcon: app_icon,
        hbrBackground: HBRUSH((COLOR_BTNFACE.0 + 1) as isize as *mut _),
        lpszClassName: PCWSTR(cls.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassW(&wc) };

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            PCWSTR(cls.as_ptr()),
            PCWSTR(to_wide("Select Installed App").as_ptr()),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            240,
            180,
            420,
            460,
            Some(owner),
            None,
            Some(hinst),
            None,
        )
    }
    .ok()?;

    let font = unsafe { GetStockObject(DEFAULT_GUI_FONT) };
    let base = (WS_CHILD | WS_VISIBLE).0;
    let list = unsafe {
        CreateWindowExW(
            windows::Win32::UI::WindowsAndMessaging::WS_EX_CLIENTEDGE,
            PCWSTR(to_wide("LISTBOX").as_ptr()),
            PCWSTR::null(),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                base | WS_BORDER.0 | WS_VSCROLL.0 | WS_TABSTOP.0 | LBS_NOTIFY as u32,
            ),
            12,
            12,
            380,
            360,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                IDC_APP_LIST as isize as *mut _,
            )),
            Some(hinst),
            None,
        )
    }
    .ok()?;
    let ok_btn = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(to_wide("BUTTON").as_ptr()),
            PCWSTR(to_wide("Add").as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            ),
            222,
            382,
            80,
            28,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                IDC_APP_OK as isize as *mut _,
            )),
            Some(hinst),
            None,
        )
    }
    .ok()?;
    let cancel_btn = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(to_wide("BUTTON").as_ptr()),
            PCWSTR(to_wide("Cancel").as_ptr()),
            windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(
                base | BS_PUSHBUTTON as u32 | WS_TABSTOP.0,
            ),
            312,
            382,
            80,
            28,
            Some(hwnd),
            Some(windows::Win32::UI::WindowsAndMessaging::HMENU(
                IDC_APP_CANCEL as isize as *mut _,
            )),
            Some(hinst),
            None,
        )
    }
    .ok()?;

    unsafe {
        for h in [list, ok_btn, cancel_btn] {
            SendMessageW(
                h,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        for app in apps {
            let label = to_wide(&app.label);
            SendMessageW(
                list,
                LB_ADDSTRING,
                Some(WPARAM(0)),
                Some(LPARAM(label.as_ptr() as isize)),
            );
        }
    }

    let mut state = PickerState {
        done: false,
        selected: None,
        list,
    };
    unsafe {
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut state as *mut _ as isize);
    }

    let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
    while !state.done
        && unsafe { windows::Win32::UI::WindowsAndMessaging::GetMessageW(&mut msg, None, 0, 0) }
            .as_bool()
    {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::TranslateMessage(&msg);
            windows::Win32::UI::WindowsAndMessaging::DispatchMessageW(&msg);
        }
    }
    let _ = unsafe { DestroyWindow(hwnd) };
    state.selected.and_then(|i| apps.get(i).cloned())
}

unsafe extern "system" fn picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PickerState;
    if !ptr.is_null() {
        let st = unsafe { &mut *ptr };
        match msg {
            WM_COMMAND => {
                let id = (wparam.0 & 0xFFFF) as i32;
                let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
                if id == IDC_APP_OK || (id == IDC_APP_LIST && code == 2) {
                    let sel = unsafe {
                        SendMessageW(st.list, LB_GETCURSEL, Some(WPARAM(0)), Some(LPARAM(0))).0
                    };
                    if sel >= 0 {
                        st.selected = Some(sel as usize);
                        st.done = true;
                    }
                    return LRESULT(0);
                } else if id == IDC_APP_CANCEL {
                    st.done = true;
                    return LRESULT(0);
                }
            }
            WM_CLOSE => {
                st.done = true;
                return LRESULT(0);
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
