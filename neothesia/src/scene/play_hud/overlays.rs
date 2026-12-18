//! The overlays of the play screen: the pause card, the 3-2-1 countdown and the Wait cue.

use crate::gfx::{HEADLINE, draw_circle, draw_rectangle, draw_rounded_rectangle, draw_rounded_rectangle_lines, measure_text};
use crate::scene::ply_fonts::{draw_body, draw_body_centered, draw_headline, draw_headline_centered};
use neothesia_core::design::{colors, radius};

use super::layout::{KEYBOARD_H, Rect};
use super::logic::{self, countdown_digit};
use super::widgets::{Icon, Pointer, draw_button, draw_icon, interact, token};
use super::{HudAction, HudView};

const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
/// Names shown before the rest collapse into `+N`.
const MAX_NAMES: usize = 4;

/// Note names for the Wait cue: `C4 · E4`, sharps as `C#4`, at most four then `+N`.
pub fn note_names(notes: &[u8]) -> String {
    let name = |n: &u8| format!("{}{}", NAMES[(*n % 12) as usize], (*n as i32 / 12) - 1);
    let shown: Vec<String> = notes.iter().take(MAX_NAMES).map(name).collect();
    let mut text = shown.join(" \u{00B7} ");
    if notes.len() > MAX_NAMES {
        text.push_str(&format!(" +{}", notes.len() - MAX_NAMES));
    }
    text
}

/// The countdown numeral and how it is drawn right now: `(digit, scale, alpha)`. Each digit
/// pops in large and settles, then fades a little before the next one.
pub fn countdown_pose(playback_time: f32, lead_in: f32) -> Option<(u8, f32, f32)> {
    let digit = countdown_digit(playback_time, lead_in)?;
    let into_digit = digit as f32 - (-playback_time / lead_in * 3.0); // 0 at its start, 1 at its end
    let f = into_digit.clamp(0.0, 1.0);
    let settle = (f / 0.35).min(1.0);
    let scale = 1.0 + 0.35 * (1.0 - settle) * (1.0 - settle);
    let alpha = if f > 0.8 { 1.0 - (f - 0.8) / 0.2 * 0.6 } else { 1.0 };
    Some((digit, scale, alpha))
}

pub struct PauseLayout {
    pub card: Rect,
    pub resume: Rect,
    pub restart: Rect,
    pub leave: Rect,
}

pub fn pause_layout(canvas_w: f32, canvas_h: f32) -> PauseLayout {
    const W: f32 = 440.0;
    const H: f32 = 352.0;
    const BTN_H: f32 = 56.0;
    let card = Rect::new((canvas_w - W) / 2.0, ((canvas_h - H) / 2.0).max(0.0), W, H);
    let (x, w) = (card.x + 32.0, card.w - 64.0);
    let top = card.y + 128.0;
    PauseLayout {
        card,
        resume: Rect::new(x, top, w, BTN_H),
        restart: Rect::new(x, top + BTN_H + 12.0, w, BTN_H),
        leave: Rect::new(x, top + 2.0 * (BTN_H + 12.0), w, BTN_H),
    }
}

/// What a press at (x, y) does on the pause card.
pub fn pause_action_at(l: &PauseLayout, x: f32, y: f32) -> Option<HudAction> {
    [
        (l.resume, HudAction::Resume),
        (l.restart, HudAction::Restart),
        (l.leave, HudAction::Leave),
    ]
    .into_iter()
    .find(|(r, _)| r.contains(x, y))
    .map(|(_, a)| a)
}

/// The big 3-2-1 over the waterfall during the lead-in.
pub fn render_countdown(view: &HudView, canvas: (f32, f32)) {
    let Some((digit, scale, alpha)) = countdown_pose(view.playback_time, view.lead_in) else {
        return;
    };
    let size = 220.0 * scale;
    let cy = canvas.1 * 0.42 + size * 0.35;
    draw_headline_centered(&digit.to_string(), canvas.0 / 2.0, cy + 6.0, size, token(colors::BLACK, 0.35 * alpha));
    draw_headline_centered(&digit.to_string(), canvas.0 / 2.0, cy, size, token(colors::PRIMARY, alpha));
}

/// A pulsing chip above the keyboard naming the notes the song is waiting for.
pub fn render_wait_chip(view: &HudView, canvas: (f32, f32), clock: f32) {
    if !view.wait_mode || view.waiting_notes.is_empty() || view.paused || view.modal != logic::Modal::None {
        return;
    }
    let text = format!("Waiting for {}", note_names(&view.waiting_notes));
    let w = measure_text(&text, Some(&crate::gfx::BODY), 18, 1.0).width + 64.0;
    let top = if view.keyboard_top > 0.0 { view.keyboard_top } else { canvas.1 - KEYBOARD_H - 20.0 };
    let r = Rect::new((canvas.0 - w) / 2.0, top - 64.0, w, 44.0);
    let pulse = 0.5 + 0.5 * (clock * 4.0).sin();
    draw_rounded_rectangle(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0, 26.0, token(colors::PRIMARY, 0.10 + 0.08 * pulse));
    draw_rounded_rectangle(r.x, r.y, r.w, r.h, 22.0, token(colors::SURFACE_CONTAINER_HIGH, 0.94));
    draw_rounded_rectangle_lines(r.x, r.y, r.w, r.h, 22.0, 1.0, token(colors::PRIMARY, 0.35 + 0.35 * pulse));
    draw_circle(r.x + 24.0, r.center().1, 6.0, token(colors::PRIMARY, 0.5 + 0.5 * pulse));
    draw_body(&text, r.x + 42.0, r.y + 29.0, 18.0, token(colors::ON_SURFACE, 1.0));
}

