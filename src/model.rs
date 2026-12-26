use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

/// Pixel rectangle in screen coordinates (right/bottom exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RectPx {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectPx {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DockEdge {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PinKind {
    #[default]
    Path,
    PackagedApp,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinItem {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub kind: PinKind,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub args: String,
    #[serde(default)]
    pub work_dir: String,
    #[serde(default)]
    pub aumid: String,
    #[serde(default)]
    pub icon_override: String,
}

impl PinItem {
    pub fn new_path(label: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            id: generate_pin_id(),
            label: label.into(),
            kind: PinKind::Path,
            target: target.into(),
            args: String::new(),
            work_dir: String::new(),
            aumid: String::new(),
            icon_override: String::new(),
        }
    }

    pub fn new_packaged_app(label: impl Into<String>, aumid: impl Into<String>) -> Self {
        let a = aumid.into();
        Self {
            id: generate_pin_id(),
            label: label.into(),
            kind: PinKind::PackagedApp,
            target: String::new(),
            args: String::new(),
            work_dir: String::new(),
            aumid: a,
            icon_override: String::new(),
        }
    }

    pub fn source_key(&self) -> &str {
        match self.kind {
            PinKind::PackagedApp => &self.aumid,
            PinKind::Path => &self.target,
        }
    }
}

pub fn generate_pin_id() -> String {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("pin-{ns:x}-{seq}")
}

#[derive(Debug, Clone, Copy)]
pub struct DockMetrics {
    pub icon_dip: f32,
    pub gap_dip: f32,
    pub min_icon_dip: f32,
    pub max_zoom: f32,
    pub shadow_pad_dip: f32,
    pub edge_margin_dip: f32,
    pub reveal_strip_dip: f32,
}

