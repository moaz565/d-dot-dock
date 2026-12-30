use crate::model::{
    ClickEffect, DockEdge, HoverEffect, LaunchEffect, PinItem, PinKind, VisibilityMode,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const CURRENT_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_INDICATOR_COLOR: &str = "#FFFFFF";

/// Parses a `#RRGGBB` or `RRGGBB` hex string into `[r, g, b]`.
pub fn parse_hex_color(s: &str) -> Option<[u8; 3]> {
    let hex = s.trim().strip_prefix('#').unwrap_or_else(|| s.trim());
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

/// Formats `[r, g, b]` as uppercase `#RRGGBB` for config persistence.
pub fn format_hex_color(rgb: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub schema_version: u32,
    pub edge: DockEdge,
    pub icon_dip: f32,
    pub gap_dip: f32,
    pub edge_margin_dip: f32,
    /// Hex RGB color (e.g. `"#FFFFFF"`) used for the running-app indicator dot.
    pub indicator_color: String,
    pub max_zoom: f32,
    pub anim_speed_ms: u32,
    pub hover_effect: HoverEffect,
    pub click_effect: ClickEffect,
    pub launch_effect: LaunchEffect,
    pub visibility_mode: VisibilityMode,
    pub reveal_dwell_ms: u32,
    pub hide_delay_ms: u32,
    pub locked: bool,
    pub auto_hide: bool,
    pub hotkey_enabled: bool,
    pub hotkey_vk: u32,
    pub hotkey_mods: u32,
    pub pins: Vec<PinItem>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            edge: DockEdge::Bottom,
            icon_dip: 48.0,
            gap_dip: 8.0,
            edge_margin_dip: 0.0,
            indicator_color: DEFAULT_INDICATOR_COLOR.to_string(),
            max_zoom: 1.4,
            anim_speed_ms: 160,
            hover_effect: HoverEffect::Magnify,
            click_effect: ClickEffect::Bounce,
            launch_effect: LaunchEffect::Bounce,
            visibility_mode: VisibilityMode::Always,
            reveal_dwell_ms: 250,
            hide_delay_ms: 600,
            locked: false,
            auto_hide: false,
            hotkey_enabled: true,
            hotkey_vk: 0x20,
            hotkey_mods: 0x0002 | 0x0001 | 0x4000,
            pins: Vec::new(),
        }
    }
}

impl Settings {
    pub fn validate(&mut self) {
        self.icon_dip = self.icon_dip.clamp(24.0, 96.0);
        self.gap_dip = self.gap_dip.clamp(0.0, 32.0);
        self.edge_margin_dip = self.edge_margin_dip.clamp(0.0, 64.0);
        // Normalize invalid or lowercase indicator hex strings so rendering and UI stay in sync.
        self.indicator_color = match parse_hex_color(&self.indicator_color) {
            Some(rgb) => format_hex_color(rgb),
            None => DEFAULT_INDICATOR_COLOR.to_string(),
        };
        self.max_zoom = self.max_zoom.clamp(1.0, 2.2);
        self.anim_speed_ms = self.anim_speed_ms.clamp(60, 600);
        self.reveal_dwell_ms = self.reveal_dwell_ms.clamp(50, 2000);
        self.hide_delay_ms = self.hide_delay_ms.clamp(100, 5000);

        self.pins.retain(|p| !p.id.trim().is_empty());
        for pin in &mut self.pins {
            if pin.label.trim().is_empty() {
                pin.label = derive_label(&pin.target, &pin.aumid);
            }
            if pin.kind == PinKind::PackagedApp && pin.aumid.is_empty() && !pin.target.is_empty() {
                pin.aumid = pin.target.clone();
            }
        }
    }
}

pub fn derive_label(target: &str, aumid: &str) -> String {
    if !target.is_empty() {
        if let Some(stem) = Path::new(target).file_stem().and_then(|s| s.to_str())
            && !stem.is_empty()
        {
            return stem.to_string();
        }
        return target.to_string();
    }
    if !aumid.is_empty() {
        return aumid.rsplit('!').next().unwrap_or(aumid).to_string();
    }
    "Item".to_string()
}

/// Copies a directory tree (`settings.toml`, `icons/`, `shortcuts/`) non-destructively
/// when migrating from the previous `PersonalDock` app-data folder to `D-Dot Dock`.
fn copy_dir_if_missing(src: &Path, dst: &Path) {
    let Ok(entries) = fs::read_dir(src) else {
        return;
    };
    let _ = fs::create_dir_all(dst);
    for entry in entries.flatten() {
        let s = entry.path();
        let d = dst.join(entry.file_name());
        if s.is_dir() {
            copy_dir_if_missing(&s, &d);
        } else if !d.exists() {
            let _ = fs::copy(&s, &d);
        }
    }
}

