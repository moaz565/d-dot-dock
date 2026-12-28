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

impl DockEdge {
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    pub fn as_index(self) -> usize {
        match self {
            Self::Bottom => 0,
            Self::Top => 1,
            Self::Left => 2,
            Self::Right => 3,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Top,
            2 => Self::Left,
            3 => Self::Right,
            _ => Self::Bottom,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bottom => "Bottom",
            Self::Top => "Top",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum VisibilityMode {
    #[default]
    Always,
    AutoHide,
    Dodge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum HoverEffect {
    None,
    #[default]
    Magnify,
    Swing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ClickEffect {
    None,
    #[default]
    Bounce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LaunchEffect {
    None,
    #[default]
    Bounce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PinKind {
    #[default]
    Path,
    PackagedApp,
    Separator,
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
        Self {
            id: generate_pin_id(),
            label: label.into(),
            kind: PinKind::PackagedApp,
            target: String::new(),
            args: String::new(),
            work_dir: String::new(),
            aumid: aumid.into(),
            icon_override: String::new(),
        }
    }

    pub fn new_separator() -> Self {
        Self {
            id: generate_pin_id(),
            label: "— Separator —".to_string(),
            kind: PinKind::Separator,
            target: String::new(),
            args: String::new(),
            work_dir: String::new(),
            aumid: String::new(),
            icon_override: String::new(),
        }
    }

    pub fn is_separator(&self) -> bool {
        self.kind == PinKind::Separator
    }

    pub fn source_key(&self) -> &str {
        match self.kind {
            PinKind::PackagedApp => &self.aumid,
            PinKind::Path => &self.target,
            PinKind::Separator => "",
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
    pub edge: DockEdge,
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
            edge: DockEdge::Bottom,
            icon_dip: 48.0,
            gap_dip: 8.0,
            min_icon_dip: 28.0,
            max_zoom: 1.4,
            shadow_pad_dip: 14.0,
            edge_margin_dip: 0.0,
            reveal_strip_dip: 4.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DockLayout {
    pub edge: DockEdge,
    /// Full visual layered window bounds (includes peak zoom + shadow padding).
    pub visual_rect: RectPx,
    /// Per-visible-pin hit rect at rest (strictly the icon box — never gaps or shadows).
    pub hit_rects: Vec<RectPx>,
    /// Number of pins displayed directly on the dock (remainder go to overflow menu).
    pub visible_count: usize,
    /// Hit rect for the overflow chevron button when `visible_count < pin_count`.
    pub overflow_rect: Option<RectPx>,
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

/// Computes a centered dock layout on any of the four monitor edges, clamped inside `work_area`.
/// If `auto_hide_taskbar_on_edge` is true, reserves clearance off the taskbar reveal strip.
/// If pins exceed the available span even at `min_icon_dip`, sets `overflow_rect` so zero pins are discarded.
pub fn compute_layout(
    pin_count: usize,
    work_area: RectPx,
    dpi: u32,
    metrics: DockMetrics,
    auto_hide_taskbar_on_edge: bool,
) -> DockLayout {
    let scale = (dpi.max(96) as f32) / 96.0;
    let gap_px = (metrics.gap_dip * scale).round() as i32;
    let shadow_pad_px = (metrics.shadow_pad_dip * scale).round() as i32;
    let edge_margin_px = (metrics.edge_margin_dip * scale).round() as i32;
    let reveal_strip_px = (metrics.reveal_strip_dip * scale).round().max(2.0) as i32;
    let min_icon_px = (metrics.min_icon_dip * scale).round().max(16.0) as i32;
    let mut icon_px = (metrics.icon_dip * scale).round().max(16.0) as i32;
    let horizontal = metrics.edge.is_horizontal();

    let span_avail = if horizontal {
        work_area.width()
    } else {
        work_area.height()
    };
    let cross_avail = if horizontal {
        work_area.height()
    } else {
        work_area.width()
    };

    let extra_zoom_base = ((icon_px as f32) * (metrics.max_zoom - 1.0)).ceil() as i32;
    let avail_main = (span_avail - shadow_pad_px * 2 - extra_zoom_base - 8).max(min_icon_px);

    let count = pin_count.max(1) as i32;
    let needed_main = count * icon_px + (count - 1) * gap_px;
    let mut visible_count = pin_count;
    let mut has_overflow = false;

    if needed_main > avail_main && pin_count > 0 {
        let per_icon = (avail_main - (count - 1) * gap_px) / count;
        if per_icon >= min_icon_px {
            icon_px = per_icon.clamp(min_icon_px, icon_px);
        } else {
            // Shrink to min and reserve one slot for the overflow button.
            icon_px = min_icon_px;
            has_overflow = true;
            let max_slots = ((avail_main + gap_px) / (icon_px + gap_px)).max(2) as usize;
            visible_count = (max_slots - 1).min(pin_count).max(1);
        }
    }

    let slot_count = (visible_count + usize::from(has_overflow)).max(1) as i32;
    let content_main = slot_count * icon_px + (slot_count - 1) * gap_px;
    let extra_zoom = ((icon_px as f32) * (metrics.max_zoom - 1.0)).ceil() as i32;
    let bounce_pad = ((icon_px as f32) * 0.30).ceil() as i32;
    // Reserve BOTH peak zoom AND peak bounce simultaneously so clicking a magnified icon never clips.
    let extra_cross = extra_zoom + bounce_pad + 4;
    // Reserve horizontal/vertical room for neighbor spreading (hovered + ~2 neighbors each side).
    let extra_spread_main = extra_zoom * 3;

    let taskbar_guard = if auto_hide_taskbar_on_edge {
        (8.0 * scale).round() as i32
    } else {
        0
    };
    // Reserve just enough space on the docked edge for the running indicator dot (drawn at
    // -6px with radius ~4px) so the dock sits snugly against the edge by default while the
    // user-configurable `edge_margin_dip` controls any additional clearance.
    let dot_pad_px = (10.0 * scale).round() as i32;

    let visual_main = (content_main + extra_spread_main + shadow_pad_px * 2).min(span_avail);
    let visual_cross = (icon_px + extra_cross + shadow_pad_px + dot_pad_px).min(cross_avail);

    let (visual_rect, icons_start_main, icons_cross_pos, reveal_rect) = match metrics.edge {
        DockEdge::Bottom => {
            let cx = work_area.left + work_area.width() / 2;
            let vl = (cx - visual_main / 2).clamp(work_area.left, work_area.right - visual_main);
            let vb = (work_area.bottom - edge_margin_px - taskbar_guard).min(work_area.bottom);
            let vt = (vb - visual_cross).max(work_area.top);
            let start = cx - content_main / 2;
            let top = vb - dot_pad_px - icon_px;
            let rb = work_area.bottom - taskbar_guard;
            let rt = (rb - reveal_strip_px).max(work_area.top);
            (
                RectPx {
                    left: vl,
                    top: vt,
                    right: vl + visual_main,
                    bottom: vb,
                },
                start,
                top,
                RectPx {
                    left: start.max(work_area.left),
                    top: rt,
                    right: (start + content_main).min(work_area.right),
                    bottom: rb,
                },
            )
        }
        DockEdge::Top => {
            let cx = work_area.left + work_area.width() / 2;
            let vl = (cx - visual_main / 2).clamp(work_area.left, work_area.right - visual_main);
            let vt = (work_area.top + edge_margin_px + taskbar_guard).max(work_area.top);
            let vb = (vt + visual_cross).min(work_area.bottom);
            let start = cx - content_main / 2;
            let top = vt + dot_pad_px;
            let rt = work_area.top + taskbar_guard;
            let rb = (rt + reveal_strip_px).min(work_area.bottom);
            (
                RectPx {
                    left: vl,
                    top: vt,
                    right: vl + visual_main,
                    bottom: vb,
                },
                start,
                top,
                RectPx {
                    left: start.max(work_area.left),
                    top: rt,
                    right: (start + content_main).min(work_area.right),
                    bottom: rb,
                },
            )
        }
        DockEdge::Left => {
            let cy = work_area.top + work_area.height() / 2;
            let vt = (cy - visual_main / 2).clamp(work_area.top, work_area.bottom - visual_main);
            let vl = (work_area.left + edge_margin_px + taskbar_guard).max(work_area.left);
            let vr = (vl + visual_cross).min(work_area.right);
            let start = cy - content_main / 2;
            let left = vl + dot_pad_px;
            let rl = work_area.left + taskbar_guard;
            let rr = (rl + reveal_strip_px).min(work_area.right);
            (
                RectPx {
                    left: vl,
                    top: vt,
                    right: vr,
                    bottom: vt + visual_main,
                },
                start,
                left,
                RectPx {
                    left: rl,
                    top: start.max(work_area.top),
                    right: rr,
                    bottom: (start + content_main).min(work_area.bottom),
                },
            )
        }
        DockEdge::Right => {
            let cy = work_area.top + work_area.height() / 2;
            let vt = (cy - visual_main / 2).clamp(work_area.top, work_area.bottom - visual_main);
            let vr = (work_area.right - edge_margin_px - taskbar_guard).min(work_area.right);
            let vl = (vr - visual_cross).max(work_area.left);
            let start = cy - content_main / 2;
            let left = vr - dot_pad_px - icon_px;
            let rr = work_area.right - taskbar_guard;
            let rl = (rr - reveal_strip_px).max(work_area.left);
            (
                RectPx {
                    left: vl,
                    top: vt,
                    right: vr,
                    bottom: vt + visual_main,
                },
                start,
                left,
                RectPx {
                    left: rl,
                    top: start.max(work_area.top),
                    right: rr,
                    bottom: (start + content_main).min(work_area.bottom),
                },
            )
        }
    };

    let mut hit_rects = Vec::with_capacity(visible_count);
    for i in 0..visible_count {
        let pos = icons_start_main + (i as i32) * (icon_px + gap_px);
        let r = if horizontal {
            RectPx {
                left: pos,
                top: icons_cross_pos,
                right: pos + icon_px,
                bottom: icons_cross_pos + icon_px,
            }
        } else {
            RectPx {
                left: icons_cross_pos,
                top: pos,
                right: icons_cross_pos + icon_px,
                bottom: pos + icon_px,
            }
        };
        hit_rects.push(r);
    }

    let overflow_rect = if has_overflow {
        let pos = icons_start_main + (visible_count as i32) * (icon_px + gap_px);
        Some(if horizontal {
            RectPx {
                left: pos,
                top: icons_cross_pos,
                right: pos + icon_px,
                bottom: icons_cross_pos + icon_px,
            }
        } else {
            RectPx {
                left: icons_cross_pos,
                top: pos,
                right: icons_cross_pos + icon_px,
                bottom: pos + icon_px,
            }
        })
    } else {
        None
    };

    DockLayout {
        edge: metrics.edge,
        visual_rect,
        hit_rects,
        visible_count,
        overflow_rect,
        icon_px,
        gap_px,
        shadow_pad_px,
        reveal_rect,
    }
}

/// Computes the insertion slot (0..=hit_rects.len()) for a screen coordinate along the dock axis.
pub fn insertion_index_for_point(hit_rects: &[RectPx], edge: DockEdge, x: i32, y: i32) -> usize {
    for (i, r) in hit_rects.iter().enumerate() {
        if edge.is_horizontal() {
            let mid = r.left + r.width() / 2;
            if x < mid {
                return i;
            }
        } else {
            let mid = r.top + r.height() / 2;
            if y < mid {
                return i;
            }
        }
    }
    hit_rects.len()
}

/// Converts a raw insertion slot (`0..=len`) into the final vector index after removing
/// `source_idx`, so dragging a pin forward accounts for the removed element shifting left.
pub fn reorder_dest_index(source_idx: usize, insert_idx: usize) -> usize {
    if insert_idx > source_idx {
        insert_idx - 1
    } else {
        insert_idx
    }
}

/// Returns `true` when `(x, y)` sits inside the middle 50% of `r` along the dock axis.
/// Used to distinguish an "Open with" / custom-icon drop on an app from an insertion drop
/// near the outer edges or gaps between icons.
pub fn is_center_drop_zone(r: RectPx, edge: DockEdge, x: i32, y: i32) -> bool {
    if !r.contains(x, y) {
        return false;
    }
    if edge.is_horizontal() {
        let margin = r.width() / 4;
        x >= r.left + margin && x < r.right - margin
    } else {
        let margin = r.height() / 4;
        y >= r.top + margin && y < r.bottom - margin
    }
}

/// Clean 5-pin starter set for everyday testing (all 4 edges stay compact).
#[allow(dead_code)]
pub fn default_starter_pins() -> Vec<PinItem> {
    let sys32 = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let s = format!("{sys32}\\System32");
    let w = sys32;
    let downloads = std::env::var("USERPROFILE")
        .map(|u| format!("{u}\\Downloads"))
        .unwrap_or_else(|_| "C:\\".to_string());

    vec![
        PinItem::new_path("File Explorer", format!("{w}\\explorer.exe")),
        PinItem::new_path("Notepad", format!("{s}\\notepad.exe")),
        PinItem::new_path("Calculator", format!("{s}\\calc.exe")),
        PinItem::new_path(
            "PowerShell",
            format!("{s}\\WindowsPowerShell\\v1.0\\powershell.exe"),
        ),
        PinItem::new_path("Downloads", downloads),
    ]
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
    fn all_four_edges_stay_inside_work_area() {
        let work = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        for edge in [
            DockEdge::Bottom,
            DockEdge::Top,
            DockEdge::Left,
            DockEdge::Right,
        ] {
            let metrics = DockMetrics {
                edge,
                ..Default::default()
            };
            let layout = compute_layout(12, work, 120, metrics, false);
            assert!(layout.visual_rect.left >= work.left);
            assert!(layout.visual_rect.right <= work.right);
            assert!(layout.visual_rect.top >= work.top);
            assert!(layout.visual_rect.bottom <= work.bottom);
            assert!(layout.reveal_rect.left >= work.left);
            assert!(layout.reveal_rect.right <= work.right);
            assert!(layout.reveal_rect.top >= work.top);
            assert!(layout.reveal_rect.bottom <= work.bottom);
            for r in &layout.hit_rects {
                assert!(r.left >= layout.visual_rect.left);
                assert!(r.right <= layout.visual_rect.right);
                assert!(r.top >= layout.visual_rect.top);
                assert!(r.bottom <= layout.visual_rect.bottom);
            }
        }
    }

    #[test]
    fn peak_zoom_plus_bounce_fits_inside_visual_rect() {
        let work = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        for edge in [
            DockEdge::Bottom,
            DockEdge::Top,
            DockEdge::Left,
            DockEdge::Right,
        ] {
            let layout = compute_layout(
                5,
                work,
                120,
                DockMetrics {
                    edge,
                    max_zoom: 1.4,
                    ..Default::default()
                },
                false,
            );
            let icon_px = layout.icon_px;
            let grow = ((icon_px as f32) * 0.4).ceil() as i32;
            let bounce = ((icon_px as f32) * 0.28).ceil() as i32;
            let r = layout.hit_rects[0];
            match edge {
                DockEdge::Bottom => assert!(r.top - grow - bounce >= layout.visual_rect.top),
                DockEdge::Top => assert!(r.bottom + grow + bounce <= layout.visual_rect.bottom),
                DockEdge::Left => assert!(r.right + grow + bounce <= layout.visual_rect.right),
                DockEdge::Right => assert!(r.left - grow - bounce >= layout.visual_rect.left),
            }
        }
    }

    #[test]
    fn overflow_never_discards_pins() {
        let small = RectPx {
            left: 0,
            top: 0,
            right: 400,
            bottom: 300,
        };
        let layout = compute_layout(20, small, 96, DockMetrics::default(), false);
        assert!(layout.visible_count < 20);
        assert!(layout.overflow_rect.is_some());
        assert_eq!(layout.hit_rects.len(), layout.visible_count);
    }

    #[test]
    fn auto_hide_taskbar_offsets_every_edge() {
        let work = RectPx {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        let b_norm = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Bottom,
                ..Default::default()
            },
            false,
        );
        let b_auto = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Bottom,
                ..Default::default()
            },
            true,
        );
        assert!(b_auto.reveal_rect.bottom < b_norm.reveal_rect.bottom);

        let t_norm = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Top,
                ..Default::default()
            },
            false,
        );
        let t_auto = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Top,
                ..Default::default()
            },
            true,
        );
        assert!(t_auto.reveal_rect.top > t_norm.reveal_rect.top);

        let l_norm = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Left,
                ..Default::default()
            },
            false,
        );
        let l_auto = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Left,
                ..Default::default()
            },
            true,
        );
        assert!(l_auto.reveal_rect.left > l_norm.reveal_rect.left);

