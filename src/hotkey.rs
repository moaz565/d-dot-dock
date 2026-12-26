use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};

pub const HOTKEY_ID_TOGGLE: i32 = 1;

const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
const MOD_NOREPEAT: u32 = 0x4000;

pub const MOD_PRESETS: &[(&str, u32)] = &[
    ("Ctrl+Alt", MOD_CONTROL | MOD_ALT | MOD_NOREPEAT),
    ("Ctrl+Shift", MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT),
    ("Alt+Shift", MOD_ALT | MOD_SHIFT | MOD_NOREPEAT),
    ("Win+Alt", MOD_WIN | MOD_ALT | MOD_NOREPEAT),
    (
        "Ctrl+Alt+Shift",
        MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
    ),
];

pub fn mods_to_preset_index(mods: u32) -> usize {
    let masked = mods & (MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN);
    MOD_PRESETS
        .iter()
        .position(|(_, m)| (*m & (MOD_ALT | MOD_CONTROL | MOD_SHIFT | MOD_WIN)) == masked)
        .unwrap_or(0)
}

pub fn preset_index_to_mods(idx: usize) -> u32 {
    MOD_PRESETS
        .get(idx)
        .map(|(_, m)| *m)
        .unwrap_or(MOD_CONTROL | MOD_ALT | MOD_NOREPEAT)
}

pub fn vk_to_label(vk: u32) -> String {
    match vk {
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0xC0 => "`".to_string(),
        0x41..=0x5A | 0x30..=0x39 => (vk as u8 as char).to_string(),
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        _ => "Space".to_string(),
    }
}

pub fn parse_vk_label(s: &str) -> Option<u32> {
    let t = s.trim().to_ascii_uppercase();
    if t.is_empty() {
        return None;
    }
    match t.as_str() {
        "SPACE" => Some(0x20),
        "TAB" => Some(0x09),
        "`" | "TILDE" => Some(0xC0),
        _ if t.len() == 1 => {
            let b = t.as_bytes()[0];
            if b.is_ascii_alphanumeric() {
                Some(b as u32)
            } else {
                None
            }
        }
        _ if t.starts_with('F') => {
            let n: u32 = t[1..].parse().ok()?;
            if (1..=12).contains(&n) {
                Some(0x6F + n)
            } else {
                None
            }
        }
        _ => None,
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_labels_round_trip() {
        assert_eq!(parse_vk_label("Space"), Some(0x20));
        assert_eq!(vk_to_label(0x20), "Space");
        assert_eq!(parse_vk_label("d"), Some(0x44));
        assert_eq!(vk_to_label(0x44), "D");
        assert_eq!(parse_vk_label("F9"), Some(0x78));
        assert_eq!(vk_to_label(0x78), "F9");
        assert_eq!(parse_vk_label("invalid-key"), None);
    }
}