pub fn settings_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let current = base.join("D-Dot Dock");
    let legacy = base.join("PersonalDock");
    // Preserve existing user pins/icons/shortcuts on first launch after the rename.
    static MIGRATED: std::sync::Once = std::sync::Once::new();
    MIGRATED.call_once(|| {
        if !current.join("settings.toml").exists() && legacy.join("settings.toml").exists() {
            copy_dir_if_missing(&legacy, &current);
        }
    });
    current
}

pub fn settings_path() -> PathBuf {
    settings_dir().join("settings.toml")
}

pub fn icons_store_dir() -> PathBuf {
    settings_dir().join("icons")
}

pub fn shortcuts_store_dir() -> PathBuf {
    settings_dir().join("shortcuts")
}

#[derive(Debug, Clone)]
pub struct LoadOutcome {
    pub settings: Settings,
    pub read_only_future_schema: bool,
    pub notice: Option<String>,
}

/// Loads settings from `path` with backup recovery and newer-schema protection.
pub fn load_settings_from(path: &Path) -> LoadOutcome {
    let bak_path = path.with_extension("toml.bak");

    let Ok(raw) = fs::read_to_string(path) else {
        if path.exists() {
            // Unreadable or non-UTF8 file: preserve it and try backup.
            let preserved = preserve_corrupt(path);
            if let Some(bak) = try_parse_valid(&bak_path) {
                return LoadOutcome {
                    settings: bak,
                    read_only_future_schema: false,
                    notice: Some(format!(
                        "Settings file was unreadable (saved as {}). Recovered from backup.",
                        preserved
                    )),
                };
            }
            return LoadOutcome {
                settings: Settings::default(),
                read_only_future_schema: false,
                notice: Some(format!(
                    "Settings file was unreadable (saved as {}). Using defaults.",
                    preserved
                )),
            };
        }
        return LoadOutcome {
            settings: Settings::default(),
            read_only_future_schema: false,
            notice: None,
        };
    };

    // Peek schema_version first so we never misinterpret or overwrite a newer schema.
    if let Ok(table) = raw.parse::<toml::Table>()
        && let Some(ver) = table.get("schema_version").and_then(|v| v.as_integer())
        && ver > CURRENT_SCHEMA_VERSION as i64
    {
        return LoadOutcome {
            settings: Settings::default(),
            read_only_future_schema: true,
            notice: Some(format!(
                "Settings file uses newer schema version {ver} (this build supports {CURRENT_SCHEMA_VERSION}). The file will NOT be overwritten."
            )),
        };
    }

    match toml::from_str::<Settings>(&raw) {
        Ok(mut s) => {
            s.schema_version = CURRENT_SCHEMA_VERSION;
            s.validate();
            LoadOutcome {
                settings: s,
                read_only_future_schema: false,
                notice: None,
            }
        }
        Err(_) => {
            let preserved = preserve_corrupt(path);
            if let Some(bak) = try_parse_valid(&bak_path) {
                LoadOutcome {
                    settings: bak,
                    read_only_future_schema: false,
                    notice: Some(format!(
                        "Settings file was corrupt (preserved as {}). Recovered from backup.",
                        preserved
                    )),
                }
            } else {
                LoadOutcome {
                    settings: Settings::default(),
                    read_only_future_schema: false,
                    notice: Some(format!(
                        "Settings file was corrupt (preserved as {}). Using safe defaults.",
                        preserved
                    )),
                }
            }
        }
    }
}

fn try_parse_valid(path: &Path) -> Option<Settings> {
    let raw = fs::read_to_string(path).ok()?;
    let mut s = toml::from_str::<Settings>(&raw).ok()?;
    if s.schema_version > CURRENT_SCHEMA_VERSION {
        return None;
    }
    s.schema_version = CURRENT_SCHEMA_VERSION;
    s.validate();
    Some(s)
}

fn preserve_corrupt(path: &Path) -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = format!("settings.toml.corrupt-{ts}");
    let dest = path.with_file_name(&name);
    let _ = fs::copy(path, &dest);
    name
}