/// The pause card over a dimmed screen.
pub fn render_pause(view: &HudView, canvas: (f32, f32), p: &Pointer) {
    draw_rectangle(0.0, 0.0, canvas.0, canvas.1, token(colors::BLACK, 0.62));
    let l = pause_layout(canvas.0, canvas.1);
    let c = l.card;
    draw_rounded_rectangle(c.x - 2.0, c.y + 8.0, c.w + 4.0, c.h + 4.0, radius::LG + 2.0, token(colors::BLACK, 0.4));
    draw_rounded_rectangle(c.x, c.y, c.w, c.h, radius::LG, token(colors::SURFACE_CONTAINER_HIGH, 0.97));
    draw_rounded_rectangle_lines(c.x, c.y, c.w, c.h, radius::LG, 1.0, token(colors::OUTLINE_VARIANT, 0.2));

    draw_body_centered("PAUSED", c.center().0, c.y + 48.0, 13.0, token(colors::ON_SURFACE_VARIANT, 1.0));
    let title = logic::truncate_to_width(view.title, c.w - 64.0, |s| measure_text(s, Some(&HEADLINE), 26, 1.0).width);
    draw_headline_centered(&title, c.center().0, c.y + 92.0, 26.0, token(colors::ON_SURFACE, 1.0));

    // Resume is the one primary action; Restart and Leave are quieter.
    let i = interact(l.resume, p, true);
    let r = l.resume;
    draw_rounded_rectangle(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0, radius::MD + 4.0, token(colors::PRIMARY_DIM, 0.14));
    draw_rounded_rectangle(r.x, r.y, r.w, r.h, radius::MD, token(colors::PRIMARY, if i.hovered { 1.0 } else { 0.92 }));
    let dark = token(colors::BACKGROUND, 1.0);
    draw_icon(Icon::Play, Rect::new(r.x + 8.0, r.y, 56.0, r.h), dark);
    draw_headline("Resume", r.x + 72.0, r.y + 36.0, 20.0, dark);
    draw_body("Space", r.right() - 70.0, r.y + 34.0, 13.0, token(colors::BACKGROUND, 0.7));

    for (rect, icon, label, color) in [
        (l.restart, Icon::Restart, "Restart", colors::ON_SURFACE),
        (l.leave, Icon::Leave, "Leave", colors::ERROR),
    ] {
        draw_button(rect, interact(rect, p, true), false, true, 1.0);
        draw_icon(icon, Rect::new(rect.x + 8.0, rect.y, 56.0, rect.h), token(color, 1.0));
        draw_headline(label, rect.x + 72.0, rect.y + 36.0, 20.0, token(color, 1.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::play_hud::HudAction;

    #[test]
    fn note_names_formats_and_caps() {
        assert_eq!(note_names(&[60, 64]), "C4 \u{00B7} E4");
        assert_eq!(note_names(&[61]), "C#4");
        assert_eq!(note_names(&[21, 108]), "A0 \u{00B7} C8");
        assert_eq!(note_names(&[60, 62, 64, 65]), "C4 \u{00B7} D4 \u{00B7} E4 \u{00B7} F4");
        assert_eq!(note_names(&[60, 62, 64, 65, 67]), "C4 \u{00B7} D4 \u{00B7} E4 \u{00B7} F4 +1");
        assert_eq!(note_names(&[]), "");
    }

    #[test]
    fn countdown_pose_scales_in_each_digit() {
        let (digit, scale, alpha) = countdown_pose(-3.0, 3.0).unwrap();
        assert_eq!(digit, 3);
        assert!(scale > 1.3 && alpha > 0.99, "a digit pops in large and solid: {scale} {alpha}");
        let (digit, scale, _) = countdown_pose(-2.5, 3.0).unwrap();
        assert_eq!((digit, scale), (3, 1.0), "settled by mid-digit");
        let (digit, _, alpha) = countdown_pose(-0.05, 3.0).unwrap();
        assert_eq!(digit, 1);
        assert!(alpha < 1.0, "the last moments of a digit fade");
        assert!(countdown_pose(0.0, 3.0).is_none());
        assert!(countdown_pose(-1.0, 0.0).is_none());
    }

    #[test]
    fn pause_buttons_map_to_actions() {
        let l = pause_layout(1920.0, 1080.0);
        let at = |r: Rect| pause_action_at(&l, r.center().0, r.center().1);
        assert_eq!(at(l.resume), Some(HudAction::Resume));
        assert_eq!(at(l.restart), Some(HudAction::Restart));
        assert_eq!(at(l.leave), Some(HudAction::Leave));
        assert_eq!(pause_action_at(&l, 5.0, 5.0), None);
        assert!(l.card.right() <= 1920.0 && l.card.bottom() <= 1080.0);
        assert!(l.resume.h >= 40.0 && l.restart.h >= 40.0 && l.leave.h >= 40.0);
    }
}
