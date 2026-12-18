//! The volume and settings popovers that open under the pill.
//!
//! Layout and slider maths are pure; [`Popovers`] turns presses into actions and draws.

use crate::gfx::{draw_rounded_rectangle, draw_rounded_rectangle_lines};
use crate::scene::ply_fonts::{draw_body, draw_headline};
use neothesia_core::design::{colors, radius};

use super::layout::{HudLayout, Rect};
use super::logic::{GAIN_MAX, Modal};
use super::panels::volume_icon;
use super::widgets::{Icon, Pointer, draw_button, draw_icon, interact, slider, token};
use super::{HudAction, HudView};

/// The waterfall's fall speed range, in the config's own unit (pixels per second).
pub const FALL_MIN: f32 = 100.0;
pub const FALL_MAX: f32 = 1000.0;
pub const FALL_STEP: f32 = 10.0;
/// The config's default, shown as 100 %.
const FALL_DEFAULT: f32 = 400.0;

const MARGIN: f32 = 16.0;
const GAP: f32 = 12.0;

/// Where a popover of `w` by `h` goes for the button at `anchor`: centred under it (above it
/// near the bottom edge), always fully on the canvas.
pub fn popover_rect(anchor: Rect, w: f32, h: f32, canvas_w: f32, canvas_h: f32) -> Rect {
    let x = (anchor.center().0 - w / 2.0).clamp(MARGIN.min(canvas_w - w).max(0.0), (canvas_w - w - MARGIN).max(0.0));
    let below = anchor.bottom() + GAP;
    let y = if below + h > canvas_h - MARGIN { anchor.y - GAP - h } else { below };
    Rect::new(x, y.clamp(0.0, (canvas_h - h).max(0.0)), w, h)
}

/// Fall speed for a slider position (0–1), in whole steps.
pub fn fall_from_unit(u: f32) -> f32 {
    let raw = FALL_MIN + u.clamp(0.0, 1.0) * (FALL_MAX - FALL_MIN);
    ((raw / FALL_STEP).round() * FALL_STEP).clamp(FALL_MIN, FALL_MAX)
}

/// Slider position (0–1) of a stored fall speed. Old configs may hold a negative value.
pub fn unit_from_fall(speed: f32) -> f32 {
    ((speed.abs() - FALL_MIN) / (FALL_MAX - FALL_MIN)).clamp(0.0, 1.0)
}

/// Slider position (0–1) under pointer x.
pub fn slider_unit(track: &Rect, x: f32) -> f32 {
    if track.w <= 0.0 {
        return 0.0;
    }
    ((x - track.x) / track.w).clamp(0.0, 1.0)
}

/// Sliders take presses a little outside their drawn ends, like the knob does.
fn slider_hit(r: &Rect) -> Rect {
    Rect::new(r.x - 12.0, r.y, r.w + 24.0, r.h)
}

pub struct PopLayout {
    pub panel: Rect,
    pub slider: Rect,
    /// Volume: the mute button.
    pub mute: Option<Rect>,
    /// Settings: the link to the full settings page (not in lessons).
    pub all_settings: Option<Rect>,
}

pub fn pop_layout(modal: Modal, l: &HudLayout, locked: bool, canvas_w: f32, canvas_h: f32) -> Option<PopLayout> {
    let (anchor, w, h) = match modal {
        Modal::Volume => (l.popover_anchor_volume, 300.0, 172.0),
        Modal::Settings => (l.popover_anchor_settings, 320.0, if locked { 116.0 } else { 176.0 }),
        _ => return None,
    };
    let panel = popover_rect(anchor, w, h, canvas_w, canvas_h);
    let slider = Rect::new(panel.x + 24.0, panel.y + 58.0, panel.w - 48.0, 32.0);
    let row = Rect::new(panel.x + 24.0, panel.y + 108.0, panel.w - 48.0, 44.0);
    Some(match modal {
        Modal::Volume => PopLayout { panel, slider, mute: Some(row), all_settings: None },
        _ => PopLayout { panel, slider, mute: None, all_settings: (!locked).then_some(row) },
    })
}

#[derive(Default)]
pub struct Popovers {
    /// A slider is being dragged (it keeps following the pointer outside its track).
    dragging: bool,
}

impl Popovers {
    pub fn update(&mut self, l: &HudLayout, view: &HudView, canvas: (f32, f32), p: &Pointer, actions: &mut Vec<HudAction>) {
        let Some(pl) = pop_layout(view.modal, l, view.locked, canvas.0, canvas.1) else {
            self.dragging = false;
            return;
        };
        if !p.down {
            self.dragging = false;
        }
        if p.just_pressed {
            if slider_hit(&pl.slider).contains(p.x, p.y) {
                self.dragging = true;
            } else if pl.mute.is_some_and(|r| r.contains(p.x, p.y)) {
                actions.push(HudAction::ToggleMute);
            } else if pl.all_settings.is_some_and(|r| r.contains(p.x, p.y)) {
                actions.push(HudAction::AllSettings);
            }
        }
        if self.dragging && p.down {
            let u = slider_unit(&pl.slider, p.x);
            actions.push(match view.modal {
                Modal::Volume => HudAction::SetGain(u * GAIN_MAX),
                _ => HudAction::SetFallSpeed(fall_from_unit(u)),
            });
        }
    }