        let r_norm = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Right,
                ..Default::default()
            },
            false,
        );
        let r_auto = compute_layout(
            5,
            work,
            96,
            DockMetrics {
                edge: DockEdge::Right,
                ..Default::default()
            },
            true,
        );
        assert!(r_auto.reveal_rect.right < r_norm.reveal_rect.right);
    }

    #[test]
    fn insertion_index_tracks_midpoints_both_axes() {
        let h_rects = vec![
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
        assert_eq!(
            insertion_index_for_point(&h_rects, DockEdge::Bottom, 90, 20),
            0
        );
        assert_eq!(
            insertion_index_for_point(&h_rects, DockEdge::Bottom, 130, 20),
            1
        );
        assert_eq!(
            insertion_index_for_point(&h_rects, DockEdge::Bottom, 200, 20),
            2
        );

        let v_rects = vec![
            RectPx {
                left: 0,
                top: 100,
                right: 48,
                bottom: 148,
            },
            RectPx {
                left: 0,
                top: 156,
                right: 48,
                bottom: 204,
            },
        ];
        assert_eq!(
            insertion_index_for_point(&v_rects, DockEdge::Left, 20, 90),
            0
        );
        assert_eq!(
            insertion_index_for_point(&v_rects, DockEdge::Left, 20, 130),
            1
        );
        assert_eq!(
            insertion_index_for_point(&v_rects, DockEdge::Left, 20, 200),
            2
        );
    }

    #[test]
    fn center_drop_zone_and_reorder_dest_index() {
        let r = RectPx {
            left: 100,
            top: 0,
            right: 148,
            bottom: 48,
        };
        assert!(!is_center_drop_zone(r, DockEdge::Bottom, 105, 24));
        assert!(is_center_drop_zone(r, DockEdge::Bottom, 124, 24));
        assert!(!is_center_drop_zone(r, DockEdge::Bottom, 144, 24));
        assert!(!is_center_drop_zone(r, DockEdge::Bottom, 124, 60));

        assert_eq!(reorder_dest_index(0, 0), 0);
        assert_eq!(reorder_dest_index(0, 1), 0);
        assert_eq!(reorder_dest_index(0, 3), 2);
        assert_eq!(reorder_dest_index(3, 1), 1);
    }
}