impl Default for DockMetrics {
    fn default() -> Self {
        Self {
            icon_dip: 48.0,
            gap_dip: 8.0,
            min_icon_dip: 28.0,
            max_zoom: 1.4,
            shadow_pad_dip: 14.0,
            edge_margin_dip: 6.0,
            reveal_strip_dip: 4.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DockLayout {
    /// Full visual layered window bounds (includes peak zoom + shadow padding).
    pub visual_rect: RectPx,
    /// Per-pin hit rect at rest (strictly the icon box — never gaps or shadows).
    pub hit_rects: Vec<RectPx>,
    /// Effective base icon size in physical pixels after optional overflow shrink.
    pub icon_px: i32,
    /// Effective gap in physical pixels.
    #[allow(dead_code)]
    pub gap_px: i32,
    /// Shadow padding in physical pixels.
    pub shadow_pad_px: i32,
    /// Reveal strip rect along the work-area edge (dock span only).
    pub reveal_rect: RectPx,
}

/// Computes a bottom-edge centered dock layout clamped inside `work_area`.
pub fn compute_bottom_layout(
    pin_count: usize,
    work_area: RectPx,
    dpi: u32,
    metrics: DockMetrics,
    auto_hide_taskbar_bottom: bool,
) -> DockLayout {
    let scale = (dpi.max(96) as f32) / 96.0;
    let gap_px = (metrics.gap_dip * scale).round() as i32;
    let shadow_pad_px = (metrics.shadow_pad_dip * scale).round() as i32;
    let edge_margin_px = (metrics.edge_margin_dip * scale).round() as i32;
    let reveal_strip_px = (metrics.reveal_strip_dip * scale).round().max(2.0) as i32;
    let min_icon_px = (metrics.min_icon_dip * scale).round().max(16.0) as i32;
    let mut icon_px = (metrics.icon_dip * scale).round().max(16.0) as i32;

    let count = pin_count.max(1) as i32;
    let avail_w = (work_area.width() - shadow_pad_px * 2 - 8).max(min_icon_px);

    let needed_w = count * icon_px + (count - 1) * gap_px;
    if needed_w > avail_w {
        let per_icon = (avail_w - (count - 1) * gap_px) / count;
        icon_px = per_icon.clamp(min_icon_px, icon_px);
    }

    let content_w = count * icon_px + (count - 1) * gap_px;
    let extra_zoom_w = ((icon_px as f32) * (metrics.max_zoom - 1.0)).ceil() as i32;
    let extra_zoom_h = extra_zoom_w;

    // Extra clearance when Windows taskbar auto-hides on the bottom edge.
    let taskbar_guard = if auto_hide_taskbar_bottom {
        (8.0 * scale).round() as i32
    } else {
        0
    };

    let visual_w = (content_w + extra_zoom_w + shadow_pad_px * 2).min(work_area.width());
    let visual_h = (icon_px + extra_zoom_h + shadow_pad_px * 2).min(work_area.height());

    let center_x = work_area.left + work_area.width() / 2;
    let visual_left = (center_x - visual_w / 2).clamp(work_area.left, work_area.right - visual_w);
    let visual_bottom = (work_area.bottom - edge_margin_px - taskbar_guard).min(work_area.bottom);
    let visual_top = (visual_bottom - visual_h).max(work_area.top);

    let icons_start_x = center_x - content_w / 2;
    let icons_top = visual_bottom - shadow_pad_px - icon_px;

    let mut hit_rects = Vec::with_capacity(pin_count);
    for i in 0..pin_count {
        let left = icons_start_x + (i as i32) * (icon_px + gap_px);
        hit_rects.push(RectPx {
            left,
            top: icons_top,
            right: left + icon_px,
            bottom: icons_top + icon_px,
        });
    }

    let reveal_bottom = work_area.bottom - taskbar_guard;
    let reveal_top = (reveal_bottom - reveal_strip_px).max(work_area.top);
    let reveal_rect = RectPx {
        left: icons_start_x.max(work_area.left),
        top: reveal_top,
        right: (icons_start_x + content_w).min(work_area.right),
        bottom: reveal_bottom,
    };

    DockLayout {
        visual_rect: RectPx {
            left: visual_left,
            top: visual_top,
            right: visual_left + visual_w,
            bottom: visual_bottom,
        },
        hit_rects,
        icon_px,
        gap_px,
        shadow_pad_px,
        reveal_rect,
    }
}

/// Computes the insertion slot (0..=hit_rects.len()) for a horizontal screen coordinate `x`.
pub fn insertion_index_for_x(hit_rects: &[RectPx], x: i32) -> usize {
    for (i, r) in hit_rects.iter().enumerate() {
        let mid = r.left + r.width() / 2;
        if x < mid {
            return i;
        }
    }
    hit_rects.len()
}

/// 20-pin benchmark fixture using standard Windows 11 system apps and folders.
#[allow(dead_code)]
pub fn benchmark_fixture_pins() -> Vec<PinItem> {
    let sys32 = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let s = format!("{sys32}\\System32");
    let w = sys32;

    let specs: &[(&str, &str, &str)] = &[
        ("explorer", "File Explorer", "explorer.exe"),
        ("notepad", "Notepad", "notepad.exe"),
        ("calc", "Calculator", "calc.exe"),
        ("cmd", "Command Prompt", "cmd.exe"),
        (
            "powershell",
            "PowerShell",
            "WindowsPowerShell\\v1.0\\powershell.exe",
        ),
        ("taskmgr", "Task Manager", "taskmgr.exe"),
        ("control", "Control Panel", "control.exe"),
        ("regedit", "Registry Editor", "regedit.exe"),
        ("charmap", "Character Map", "charmap.exe"),
        ("magnify", "Magnifier", "magnify.exe"),
        ("osk", "On-Screen Keyboard", "osk.exe"),
        ("cleanmgr", "Disk Cleanup", "cleanmgr.exe"),
        ("mstsc", "Remote Desktop", "mstsc.exe"),
        ("dxdiag", "DirectX Diagnostic", "dxdiag.exe"),
        ("winver", "About Windows", "winver.exe"),
        ("resmon", "Resource Monitor", "resmon.exe"),
        ("perfmon", "Performance Monitor", "perfmon.exe"),
        ("services", "Services", "services.msc"),
        ("devmgmt", "Device Manager", "devmgmt.msc"),
        ("downloads", "Downloads", ""),
    ];

    let downloads = std::env::var("USERPROFILE")
        .map(|u| format!("{u}\\Downloads"))
        .unwrap_or_else(|_| "C:\\".to_string());

    specs
        .iter()
        .map(|(id, label, rel)| {
            let target = if *id == "downloads" {
                downloads.clone()
            } else if *id == "explorer" || *id == "regedit" {
                format!("{w}\\{rel}")
            } else {
                format!("{s}\\{rel}")
            };
            PinItem {
                id: (*id).to_string(),
                label: (*label).to_string(),
                kind: PinKind::Path,
                target,
                args: String::new(),
                work_dir: String::new(),
                aumid: String::new(),
                icon_override: String::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_centers_and_keeps_gaps_outside_hit_rects() {
        let work = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        let layout = compute_bottom_layout(20, work, 120, DockMetrics::default(), false);
        assert_eq!(layout.hit_rects.len(), 20);
        for pair in layout.hit_rects.windows(2) {
            assert!(pair[0].right < pair[1].left, "icons must not overlap");
            let gap = pair[1].left - pair[0].right;
            assert!(gap >= 8, "gap should be positive at 125% DPI");
        }
        for r in &layout.hit_rects {
            assert!(r.left >= layout.visual_rect.left);
            assert!(r.right <= layout.visual_rect.right);
            assert!(r.top >= layout.visual_rect.top);
            assert!(r.bottom <= layout.visual_rect.bottom);
        }
        assert!(layout.reveal_rect.top >= work.top);
        assert!(layout.reveal_rect.bottom <= work.bottom);
    }

    #[test]
    fn layout_shrinks_icons_on_narrow_work_area() {
        let narrow = RectPx {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let layout = compute_bottom_layout(20, narrow, 96, DockMetrics::default(), false);
        assert!(layout.icon_px <= 48);
        assert!(layout.icon_px >= 28);
        assert!(layout.visual_rect.left >= narrow.left);
        assert!(layout.visual_rect.right <= narrow.right);
    }

    #[test]
    fn auto_hide_taskbar_offsets_reveal_strip() {
        let work = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let normal = compute_bottom_layout(5, work, 96, DockMetrics::default(), false);
        let auto = compute_bottom_layout(5, work, 96, DockMetrics::default(), true);
        assert!(auto.visual_rect.bottom < normal.visual_rect.bottom);
        assert!(auto.reveal_rect.bottom < normal.reveal_rect.bottom);
    }

    #[test]
    fn insertion_index_tracks_midpoints() {
        let rects = vec![
            RectPx {
                left: 100,
                top: 0,
                right: 148,
                bottom: 48,
            },
            RectPx {
                left: 156,
                top: 0,
                right: 204,
                bottom: 48,
            },
        ];
        assert_eq!(insertion_index_for_x(&rects, 90), 0);
        assert_eq!(insertion_index_for_x(&rects, 130), 1);
        assert_eq!(insertion_index_for_x(&rects, 200), 2);
    }

    #[test]
    fn fixture_has_twenty_pins() {
        let pins = benchmark_fixture_pins();
        assert_eq!(pins.len(), 20);
    }
}
