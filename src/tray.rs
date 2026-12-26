use std::ffi::OsStr;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, HICON, IDI_APPLICATION, LoadIconW,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SetForegroundWindow, TPM_BOTTOMALIGN,
    TPM_RETURNCMD, TPM_RIGHTALIGN, TrackPopupMenu,
};
use windows::core::PCWSTR;

pub const WM_APP_TRAY: u32 = 0x8000 + 10;

pub const CMD_SHOW_HIDE: usize = 1001;
pub const CMD_AUTO_HIDE_TOGGLE: usize = 1002;
pub const CMD_COMPARE_SINGLE_LAYER: usize = 1003;
pub const CMD_EXIT: usize = 1099;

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
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            hIcon: unsafe { LoadIconW(None, IDI_APPLICATION) }.unwrap_or(HICON::default()),
            ..Default::default()
        };
        let tip = to_wide("Personal Dock (Stage 1)");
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

    pub fn show_context_menu(
        &self,
        is_visible: bool,
        auto_hide_enabled: bool,
        single_layer_compare: bool,
    ) -> usize {
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return 0;
        };

        let show_label = to_wide(if is_visible { "Hide Dock" } else { "Show Dock" });
        let auto_label = to_wide("Auto-hide (Raw Input reveal)");
        let compare_label = to_wide("Stage 1: Single-layer click-through test");
        let exit_label = to_wide("Exit");

        unsafe {
            let _ = AppendMenuW(hmenu, MF_STRING, CMD_SHOW_HIDE, PCWSTR(show_label.as_ptr()));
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
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.remove();
    }
}