    pub fn render(&self, l: &HudLayout, view: &HudView, canvas: (f32, f32), p: &Pointer) {
        let Some(pl) = pop_layout(view.modal, l, view.locked, canvas.0, canvas.1) else {
            return;
        };
        let r = pl.panel;
        // A soft shadow, then the glass panel with a ghost border.
        draw_rounded_rectangle(r.x - 2.0, r.y + 6.0, r.w + 4.0, r.h + 4.0, radius::LG + 2.0, token(colors::BLACK, 0.35));
        draw_rounded_rectangle(r.x, r.y, r.w, r.h, radius::LG, token(colors::SURFACE_CONTAINER_HIGH, 0.97));
        draw_rounded_rectangle_lines(r.x, r.y, r.w, r.h, radius::LG, 1.0, token(colors::OUTLINE_VARIANT, 0.2));

        let label = token(colors::ON_SURFACE_VARIANT, 1.0);
        match view.modal {
            Modal::Volume => {
                draw_body("VOLUME", r.x + 24.0, r.y + 36.0, 12.0, label);
                let shown = if view.muted { 0.0 } else { view.gain };
                let value = if view.muted { "Muted".to_string() } else { format!("{}%", (view.gain * 100.0).round()) };
                draw_headline(&value, r.right() - 24.0 - 70.0, r.y + 38.0, 20.0, token(colors::PRIMARY, 1.0));
                let _ = slider(pl.slider, shown / GAIN_MAX, p, 1.0);
                if let Some(m) = pl.mute {
                    let i = interact(m, p, true);
                    draw_button(m, i, view.muted, true, 1.0);
                    let icon = volume_icon(view.gain, view.muted);
                    draw_icon(icon, Rect::new(m.x + 6.0, m.y, 44.0, m.h), token(colors::ON_SURFACE, 1.0));
                    let text = if view.muted { "Unmute" } else { "Mute" };
                    draw_body(text, m.x + 58.0, m.y + 28.0, 15.0, token(colors::ON_SURFACE, 1.0));
                    draw_body("M", m.right() - 28.0, m.y + 28.0, 13.0, label);
                }
            }
            _ => {
                draw_body("FALL SPEED", r.x + 24.0, r.y + 36.0, 12.0, label);
                let pct = (view.fall_speed.abs() / FALL_DEFAULT * 100.0).round();
                draw_headline(&format!("{pct}%"), r.right() - 24.0 - 70.0, r.y + 38.0, 20.0, token(colors::PRIMARY, 1.0));
                let _ = slider(pl.slider, unit_from_fall(view.fall_speed), p, 1.0);
                if let Some(a) = pl.all_settings {
                    let i = interact(a, p, true);
                    draw_button(a, i, false, true, 1.0);
                    draw_icon(Icon::Gear, Rect::new(a.x + 6.0, a.y, 44.0, a.h), token(colors::ON_SURFACE, 1.0));
                    draw_body("All settings", a.x + 58.0, a.y + 28.0, 15.0, token(colors::ON_SURFACE, 1.0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::play_hud::layout::{Rect, hud_layout};

    fn inside(r: &Rect, w: f32, h: f32) -> bool {
        r.x >= 0.0 && r.y >= 0.0 && r.right() <= w && r.bottom() <= h
    }

    #[test]
    fn popover_rect_stays_on_canvas() {
        let l = hud_layout(1920.0, 1080.0);
        for anchor in [l.popover_anchor_volume, l.popover_anchor_settings] {
            let r = popover_rect(anchor, 320.0, 220.0, 1920.0, 1080.0);
            assert!(inside(&r, 1920.0, 1080.0), "{r:?} leaves the canvas");
            assert!(!r.intersects(&anchor), "{r:?} covers its own button");
        }
        // Anchors jammed into the corners and a smaller canvas still keep it on screen.
        for anchor in [
            Rect::new(1880.0, 20.0, 44.0, 44.0),
            Rect::new(0.0, 1040.0, 44.0, 44.0),
            Rect::new(900.0, 540.0, 44.0, 44.0),
        ] {
            let r = popover_rect(anchor, 320.0, 220.0, 1280.0, 720.0);
            assert!(inside(&r, 1280.0, 720.0), "{r:?} leaves a small canvas");
        }
    }

    #[test]
    fn fall_speed_slider_round_trips_in_steps() {
        assert_eq!(fall_from_unit(0.0), FALL_MIN);
        assert_eq!(fall_from_unit(1.0), FALL_MAX);
        assert_eq!(fall_from_unit(unit_from_fall(400.0)), 400.0);
        // Out-of-range stored values (a hand-edited config) still land on the slider.
        assert_eq!(unit_from_fall(5000.0), 1.0);
        assert_eq!(unit_from_fall(-400.0), unit_from_fall(400.0));
        assert_eq!(fall_from_unit(0.5) % FALL_STEP, 0.0);
    }

    #[test]
    fn slider_unit_clamps_to_the_track() {
        let r = Rect::new(100.0, 0.0, 200.0, 30.0);
        assert_eq!(slider_unit(&r, 50.0), 0.0);
        assert_eq!(slider_unit(&r, 200.0), 0.5);
        assert_eq!(slider_unit(&r, 999.0), 1.0);
    }
}
