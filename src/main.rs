#![windows_subsystem = "windows"]

mod app;
mod autostart;
mod cache;
mod config;
mod drag_drop;
mod effects;
mod hotkey;
mod model;
mod pacer;
mod raw_input;
mod render;
mod settings_ui;
mod shell;
mod tooltip;
mod tray;
mod windows_track;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoUninitialize};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, HWND_BROADCAST, MB_ICONERROR, MB_OK, MSG, MessageBoxW,
    PostMessageW, RegisterWindowMessageW, TranslateMessage,
};
use windows::core::PCWSTR;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn show_startup_error(msg: &str) {
    let title = to_wide("Personal Dock — Startup Error");
    let body = to_wide(msg);
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(body.as_ptr()),
            PCWSTR(title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

pub struct StartupFlags {
    pub start_hidden: bool,
    pub bench_startup: bool,
    pub seed_fixture: bool,
    pub open_settings: bool,
}

fn parse_args() -> StartupFlags {
    let mut flags = StartupFlags {
        start_hidden: false,
        bench_startup: false,
        seed_fixture: false,
        open_settings: false,
    };
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--hidden" => flags.start_hidden = true,
            "--bench-startup" => flags.bench_startup = true,
            "--seed-fixture" => flags.seed_fixture = true,
            "--settings" => flags.open_settings = true,
            _ => {}
        }
    }
    flags
}

fn main() {
    let flags = parse_args();

    // Per-monitor DPI awareness V2 before creating any windows.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    // Single instance per interactive user session.
    let mutex_name = to_wide("Local\\PersonalDock.SingleInstance");
    let wakeup_msg_name = to_wide("PersonalDock.ShowOrFocus");
    let wakeup_msg = unsafe { RegisterWindowMessageW(PCWSTR(wakeup_msg_name.as_ptr())) };

    let mutex: HANDLE = match unsafe { CreateMutexW(None, false, PCWSTR(mutex_name.as_ptr())) } {
        Ok(h) => h,
        Err(e) => {
            show_startup_error(&format!("Failed to create single-instance mutex: {e}"));
            return;
        }
    };

    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        if wakeup_msg != 0 {
            let _ = unsafe { PostMessageW(Some(HWND_BROADCAST), wakeup_msg, WPARAM(0), LPARAM(0)) };
        }
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(mutex) };
        return;
    }

    // OleInitialize implies STA COM and enables RegisterDragDrop / OLE drag-and-drop.
    let _ = COINIT_APARTMENTTHREADED;
    let ole_ok = unsafe { OleInitialize(None) }.is_ok();

    match app::DockApp::new(wakeup_msg, flags) {
        Ok(mut dock_app) => {
            let mut msg = MSG::default();
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                let _ = unsafe { TranslateMessage(&msg) };
                unsafe { DispatchMessageW(&msg) };
            }
            dock_app.cleanup();
        }
        Err(err) => {
            show_startup_error(&err);
        }
    }

    if ole_ok {
        unsafe { OleUninitialize() };
    } else {
        unsafe { CoUninitialize() };
    }
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(mutex) };
}
