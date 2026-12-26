use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{HANDLE, LPARAM, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// Refresh-rate-paced (`DwmFlush`) wakeable thread.
/// Sleeps on a kernel event with zero CPU and zero wakes whenever animations are settled.
pub struct FramePacer {
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    wake_event: usize,
    thread: Option<JoinHandle<()>>,
}

impl FramePacer {
    pub fn new(hwnd: windows::Win32::Foundation::HWND, tick_msg: u32) -> Self {
        let active = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let event = unsafe { CreateEventW(None, false, false, None) }.unwrap_or_default();
        let wake_event = event.0 as usize;
        let hwnd_raw = hwnd.0 as usize;

        let active_c = Arc::clone(&active);
        let stop_c = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let ev = HANDLE(wake_event as *mut _);
            while !stop_c.load(Ordering::Acquire) {
                if !active_c.load(Ordering::Acquire) {
                    unsafe {
                        let _ = WaitForSingleObject(ev, INFINITE);
                    }
                    continue;
                }
                // Wait for the compositor's next VSync / DWM frame boundary.
                let _ = unsafe { DwmFlush() };
                if stop_c.load(Ordering::Acquire) || !active_c.load(Ordering::Acquire) {
                    continue;
                }
                unsafe {
                    let _ = PostMessageW(
                        Some(windows::Win32::Foundation::HWND(hwnd_raw as *mut _)),
                        tick_msg,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });

        Self {
            active,
            stop,
            wake_event,
            thread: Some(thread),
        }
    }

    pub fn set_active(&self, active: bool) {
        let prev = self.active.swap(active, Ordering::AcqRel);
        if active && !prev {
            unsafe {
                let _ = SetEvent(HANDLE(self.wake_event as *mut _));
            }
        }
    }
}

impl Drop for FramePacer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.active.store(false, Ordering::Release);
        unsafe {
            let _ = SetEvent(HANDLE(self.wake_event as *mut _));
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(HANDLE(self.wake_event as *mut _));
        }
    }
}
