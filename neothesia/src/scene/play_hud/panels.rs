//! The top HUD: score card, title, control pill and close button.

use crate::gfx::{BODY, HEADLINE, draw_circle, draw_rounded_rectangle, draw_rounded_rectangle_lines, measure_text};
use crate::scene::ply_fonts::{draw_body, draw_body_centered, draw_headline, draw_headline_centered};
use neothesia_core::design::{colors, radius};

use super::layout::{HudLayout, Rect};
use super::logic::{self, Modal};
use super::widgets::{Icon, Pointer, draw_button, draw_icon, draw_tooltip, interact, token};
use super::{HudAction, HudView};

/// The clickable controls of the top HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    SpeedMinus,
    SpeedPlus,
    Play,
    Wait,
    Loop,
    Volume,
    Settings,
    Close,
}

const CONTROLS: [Control; 8] = [
    Control::SpeedMinus,
    Control::SpeedPlus,
    Control::Play,
    Control::Wait,
    Control::Loop,
    Control::Volume,
    Control::Settings,
    Control::Close,
];

pub fn control_rect(l: &HudLayout, c: Control) -> Rect {
    match c {
        Control::SpeedMinus => l.speed_minus,
        Control::SpeedPlus => l.speed_plus,
        Control::Play => l.play,
        Control::Wait => l.wait,
        Control::Loop => l.looped,
        Control::Volume => l.volume,
        Control::Settings => l.settings,
        Control::Close => l.close,
    }
}

pub fn control_at(l: &HudLayout, x: f32, y: f32) -> Option<Control> {
    CONTROLS.into_iter().find(|c| control_rect(l, *c).contains(x, y))
}

/// Controls a lesson rung fixes (the rung sets the speed, mode and passage).
fn is_locked_in_lessons(c: Control) -> bool {
    matches!(c, Control::SpeedMinus | Control::SpeedPlus | Control::Wait | Control::Loop)
}

pub fn action_for_control(c: Control, locked: bool) -> Option<HudAction> {
    if locked && is_locked_in_lessons(c) {
        return None;
    }
    Some(match c {
        Control::SpeedMinus => HudAction::SpeedSteps(-1),
        Control::SpeedPlus => HudAction::SpeedSteps(1),
        Control::Play => HudAction::TogglePause,
        Control::Wait => HudAction::ToggleWait,
        Control::Loop => HudAction::ToggleLoop,
        Control::Volume => HudAction::SetModal(Modal::Volume),
        Control::Settings => HudAction::SetModal(Modal::Settings),
        // The close button opens the pause card; leaving is the card's Leave button.
        Control::Close => HudAction::SetModal(Modal::Pause),
    })
}

/// What a press at (`x`, `y`) asks for.
pub fn action_for_click(l: &HudLayout, locked: bool, x: f32, y: f32) -> Option<HudAction> {
    action_for_control(control_at(l, x, y)?, locked)
}

/// The speaker icon for the current volume.
pub fn volume_icon(gain: f32, muted: bool) -> Icon {
    if muted {
        Icon::Muted
    } else if gain <= 0.0 {
        Icon::Volume(0)
    } else if gain <= 0.5 {
        Icon::Volume(1)
    } else if gain <= 1.0 {
        Icon::Volume(2)
    } else {
        Icon::Volume(3)
    }
}

fn tooltip_for(c: Control, view: &HudView) -> (&'static str, Option<&'static str>) {
    if view.locked && is_locked_in_lessons(c) {
        return ("Locked in lessons", None);
    }
    match c {
        Control::SpeedMinus => ("Slower", Some("\u{2193}")),
        Control::SpeedPlus => ("Faster", Some("\u{2191}")),
        Control::Play if view.paused => ("Play", Some("Space")),
        Control::Play => ("Pause", Some("Space")),
        Control::Wait => ("Wait for my notes", Some("W")),
        Control::Loop => ("Loop four bars", Some("L")),
        Control::Volume => ("Volume", Some("M mutes")),
        Control::Settings => ("Settings", None),
        Control::Close => ("Pause menu", Some("Esc")),
    }
}

