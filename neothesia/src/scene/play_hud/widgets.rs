//! Drawing and interaction helpers shared by the play-screen controls.

use crate::gfx::{
    self, BODY, Color, MouseButton, Vec2, draw_circle, draw_circle_lines, draw_line,
    draw_rounded_rectangle, draw_rounded_rectangle_lines, draw_triangle, is_mouse_button_down,
    is_mouse_button_pressed, measure_text,
};
use crate::scene::ply_fonts::draw_body;
use crate::virtual_resolution::{vh, vmouse, vw};
use neothesia_core::design::{colors, radius};

use super::layout::Rect;

/// A design-system colour with an opacity.
pub fn token(c: (u8, u8, u8), alpha: f32) -> Color {
    let (r, g, b) = colors::to_normalized(c);
    Color::new(r, g, b, alpha.clamp(0.0, 1.0))
}

/// The pointer on the virtual canvas for this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Pointer {
    pub x: f32,
    pub y: f32,
    pub down: bool,
    pub just_pressed: bool,
}

impl Pointer {
    pub fn now() -> Pointer {
        let (x, y) = vmouse();
        Pointer {
            x,
            y,
            down: is_mouse_button_down(MouseButton::Left),
            just_pressed: is_mouse_button_pressed(MouseButton::Left),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Interaction {
    pub hovered: bool,
    pub pressed: bool,
    pub clicked: bool,
}

/// What the pointer does to `rect`. A click is the press itself (like the old controls);
/// a disabled control ignores the pointer completely.
pub fn interact(rect: Rect, p: &Pointer, enabled: bool) -> Interaction {
    let hovered = enabled && rect.contains(p.x, p.y);
    Interaction {
        hovered,
        pressed: hovered && p.down,
        clicked: hovered && p.just_pressed,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Play,
    Pause,
    Minus,
    Plus,
    Wait,
    Loop,
    /// Loudness bars, 0 to 3.
    Volume(u8),
    Muted,
    Gear,
    Close,
    Lock,
    Restart,
    Leave,
}

fn speaker(cx: f32, cy: f32, u: f32, color: Color) {
    draw_rounded_rectangle(cx - 12.0 * u, cy - 4.0 * u, 5.0 * u, 8.0 * u, 1.0 * u, color);
    let (a, b) = (Vec2::new(cx - 7.0 * u, cy - 4.0 * u), Vec2::new(cx - 7.0 * u, cy + 4.0 * u));
    let (c, d) = (Vec2::new(cx + 1.0 * u, cy + 9.0 * u), Vec2::new(cx + 1.0 * u, cy - 9.0 * u));
    draw_triangle(a, b, c, color);
    draw_triangle(a, c, d, color);
}

/// An icon drawn from shapes inside `r` (sized for a 48 px box, scaled with `r`).
pub fn draw_icon(icon: Icon, r: Rect, color: Color) {
    let (cx, cy) = r.center();
    let u = r.w.min(r.h) / 48.0;
    let t = 2.5 * u;
    match icon {
        Icon::Play => draw_triangle(
            Vec2::new(cx - 6.0 * u, cy - 9.0 * u),
            Vec2::new(cx - 6.0 * u, cy + 9.0 * u),
            Vec2::new(cx + 10.0 * u, cy),
            color,
        ),
        Icon::Pause => {
            draw_rounded_rectangle(cx - 8.0 * u, cy - 8.0 * u, 5.0 * u, 16.0 * u, 1.5 * u, color);
            draw_rounded_rectangle(cx + 3.0 * u, cy - 8.0 * u, 5.0 * u, 16.0 * u, 1.5 * u, color);
        }
        Icon::Minus => draw_rounded_rectangle(cx - 8.0 * u, cy - t / 2.0, 16.0 * u, t, t / 2.0, color),
        Icon::Plus => {
            draw_rounded_rectangle(cx - 8.0 * u, cy - t / 2.0, 16.0 * u, t, t / 2.0, color);
            draw_rounded_rectangle(cx - t / 2.0, cy - 8.0 * u, t, 16.0 * u, t / 2.0, color);
        }
        Icon::Wait => {
            draw_circle_lines(cx, cy, 10.0 * u, 2.0 * u, color);
            draw_line(cx, cy, cx, cy - 6.0 * u, 2.0 * u, color);
            draw_line(cx, cy, cx + 4.0 * u, cy + 2.0 * u, 2.0 * u, color);
        }
        Icon::Loop => {
            draw_rounded_rectangle_lines(cx - 10.0 * u, cy - 6.0 * u, 20.0 * u, 12.0 * u, 6.0 * u, 2.0 * u, color);
            draw_triangle(
                Vec2::new(cx + 1.0 * u, cy - 11.0 * u),
                Vec2::new(cx + 1.0 * u, cy - 1.0 * u),
                Vec2::new(cx + 8.0 * u, cy - 6.0 * u),
                color,
            );
        }
        Icon::Volume(level) => {
            speaker(cx - 3.0 * u, cy, u, color);
            for i in 0..level.min(3) as usize {
                let x = cx + (6.0 + 4.0 * i as f32) * u;
                let half = (3.0 + 3.0 * i as f32) * u;
                draw_line(x, cy - half, x, cy + half, 2.0 * u, color);
            }
        }
        Icon::Muted => {
            speaker(cx - 3.0 * u, cy, u, color);
            draw_line(cx + 5.0 * u, cy - 5.0 * u, cx + 13.0 * u, cy + 5.0 * u, 2.0 * u, color);
            draw_line(cx + 13.0 * u, cy - 5.0 * u, cx + 5.0 * u, cy + 5.0 * u, 2.0 * u, color);
        }
        Icon::Gear => {
            draw_circle_lines(cx, cy, 7.0 * u, 2.5 * u, color);
            for k in 0..8 {
                let a = k as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = a.sin_cos();
                draw_line(cx + 8.0 * u * c, cy + 8.0 * u * s, cx + 11.5 * u * c, cy + 11.5 * u * s, 3.0 * u, color);
            }
        }
        Icon::Close => {
            draw_line(cx - 7.0 * u, cy - 7.0 * u, cx + 7.0 * u, cy + 7.0 * u, t, color);
            draw_line(cx + 7.0 * u, cy - 7.0 * u, cx - 7.0 * u, cy + 7.0 * u, t, color);
        }
        Icon::Lock => {
            draw_rounded_rectangle(cx - 8.0 * u, cy - 2.0 * u, 16.0 * u, 12.0 * u, 2.0 * u, color);
            draw_rounded_rectangle_lines(cx - 5.0 * u, cy - 10.0 * u, 10.0 * u, 12.0 * u, 5.0 * u, 2.0 * u, color);
        }
        Icon::Restart => {
            draw_circle_lines(cx, cy, 9.0 * u, 2.5 * u, color);
            draw_triangle(
                Vec2::new(cx - 2.0 * u, cy - 14.0 * u),
                Vec2::new(cx - 2.0 * u, cy - 4.0 * u),
                Vec2::new(cx + 6.0 * u, cy - 9.0 * u),
                color,
            );
        }
        Icon::Leave => {
            draw_rounded_rectangle_lines(cx - 12.0 * u, cy - 10.0 * u, 10.0 * u, 20.0 * u, 2.0 * u, 2.0 * u, color);
            draw_line(cx - 4.0 * u, cy, cx + 8.0 * u, cy, t, color);
            draw_triangle(
                Vec2::new(cx + 8.0 * u, cy - 5.0 * u),
                Vec2::new(cx + 8.0 * u, cy + 5.0 * u),
                Vec2::new(cx + 14.0 * u, cy),
                color,
            );
        }
    }
}

/// A control's background: surface fill, ghost border, hover and pressed tints, and for an
/// active (switched-on) control a primary border with a soft glow. `alpha` is the HUD fade.
pub fn draw_button(r: Rect, i: Interaction, active: bool, enabled: bool, alpha: f32) {
    let a = alpha * if enabled { 1.0 } else { 0.45 };
    let rad = radius::MD;
    if active {
        draw_rounded_rectangle(r.x - 4.0, r.y - 4.0, r.w + 8.0, r.h + 8.0, rad + 4.0, token(colors::PRIMARY_DIM, 0.10 * a));
    }
    draw_rounded_rectangle(r.x, r.y, r.w, r.h, rad, token(colors::SURFACE_CONTAINER_HIGHEST, a));
    if active {
        draw_rounded_rectangle(r.x, r.y, r.w, r.h, rad, token(colors::PRIMARY, 0.16 * a));
        draw_rounded_rectangle_lines(r.x, r.y, r.w, r.h, rad, 1.0, token(colors::PRIMARY, a));
    } else {
        draw_rounded_rectangle_lines(r.x, r.y, r.w, r.h, rad, 1.0, token(colors::OUTLINE_VARIANT, 0.2 * a));
    }
    if i.pressed {
        draw_rounded_rectangle(r.x, r.y, r.w, r.h, rad, token(colors::PRIMARY, 0.18 * a));
    } else if i.hovered {
        draw_rounded_rectangle(r.x, r.y, r.w, r.h, rad, token(colors::PRIMARY, 0.10 * a));
    }
}

/// An inverse-surface tooltip below `anchor` (above it near the bottom edge), kept inside the
/// canvas. `shortcut` is shown after the text.
pub fn draw_tooltip(text: &str, shortcut: Option<&str>, anchor: Rect, alpha: f32) {
    let size = 14.0;
    let label = match shortcut {
        Some(k) => format!("{text}   {k}"),
        None => text.to_string(),
    };
    let w = measure_text(&label, Some(&BODY), size as u16, 1.0).width + 24.0;
    let h = 30.0;
    let x = (anchor.center().0 - w / 2.0).clamp(8.0, (vw() - w - 8.0).max(8.0));
    let below = anchor.bottom() + 8.0;
    let y = if below + h > vh() - 8.0 { anchor.y - 8.0 - h } else { below };
    draw_rounded_rectangle(x, y, w, h, 6.0, token((251, 248, 255), 0.96 * alpha));
    draw_body(&label, x + 12.0, y + 20.0, size, token((49, 47, 54), alpha));
}

/// A horizontal slider on `r`. Returns the new value (0–1) while the pointer is down on it.
pub fn slider(r: Rect, value: f32, p: &Pointer, alpha: f32) -> Option<f32> {
    let v = value.clamp(0.0, 1.0);
    let cy = r.center().1;
    draw_rounded_rectangle(r.x, cy - 2.0, r.w, 4.0, 2.0, token(colors::OUTLINE_VARIANT, alpha));
    draw_rounded_rectangle(r.x, cy - 2.0, r.w * v, 4.0, 2.0, token(colors::PRIMARY, alpha));
    draw_circle(r.x + r.w * v, cy, 13.0, token(colors::PRIMARY, 0.25 * alpha));
    draw_circle(r.x + r.w * v, cy, 8.0, token(colors::PRIMARY, alpha));
    let hit = Rect::new(r.x - 12.0, r.y, r.w + 24.0, r.h);
    (p.down && hit.contains(p.x, p.y)).then(|| ((p.x - r.x) / r.w).clamp(0.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::{WHITE, begin_frame, end_frame, set_virtual_camera};

    fn ptr(x: f32, y: f32, down: bool, just_pressed: bool) -> Pointer {
        Pointer { x, y, down, just_pressed }
    }

    #[test]
    fn interact_click_needs_press_inside_and_enabled() {
        let r = Rect::new(100.0, 100.0, 50.0, 50.0);
        let i = interact(r, &ptr(120.0, 120.0, true, true), true);
        assert!(i.hovered && i.pressed && i.clicked);
        let i = interact(r, &ptr(120.0, 120.0, true, false), true);
        assert!(i.hovered && i.pressed && !i.clicked, "holding is not a new click");
        let i = interact(r, &ptr(120.0, 120.0, false, false), true);
        assert!(i.hovered && !i.pressed && !i.clicked);
        let i = interact(r, &ptr(10.0, 10.0, true, true), true);
        assert!(!i.hovered && !i.pressed && !i.clicked);
        let i = interact(r, &ptr(120.0, 120.0, true, true), false);
        assert!(!i.hovered && !i.pressed && !i.clicked, "disabled controls ignore the pointer");
    }

    #[test]
    fn every_icon_draws_something() {
        let icons = [
            Icon::Play,
            Icon::Pause,
            Icon::Minus,
            Icon::Plus,
            Icon::Wait,
            Icon::Loop,
            Icon::Volume(0),
            Icon::Volume(3),
            Icon::Muted,
            Icon::Gear,
            Icon::Close,
            Icon::Lock,
            Icon::Restart,
            Icon::Leave,
        ];
        for icon in icons {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(960.0, 540.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                begin_frame(ui.ctx());
                set_virtual_camera();
                draw_icon(icon, Rect::new(0.0, 0.0, 48.0, 48.0), WHITE);
                end_frame();
            });
            out.textures_delta.clear();
            assert!(!out.shapes.is_empty(), "{icon:?} drew nothing");
        }
    }
}
