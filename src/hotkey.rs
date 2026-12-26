use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};

pub const HOTKEY_ID_TOGGLE: i32 = 1;

pub struct GlobalHotkey {
    hwnd: HWND,
    registered: bool,
}

impl GlobalHotkey {
    pub fn new(hwnd: HWND) -> Self {
        Self {
            hwnd,
            registered: false,
        }
    }

    /// Registers a global hotkey without overriding another app's registration.
    /// Returns `Err(message)` if the shortcut is already in use.
    pub fn register(&mut self, mods: u32, vk: u32) -> Result<(), String> {
        self.unregister();
        if vk == 0 {
            return Ok(());
        }
        let ok = unsafe {
            RegisterHotKey(
                Some(self.hwnd),
                HOTKEY_ID_TOGGLE,
                HOT_KEY_MODIFIERS(mods),
                vk,
            )
        };
        if ok.is_ok() {
            self.registered = true;
            Ok(())
        } else {
            Err("Global hotkey is already in use by another app. Leaving existing registration untouched.".into())
        }
    }

    pub fn unregister(&mut self) {
        if self.registered {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_ID_TOGGLE);
            }
            self.registered = false;
        }
    }
}

impl Drop for GlobalHotkey {
    fn drop(&mut self) {
        self.unregister();
    }
}