/// Draw the score card, title, control pill and close button. `fade` dims everything but
/// the score card; `tip` is the control to show a tooltip for.
pub fn render_top(l: &HudLayout, view: &HudView, p: &Pointer, fade: f32, tip: Option<Control>) {
    draw_score_card(l.score_card, view);
    draw_title(l.title_area, view, fade);
    draw_pill(l, view, p, fade);
    let i = interact(l.close, p, true);
    draw_button(l.close, i, false, true, fade);
    draw_icon(Icon::Close, l.close, token(colors::ON_SURFACE, fade));
    if let Some(c) = tip {
        let (text, key) = tooltip_for(c, view);
        draw_tooltip(text, key, control_rect(l, c), logic::tooltip_alpha(fade));
    }
}

fn draw_score_card(c: Rect, view: &HudView) {
    draw_rounded_rectangle(c.x, c.y, c.w, c.h, radius::LG, token(colors::SURFACE_CONTAINER, 0.85));
    draw_rounded_rectangle(c.x, c.y + 10.0, 4.0, c.h - 20.0, 2.0, token(colors::PRIMARY, 1.0));
    let label = token(colors::ON_SURFACE_VARIANT, 1.0);
    draw_body("CURRENT SCORE", c.x + 24.0, c.y + 34.0, 12.0, label);

    let text = logic::format_score(view.score);
    let avail = c.w - 48.0;
    let mut size = 48.0;
    while size > 24.0 && measure_text(&text, Some(&HEADLINE), size as u16, 1.0).width > avail {
        size -= 4.0;
    }
    draw_headline(&text, c.x + 24.0, c.y + 88.0, size, token(colors::PRIMARY, 1.0));

    draw_body("STREAK", c.x + 24.0, c.y + 114.0, 10.0, label);
    draw_headline(&format!("x{}", view.streak), c.x + 24.0, c.y + 138.0, 22.0 * view.streak_scale.max(1.0), token(colors::SECONDARY, 1.0));
    draw_body("ACCURACY", c.x + 150.0, c.y + 114.0, 10.0, label);
    draw_headline(&format!("{:.1}%", view.accuracy), c.x + 150.0, c.y + 138.0, 22.0, token(colors::TERTIARY, 1.0));
}

fn draw_title(area: Rect, view: &HudView, a: f32) {
    let (cx, _) = area.center();
    let title = logic::truncate_to_width(view.title, area.w, |s| {
        measure_text(s, Some(&HEADLINE), 28, 1.0).width
    });
    draw_headline_centered(&title, cx, area.y + 34.0, 28.0, token(colors::ON_SURFACE, a));
    let sub = logic::truncate_to_width(view.subtitle, area.w, |s| {
        measure_text(s, Some(&BODY), 16, 1.0).width
    });
    draw_body_centered(&sub, cx, area.y + 62.0, 16.0, token(colors::ON_SURFACE_VARIANT, a));
}

fn draw_toggle(r: Rect, icon: Icon, label: &str, active: bool, enabled: bool, p: &Pointer, a: f32) {
    let i = interact(r, p, enabled);
    draw_button(r, i, active, enabled, a);
    let k = a * if enabled { 1.0 } else { 0.45 };
    let color = token(if active { colors::ON_SURFACE } else { colors::ON_SURFACE_VARIANT }, k);
    draw_icon(icon, Rect::new(r.x + 4.0, r.y, 40.0, r.h), color);
    draw_body(label, r.x + 46.0, r.y + r.h / 2.0 + 5.0, 13.0, color);
}

