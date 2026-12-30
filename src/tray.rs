use crate::model::{DockEdge, PinItem};
use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IDI_APPLICATION, LoadIconW,
    MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SetForegroundWindow,
    TPM_BOTTOMALIGN, TPM_RETURNCMD, TPM_RIGHTALIGN, TrackPopupMenu,
};
use windows::core::PCWSTR;

pub const WM_APP_TRAY: u32 = 0x8000 + 10;

pub const CMD_SETTINGS: usize = 1000;
pub const CMD_ADD_ITEM: usize = 1001;
pub const CMD_ADD_SEPARATOR: usize = 1006;
pub const CMD_SHOW_HIDE: usize = 1002;
pub const CMD_LOCK_ITEMS: usize = 1003;
pub const CMD_AUTO_HIDE_TOGGLE: usize = 1004;
pub const CMD_COMPARE_SINGLE_LAYER: usize = 1005;
pub const CMD_EDGE_BOTTOM: usize = 1010;
pub const CMD_EDGE_TOP: usize = 1011;
pub const CMD_EDGE_LEFT: usize = 1012;
pub const CMD_EDGE_RIGHT: usize = 1013;
pub const CMD_EXIT: usize = 1099;

// Pin context menu commands
pub const PIN_CMD_OPEN: usize = 3001;
pub const PIN_CMD_LAUNCH_AGAIN: usize = 3002;
pub const PIN_CMD_EDIT: usize = 3003;
pub const PIN_CMD_REMOVE: usize = 3004;
pub const PIN_CMD_UNDO: usize = 3005;

pub const OVERFLOW_CMD_BASE: usize = 4000;
pub const WINDOW_CMD_BASE: usize = 5000;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub struct TrayIcon {
    hwnd: HWND,
    nid: NOTIFYICONDATAW,
    added: bool,
}

impl TrayIcon {
    pub fn new(hwnd: HWND) -> Self {
        // Load resource ID 1 (embedded via build.rs + assets/app.rc) for the tray icon,
        // falling back to the generic application icon if unavailable.
        let app_icon = unsafe {
            GetModuleHandleW(None)
                .ok()
                .and_then(|h| LoadIconW(Some(HINSTANCE::from(h)), PCWSTR(1usize as *const u16)).ok())
                .or_else(|| LoadIconW(None, IDI_APPLICATION).ok())
                .unwrap_or_default()
        };
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: app_icon,
            ..Default::default()
        };
        let tip = to_wide("D-Dot Dock");
        let len = tip.len().min(nid.szTip.len());
        nid.szTip[..len].copy_from_slice(&tip[..len]);

