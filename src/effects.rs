use crate::model::{ClickEffect, HoverEffect, LaunchEffect};
use std::time::Instant;

/// Per-icon animation state driven only while active (stops completely at rest).
#[derive(Debug, Clone, Default)]
pub struct IconAnim {
    pub scale: f32,
    pub target_scale: f32,
    pub swing_phase: f32,
    pub bounce_start: Option<Instant>,
    pub bounce_duration_ms: u32,
    pub bounce_repeat: bool,
}

impl IconAnim {
    pub fn idle() -> Self {
        Self {
            scale: 1.0,
            target_scale: 1.0,
            swing_phase: 0.0,
            bounce_start: None,
            bounce_duration_ms: 0,
            bounce_repeat: false,
        }
    }
}

pub struct EffectsState {
    pub items: Vec<IconAnim>,
    pub hovered: Option<usize>,
    pub last_tick: Option<Instant>,
}

impl EffectsState {
    pub fn new(count: usize) -> Self {
        Self {
            items: (0..count).map(|_| IconAnim::idle()).collect(),
            hovered: None,
            last_tick: None,
        }
    }

    pub fn resize(&mut self, count: usize) {
        self.items.resize_with(count, IconAnim::idle);
        if let Some(h) = self.hovered
            && h >= count
        {
            self.hovered = None;
        }
    }

    /// Sets continuous cursor position in icon-index units (e.g. 1.35 between icon 1 and 2)
    /// for silky-smooth raised-cosine wave magnification with zero snapping.
    pub fn set_hover_continuous(
        &mut self,
        hovered_idx: Option<usize>,
        cursor_u: Option<f32>,
        hover_effect: HoverEffect,
        max_zoom: f32,
        reduced_motion: bool,
    ) {
        self.hovered = hovered_idx;
        let radius = 2.2f32;
        for (i, item) in self.items.iter_mut().enumerate() {
            item.target_scale = if reduced_motion || hover_effect != HoverEffect::Magnify {
                1.0
            } else if let Some(u) = cursor_u {
                let dist = (i as f32 - u).abs();
                if dist < radius {
                    let w = 0.5 * (1.0 + (std::f32::consts::PI * dist / radius).cos());
                    1.0 + (max_zoom - 1.0) * w
                } else {
                    1.0
                }
            } else {
                1.0
            };
        }
    }

    #[cfg(test)]
    pub fn set_hover(
        &mut self,
        hovered: Option<usize>,
        hover_effect: HoverEffect,
        max_zoom: f32,
        reduced_motion: bool,
    ) {
        self.set_hover_continuous(
            hovered,
            hovered.map(|h| h as f32),
            hover_effect,
            max_zoom,
            reduced_motion,
        );
    }

    pub fn trigger_click_bounce(&mut self, idx: usize, effect: ClickEffect, reduced_motion: bool) {
        if reduced_motion || effect != ClickEffect::Bounce {
            return;
        }
        if let Some(item) = self.items.get_mut(idx) {
            item.bounce_start = Some(Instant::now());
            item.bounce_duration_ms = 380;
            item.bounce_repeat = false;
        }
    }

    pub fn trigger_launch_bounce(
        &mut self,
        idx: usize,
        effect: LaunchEffect,
        reduced_motion: bool,
    ) {
        if reduced_motion || effect != LaunchEffect::Bounce {
            return;
        }
        if let Some(item) = self.items.get_mut(idx) {
            item.bounce_start = Some(Instant::now());
            item.bounce_duration_ms = 2400; // stops on timeout (Stage 4 stops on window appear)
            item.bounce_repeat = true;
        }
    }

    pub fn stop_launch_bounce(&mut self, idx: usize) {
        if let Some(item) = self.items.get_mut(idx)
            && item.bounce_repeat
            && let Some(start) = item.bounce_start
        {
            // Finish the current bounce cycle smoothly back to rest instead of snapping mid-air.
            let elapsed_s = start.elapsed().as_secs_f32();
            let cycle_s = 1.0 / 2.1;
            let cycle_num = (elapsed_s / cycle_s).floor() + 1.0;
            let end_ms = (cycle_num * cycle_s * 1000.0).ceil() as u32;
            item.bounce_repeat = false;
            item.bounce_duration_ms = end_ms.max(elapsed_s as u32 * 1000 + 1);
            item.bounce_start = Some(start);
        }
    }