fn draw_pill(l: &HudLayout, view: &HudView, p: &Pointer, a: f32) {
    let pill = l.pill;
    draw_rounded_rectangle(pill.x, pill.y, pill.w, pill.h, pill.h / 2.0, token(colors::SURFACE_CONTAINER, 0.85 * a));
    draw_rounded_rectangle_lines(pill.x, pill.y, pill.w, pill.h, pill.h / 2.0, 1.0, token(colors::OUTLINE_VARIANT, 0.2 * a));

    // Speed: - 75 % +
    let speed_on = !view.locked;
    for (r, icon) in [(l.speed_minus, Icon::Minus), (l.speed_plus, Icon::Plus)] {
        draw_button(r, interact(r, p, speed_on), false, speed_on, a);
        draw_icon(icon, r, token(colors::ON_SURFACE, a * if speed_on { 1.0 } else { 0.45 }));
    }
    let (vx, _) = l.speed_value.center();
    let dim = if speed_on { 1.0 } else { 0.6 };
    draw_body_centered("SPEED", vx, l.speed_value.y + 13.0, 10.0, token(colors::ON_SURFACE_VARIANT, a * dim));
    let pct = format!("{}%", (view.speed * 100.0).round() as i32);
    draw_headline_centered(&pct, vx, l.speed_value.y + 36.0, 20.0, token(colors::PRIMARY, a * dim));

    // Play / pause: a filled circle with a soft glow.
    let i = interact(l.play, p, true);
    let (cx, cy) = l.play.center();
    let r = l.play.w / 2.0 * if i.pressed { 0.94 } else { 1.0 };
    draw_circle(cx, cy, r + 6.0, token(colors::PRIMARY_DIM, 0.18 * a));
    draw_circle(cx, cy, r, token(colors::PRIMARY, a));
    if i.hovered {
        draw_circle(cx, cy, r, token(colors::ON_SURFACE, 0.15 * a));
    }
    let icon = if view.paused { Icon::Play } else { Icon::Pause };
    draw_icon(icon, l.play, token(colors::SURFACE_CONTAINER, a));

    draw_toggle(l.wait, Icon::Wait, "WAIT", view.wait_mode, !view.locked, p, a);
    draw_toggle(l.looped, Icon::Loop, "LOOP", view.looper.is_some(), !view.locked, p, a);

    let vol = l.volume;
    draw_button(vol, interact(vol, p, true), view.modal == Modal::Volume, true, a);
    draw_icon(volume_icon(view.gain, view.muted), vol, token(colors::ON_SURFACE, a));
    let set = l.settings;
    draw_button(set, interact(set, p, true), view.modal == Modal::Settings, true, a);
    draw_icon(Icon::Gear, set, token(colors::ON_SURFACE, a));
}

#[cfg(test)]
mod tests {
    use super::super::layout::hud_layout;
    use super::super::logic::Modal;
    use super::super::HudAction;
    use super::*;

    fn click(l: &HudLayout, locked: bool, r: super::super::layout::Rect) -> Option<HudAction> {
        let (x, y) = r.center();
        action_for_click(l, locked, x, y)
    }

    #[test]
    fn pill_actions_match_controls() {
        let l = hud_layout(1920.0, 1080.0);
        assert_eq!(click(&l, false, l.speed_minus), Some(HudAction::SpeedSteps(-1)));
        assert_eq!(click(&l, false, l.speed_plus), Some(HudAction::SpeedSteps(1)));
        assert_eq!(click(&l, false, l.play), Some(HudAction::TogglePause));
        assert_eq!(click(&l, false, l.wait), Some(HudAction::ToggleWait));
        assert_eq!(click(&l, false, l.looped), Some(HudAction::ToggleLoop));
        assert_eq!(click(&l, false, l.volume), Some(HudAction::SetModal(Modal::Volume)));
        assert_eq!(click(&l, false, l.settings), Some(HudAction::SetModal(Modal::Settings)));
        // The close button opens the pause card; leaving is the card's Leave button.
        assert_eq!(click(&l, false, l.close), Some(HudAction::SetModal(Modal::Pause)));
        assert_eq!(action_for_click(&l, false, 5.0, 900.0), None);
    }

    #[test]
    fn locked_lessons_ignore_speed_wait_and_loop() {
        let l = hud_layout(1920.0, 1080.0);
        for r in [l.speed_minus, l.speed_plus, l.wait, l.looped] {
            assert_eq!(click(&l, true, r), None);
        }
        // Pause, volume, settings and close still work in a lesson.
        assert_eq!(click(&l, true, l.play), Some(HudAction::TogglePause));
        assert_eq!(click(&l, true, l.volume), Some(HudAction::SetModal(Modal::Volume)));
        assert_eq!(click(&l, true, l.close), Some(HudAction::SetModal(Modal::Pause)));
    }

    #[test]
    fn volume_icon_follows_gain_and_mute() {
        assert_eq!(volume_icon(0.0, false), Icon::Volume(0));
        assert_eq!(volume_icon(1.0, true), Icon::Muted);
        assert_eq!(volume_icon(0.3, false), Icon::Volume(1));
        assert_eq!(volume_icon(0.8, false), Icon::Volume(2));
        assert_eq!(volume_icon(1.4, false), Icon::Volume(3));
    }
}