/// Atomically writes settings: temp file in same dir -> flush -> keep known-good `.bak` -> replace.
/// Refuses to overwrite if `read_only_future_schema` is true.
pub fn save_settings_to(
    path: &Path,
    settings: &Settings,
    read_only_future_schema: bool,
) -> std::io::Result<()> {
    if read_only_future_schema {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut clean = settings.clone();
    clean.schema_version = CURRENT_SCHEMA_VERSION;
    clean.validate();

    let encoded = toml::to_string_pretty(&clean)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;

    let tmp_path = path.with_extension("toml.tmp");
    let bak_path = path.with_extension("toml.bak");

    {
        let mut f = File::create(&tmp_path)?;
        f.write_all(encoded.as_bytes())?;
        f.sync_all()?;
    }

    // Back up existing valid file before replacing.
    if path.exists() && try_parse_valid(path).is_some() {
        let _ = fs::copy(path, &bak_path);
    }

    // Replace existing atomically on Windows.
    if let Err(e) = replace_file_atomic(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

fn replace_file_atomic(tmp: &Path, dest: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;

    let tmp_w: Vec<u16> = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dest
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    unsafe {
        MoveFileExW(
            PCWSTR(tmp_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|e| std::io::Error::other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!("nexus_dock_test_{name}_{ts}"));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn round_trip_and_backup_creation() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("settings.toml");
        let mut s = Settings::default();
        s.pins
            .push(PinItem::new_path("Notepad", "C:\\Windows\\notepad.exe"));
        s.pins.push(PinItem::new_path(
            "Espaço Unicode 日本語",
            "C:\\Users\\Test\\file with spaces.txt",
        ));

        save_settings_to(&path, &s, false).unwrap();
        assert!(path.exists());

        // Second save should create a known-good backup.
        s.locked = true;
        save_settings_to(&path, &s, false).unwrap();
        assert!(path.with_extension("toml.bak").exists());

        let loaded = load_settings_from(&path);
        assert!(!loaded.read_only_future_schema);
        assert!(loaded.notice.is_none());
        assert!(loaded.settings.locked);
        assert_eq!(loaded.settings.pins.len(), 2);
        assert_eq!(loaded.settings.pins[1].label, "Espaço Unicode 日本語");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_preserved_and_recovered_from_backup() {
        let dir = temp_dir("corrupt");
        let path = dir.join("settings.toml");
        let mut good = Settings::default();
        good.pins
            .push(PinItem::new_path("Calc", "C:\\Windows\\System32\\calc.exe"));
        save_settings_to(&path, &good, false).unwrap();
        save_settings_to(&path, &good, false).unwrap(); // ensures .bak

        fs::write(&path, "not valid = [toml {{{{").unwrap();
        let out = load_settings_from(&path);
        assert!(out.notice.is_some());
        assert_eq!(out.settings.pins.len(), 1);
        assert_eq!(out.settings.pins[0].label, "Calc");

        // Original corrupt file should be preserved alongside.
        let preserved_exists = fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).any(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with("settings.toml.corrupt-")
        });
        assert!(preserved_exists);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn newer_schema_is_never_overwritten() {
        let dir = temp_dir("future");
        let path = dir.join("settings.toml");
        let future_toml = "schema_version = 99\nlocked = true\n";
        fs::write(&path, future_toml).unwrap();

        let out = load_settings_from(&path);
        assert!(out.read_only_future_schema);
        assert!(out.notice.is_some());

        // Attempting to save must be a no-op and preserve the exact file contents.
        let s = Settings::default();
        save_settings_to(&path, &s, out.read_only_future_schema).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), future_toml);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validation_clamps_out_of_range_values() {
        let mut s = Settings {
            icon_dip: 500.0,
            gap_dip: -10.0,
            indicator_color: "not-a-color".to_string(),
            max_zoom: 9.0,
            reveal_dwell_ms: 1,
            hide_delay_ms: 999999,
            ..Default::default()
        };
        s.validate();
        assert_eq!(s.icon_dip, 96.0);
        assert_eq!(s.gap_dip, 0.0);
        assert_eq!(s.indicator_color, "#FFFFFF");
        assert_eq!(s.max_zoom, 2.2);
        assert_eq!(s.reveal_dwell_ms, 50);
        assert_eq!(s.hide_delay_ms, 5000);
    }

    #[test]
    fn indicator_color_hex_parses_and_normalizes() {
        assert_eq!(parse_hex_color("#38bdf8"), Some([0x38, 0xBD, 0xF8]));
        assert_eq!(parse_hex_color("ff00aa"), Some([0xFF, 0x00, 0xAA]));
        assert_eq!(parse_hex_color("#123"), None);
        assert_eq!(parse_hex_color("zzzzzz"), None);
        assert_eq!(format_hex_color([0x38, 0xBD, 0xF8]), "#38BDF8");

        let mut s = Settings {
            indicator_color: "38bdf8".to_string(),
            ..Default::default()
        };
        s.validate();
        assert_eq!(s.indicator_color, "#38BDF8");
    }
}