        let mut tray = Self {
            hwnd,
            nid,
            added: false,
        };
        tray.add();
        tray
    }

    pub fn add(&mut self) {
        self.added = unsafe { Shell_NotifyIconW(NIM_ADD, &self.nid) }.as_bool();
    }

    pub fn remove(&mut self) {
        if self.added {
            let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.nid) };
            self.added = false;
        }
    }

    /// Displays a non-intrusive warning balloon notification from the tray icon.
    pub fn show_warning_balloon(&self, title: &str, body: &str) {
        if !self.added {
            return;
        }
        let mut nid = self.nid;
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = NIIF_WARNING;
        nid.szInfoTitle.fill(0);
        nid.szInfo.fill(0);

        let title_w = to_wide(title);
        let t_len = title_w.len().min(nid.szInfoTitle.len().saturating_sub(1));
        nid.szInfoTitle[..t_len].copy_from_slice(&title_w[..t_len]);

        let body_w = to_wide(body);
        let b_len = body_w.len().min(nid.szInfo.len().saturating_sub(1));
        nid.szInfo[..b_len].copy_from_slice(&body_w[..b_len]);

        let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
    }

    pub fn show_context_menu(
        &self,
        is_visible: bool,
        locked: bool,
        auto_hide_enabled: bool,
        current_edge: DockEdge,
        single_layer_compare: bool,
    ) -> usize {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return 0;
        };
        let Ok(edge_menu) = (unsafe { CreatePopupMenu() }) else {
            let _ = unsafe { DestroyMenu(hmenu) };
            return 0;
        };

        for (edge, id) in [
            (DockEdge::Bottom, CMD_EDGE_BOTTOM),
            (DockEdge::Top, CMD_EDGE_TOP),
            (DockEdge::Left, CMD_EDGE_LEFT),
            (DockEdge::Right, CMD_EDGE_RIGHT),
        ] {
            let f = if current_edge == edge {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            unsafe {
                let _ = AppendMenuW(edge_menu, f, id, PCWSTR(to_wide(edge.label()).as_ptr()));
            }
        }

        let settings_label = to_wide("Settings");
        let add_label = to_wide("Add item...");
        let sep_label = to_wide("Add separator");
        let show_label = to_wide(if is_visible { "Hide" } else { "Show" });
        let lock_label = to_wide("Lock items");
        let edge_label = to_wide("Position");
        let auto_label = to_wide("Auto-hide (Raw Input reveal)");
        let compare_label = to_wide("Single-layer click-through test");
        let exit_label = to_wide("Exit");

        unsafe {
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                CMD_SETTINGS,
                PCWSTR(settings_label.as_ptr()),
            );
            let add_flag = if locked {
                MF_STRING | MF_GRAYED
            } else {
                MF_STRING
            };
            let _ = AppendMenuW(hmenu, add_flag, CMD_ADD_ITEM, PCWSTR(add_label.as_ptr()));
            let _ = AppendMenuW(
                hmenu,
                add_flag,
                CMD_ADD_SEPARATOR,
                PCWSTR(sep_label.as_ptr()),
            );
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_SHOW_HIDE, PCWSTR(show_label.as_ptr()));
            let lock_flag = if locked {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                lock_flag,
                CMD_LOCK_ITEMS,
                PCWSTR(lock_label.as_ptr()),
            );
            let _ = AppendMenuW(
                hmenu,
                MF_POPUP,
                edge_menu.0 as usize,
                PCWSTR(edge_label.as_ptr()),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let auto_flag = if auto_hide_enabled {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                auto_flag,
                CMD_AUTO_HIDE_TOGGLE,
                PCWSTR(auto_label.as_ptr()),
            );
            let cmp_flag = if single_layer_compare {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING | MF_UNCHECKED
            };
            let _ = AppendMenuW(
                hmenu,
                cmp_flag,
                CMD_COMPARE_SINGLE_LAYER,
                PCWSTR(compare_label.as_ptr()),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_EXIT, PCWSTR(exit_label.as_ptr()));
        }

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        let cmd = unsafe {
            TrackPopupMenu(
                hmenu,
                TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(hmenu) };
        cmd.0 as usize
    }

    pub fn show_pin_menu(&self, locked: bool, can_undo: bool) -> usize {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return 0;
        };

        let open_label = to_wide("Open");
        let again_label = to_wide("Launch again");
        let edit_label = to_wide("Edit...");
        let remove_label = to_wide("Remove from dock");
        let undo_label = to_wide("Undo last removal");

        unsafe {
            let _ = AppendMenuW(hmenu, MF_STRING, PIN_CMD_OPEN, PCWSTR(open_label.as_ptr()));
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                PIN_CMD_LAUNCH_AGAIN,
                PCWSTR(again_label.as_ptr()),
            );
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            let edit_flag = if locked {
                MF_STRING | MF_GRAYED
            } else {
                MF_STRING
            };
            let _ = AppendMenuW(hmenu, edit_flag, PIN_CMD_EDIT, PCWSTR(edit_label.as_ptr()));
            // Right-click "Remove from dock" stays enabled even when the dock is locked
            // (Lock only blocks adding, reordering, and dragging icons out).
            let _ = AppendMenuW(
                hmenu,
                MF_STRING,
                PIN_CMD_REMOVE,
                PCWSTR(remove_label.as_ptr()),
            );
            if can_undo && !locked {
                let _ = AppendMenuW(hmenu, MF_STRING, PIN_CMD_UNDO, PCWSTR(undo_label.as_ptr()));
            }
        }

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        let cmd = unsafe {
            TrackPopupMenu(
                hmenu,
                TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(hmenu) };
        cmd.0 as usize
    }

    pub fn show_overflow_menu(&self, pins: &[PinItem], start_idx: usize) -> Option<usize> {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return None;
        };
        for (i, pin) in pins.iter().enumerate().skip(start_idx) {
            let label = to_wide(&pin.label);
            unsafe {
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    OVERFLOW_CMD_BASE + i,
                    PCWSTR(label.as_ptr()),
                );
            }
        }
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        let cmd = unsafe {
            TrackPopupMenu(
                hmenu,
                TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(hmenu) };
        if cmd.0 as usize >= OVERFLOW_CMD_BASE {
            Some(cmd.0 as usize - OVERFLOW_CMD_BASE)
        } else {
            None
        }
    }

    pub fn show_window_picker_menu(&self, titles: &[String]) -> Option<usize> {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return None;
        };
        for (i, title) in titles.iter().enumerate() {
            let short = if title.chars().count() > 48 {
                let mut s: String = title.chars().take(45).collect();
                s.push_str("...");
                s
            } else {
                title.clone()
            };
            let label = to_wide(&short);
            unsafe {
                let _ = AppendMenuW(
                    hmenu,
                    MF_STRING,
                    WINDOW_CMD_BASE + i,
                    PCWSTR(label.as_ptr()),
                );
            }
        }
        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let _ = unsafe { SetForegroundWindow(self.hwnd) };
        let cmd = unsafe {
            TrackPopupMenu(
                hmenu,
                TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD,
                pt.x,
                pt.y,
                Some(0),
                self.hwnd,
                None,
            )
        };
        let _ = unsafe { DestroyMenu(hmenu) };
        if cmd.0 as usize >= WINDOW_CMD_BASE {
            Some(cmd.0 as usize - WINDOW_CMD_BASE)
        } else {
            None
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
    }
}