    /// Advances all active animations. Returns `true` if another frame is needed, `false` when settled.
    pub fn step(
        &mut self,
        now: Instant,
        anim_speed_ms: u32,
        hover_effect: HoverEffect,
        reduced_motion: bool,
    ) -> bool {
        if reduced_motion {
            for item in &mut self.items {
                item.scale = 1.0;
                item.target_scale = 1.0;
                item.swing_phase = 0.0;
                item.bounce_start = None;
            }
            self.last_tick = None;
            return false;
        }

        let dt = self
            .last_tick
            .map(|prev| (now - prev).as_secs_f32().clamp(0.001, 0.05))
            .unwrap_or(1.0 / 144.0);
        self.last_tick = Some(now);

        let tau = (anim_speed_ms.max(60) as f32 / 1000.0) * 0.26;
        let alpha = 1.0 - (-dt / tau).exp();
        let mut active = false;

        for (i, item) in self.items.iter_mut().enumerate() {
            let diff = item.target_scale - item.scale;
            if diff.abs() > 0.0015 {
                item.scale += diff * alpha;
                active = true;
            } else {
                item.scale = item.target_scale;
            }

            if hover_effect == HoverEffect::Swing && self.hovered == Some(i) {
                item.swing_phase += dt * 11.0;
                active = true;
            } else if item.swing_phase != 0.0 {
                item.swing_phase = 0.0;
            }

            if let Some(start) = item.bounce_start {
                let elapsed_ms = (now - start).as_millis() as u32;
                if elapsed_ms >= item.bounce_duration_ms {
                    item.bounce_start = None;
                    item.bounce_repeat = false;
                } else {
                    active = true;
                }
            }
        }

        if !active {
            self.last_tick = None;
        }
        active
    }

    /// Returns `(scale, cross_offset_px, main_offset_px)` for icon `idx` at `now`.
    pub fn transform_for(
        &self,
        idx: usize,
        now: Instant,
        icon_px: i32,
        hover_effect: HoverEffect,
    ) -> (f32, i32, i32) {
        let Some(item) = self.items.get(idx) else {
            return (1.0, 0, 0);
        };
        let mut cross_inward = 0.0f32;
        if let Some(start) = item.bounce_start {
            let elapsed_s = (now - start).as_secs_f32();
            if item.bounce_repeat {
                let cycle = (elapsed_s * 2.1).fract();
                let amp = (1.0 - elapsed_s / (item.bounce_duration_ms as f32 / 1000.0)).max(0.0);
                cross_inward =
                    (cycle * std::f32::consts::PI).sin().abs() * (icon_px as f32 * 0.28) * amp;
            } else {
                let p = (elapsed_s / (item.bounce_duration_ms as f32 / 1000.0)).clamp(0.0, 1.0);
                cross_inward = (p * std::f32::consts::PI).sin() * (icon_px as f32 * 0.22);
            }
        }

        let swing_main = if hover_effect == HoverEffect::Swing && self.hovered == Some(idx) {
            item.swing_phase.sin() * (icon_px as f32 * 0.08)
        } else {
            0.0
        };

        (
            item.scale,
            cross_inward.round() as i32,
            swing_main.round() as i32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn hover_magnify_settles_to_idle() {
        let mut eff = EffectsState::new(5);
        eff.set_hover(Some(2), HoverEffect::Magnify, 1.4, false);
        assert!((eff.items[2].target_scale - 1.4).abs() < 0.001);
        assert!(eff.items[1].target_scale > eff.items[0].target_scale);
        assert!(eff.items[0].target_scale > 1.0);

        let mut t = Instant::now();
        let mut active = true;
        for _ in 0..120 {
            t += Duration::from_millis(7);
            active = eff.step(t, 160, HoverEffect::Magnify, false);
            if !active {
                break;
            }
        }
        assert!(!active, "animation must settle completely and stop");
        assert!((eff.items[2].scale - 1.4).abs() < 0.01);
    }

    #[test]
    fn reduced_motion_disables_zoom_and_bounce() {
        let mut eff = EffectsState::new(3);
        eff.set_hover(Some(1), HoverEffect::Magnify, 1.6, true);
        eff.trigger_click_bounce(1, ClickEffect::Bounce, true);
        assert_eq!(eff.items[1].target_scale, 1.0);
        assert!(eff.items[1].bounce_start.is_none());
        assert!(!eff.step(Instant::now(), 160, HoverEffect::Magnify, true));
    }
}
