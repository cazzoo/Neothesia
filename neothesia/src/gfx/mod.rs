//! Immediate-mode drawing and input on top of egui.
//!
//! The screens were written against a small "draw a rectangle, draw some text,
//! was the mouse pressed" API. This module provides that API on egui's painter
//! and input state, so every screen runs on egui without a rewrite.
//!
//! The app calls [`begin_frame`] at the start of each egui pass and
//! [`end_frame`] when it is done. Between the two, the free functions here
//! draw into one egui layer, in call order.
//!
//! Screens draw in a virtual 1920×1080 space ([`set_virtual_camera`]); the
//! layer scales and letterboxes it into the window. [`set_default_camera`]
//! switches back to window coordinates (egui points).

mod color;
mod input;
mod text;

pub use color::*;
pub use input::*;
pub use text::*;

use std::cell::RefCell;
use std::time::Instant;

use egui::{Pos2, Rect, Shape, Stroke, pos2, vec2 as evec2};

/// Everything a screen file needs: `use crate::gfx::prelude::*;`.
pub mod prelude {
    pub use super::{
        Color, KeyCode, MouseButton, Vec2, WHITE, YELLOW, clear_background, draw_circle,
        draw_circle_lines, draw_line, draw_rectangle, draw_rectangle_lines, draw_text,
        draw_triangle, get_time, is_key_pressed, is_mouse_button_down, is_mouse_button_pressed,
        measure_text, mouse_wheel, set_default_camera,
    };
}

/// A 2D vector (only what the screens use).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    pub x: f32,
    pub y: f32,
}

impl Vec2 {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// The virtual canvas the screens draw on.
pub const VIRTUAL_W: f32 = 1920.0;
pub const VIRTUAL_H: f32 = 1080.0;

/// Maps drawing coordinates to egui points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub scale: f32,
    pub offset: egui::Vec2,
}

impl Transform {
    pub const IDENTITY: Transform = Transform {
        scale: 1.0,
        offset: egui::Vec2::ZERO,
    };

    /// Fit the virtual canvas inside `screen`, centred, keeping its aspect ratio.
    pub fn letterbox(screen: Rect) -> Self {
        let scale = (screen.width() / VIRTUAL_W).min(screen.height() / VIRTUAL_H);
        let offset = evec2(
            screen.min.x + (screen.width() - VIRTUAL_W * scale) / 2.0,
            screen.min.y + (screen.height() - VIRTUAL_H * scale) / 2.0,
        );
        Self { scale, offset }
    }

    pub fn apply(&self, x: f32, y: f32) -> Pos2 {
        pos2(x * self.scale + self.offset.x, y * self.scale + self.offset.y)
    }

    pub fn invert(&self, p: Pos2) -> (f32, f32) {
        ((p.x - self.offset.x) / self.scale, (p.y - self.offset.y) / self.scale)
    }

    /// The same mapping moved by `dx`, `dy` drawing units: for screen shake, which moves
    /// what is painted but never the pointer mapping.
    pub fn shaken(&self, dx: f32, dy: f32) -> Transform {
        Transform {
            scale: self.scale,
            offset: self.offset + evec2(dx * self.scale, dy * self.scale),
        }
    }
}

struct Frame {
    painter: egui::Painter,
    screen: Rect,
    transform: Transform,
    virtual_on: bool,
    /// Screen shake in virtual-canvas units: moves what is painted, never the pointer mapping.
    shake: (f32, f32),
    /// Shapes outside this rectangle (egui points) are cut off.
    clip: Rect,
    /// Shapes drawn since the clip last changed.
    shapes: Vec<Shape>,
}

impl Frame {
    /// Hand the pending shapes to egui with the current clip, keeping draw order.
    fn flush(&mut self) {
        if !self.shapes.is_empty() {
            let shapes = std::mem::take(&mut self.shapes);
            self.painter.with_clip_rect(self.clip).extend(shapes);
        }
    }
}

thread_local! {
    static FRAME: RefCell<Option<Frame>> = const { RefCell::new(None) };
}

fn start_instant() -> Instant {
    use std::sync::OnceLock;
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

/// Start drawing a frame into `ctx`. Call once per egui pass, before any screen code.
pub fn begin_frame(ctx: &egui::Context) {
    let screen = ctx.content_rect();
    let layer = egui::LayerId::new(egui::Order::Background, egui::Id::unique("gfx"));
    let painter = egui::Painter::new(ctx.clone(), layer, screen);
    input::capture(ctx);
    text::set_context(ctx);
    FRAME.with_borrow_mut(|f| {
        *f = Some(Frame {
            painter,
            screen,
            transform: Transform::letterbox(screen),
            virtual_on: false,
            shake: (0.0, 0.0),
            clip: screen,
            shapes: Vec::with_capacity(f.as_ref().map_or(1024, |f| f.shapes.capacity())),
        })
    });
}

/// Hand this frame's shapes to egui.
pub fn end_frame() {
    FRAME.with_borrow_mut(|f| {
        if let Some(frame) = f.as_mut() {
            frame.flush();
        }
    });
}

/// Cut off everything drawn from now on outside this rectangle (in the current
/// camera's coordinates), until [`clear_clip`].
pub fn set_clip(x: f32, y: f32, w: f32, h: f32) {
    with_frame(|f| {
        f.flush();
        let t = if f.virtual_on {
            f.transform.shaken(f.shake.0, f.shake.1)
        } else {
            Transform::IDENTITY
        };
        f.clip = rect(&t, x, y, w.max(0.0), h.max(0.0)).intersect(f.screen);
    });
}

/// Stop clipping.
pub fn clear_clip() {
    with_frame(|f| {
        f.flush();
        f.clip = f.screen;
    });
}

/// Draw in the virtual 1920×1080 canvas (letterboxed into the window).
pub fn set_virtual_camera() {
    with_frame(|f| f.virtual_on = true);
}

/// Shift everything painted from now on by `dx`, `dy` virtual px (screen shake). Reset every
/// frame; [`virtual_transform`] and so the pointer mapping stay put.
pub fn set_shake(dx: f32, dy: f32) {
    with_frame(|f| {
        f.flush();
        f.shake = (dx, dy);
    });
}

/// Draw in window coordinates (egui points).
pub fn set_default_camera() {
    with_frame(|f| f.virtual_on = false);
}

/// The virtual-canvas transform for this frame.
pub fn virtual_transform() -> Transform {
    FRAME.with_borrow(|f| {
        f.as_ref()
            .map_or(Transform::IDENTITY, |f| f.transform)
    })
}

/// The window's size in egui points.
pub fn screen_size() -> egui::Vec2 {
    FRAME.with_borrow(|f| {
        f.as_ref()
            .map_or(evec2(VIRTUAL_W, VIRTUAL_H), |f| f.screen.size())
    })
}

pub fn screen_width() -> f32 {
    screen_size().x
}

pub fn screen_height() -> f32 {
    screen_size().y
}

fn with_frame(draw: impl FnOnce(&mut Frame)) {
    FRAME.with_borrow_mut(|f| {
        if let Some(frame) = f.as_mut() {
            draw(frame);
        }
    });
}

/// Run `draw` with the current transform; no-op outside a frame.
fn paint(draw: impl FnOnce(&Transform, &mut Vec<Shape>)) {
    with_frame(|f| {
        let t = if f.virtual_on {
            f.transform.shaken(f.shake.0, f.shake.1)
        } else {
            Transform::IDENTITY
        };
        draw(&t, &mut f.shapes);
    });
}

fn rect(t: &Transform, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_max(t.apply(x, y), t.apply(x + w, y + h))
}

pub fn clear_background(color: Color) {
    with_frame(|f| {
        f.shapes.clear();
        f.shapes.push(Shape::rect_filled(f.screen, 0.0, color.to_egui()));
    });
}

pub fn draw_rectangle(x: f32, y: f32, w: f32, h: f32, color: Color) {
    if w <= 0.0 || h <= 0.0 || color.a <= 0.0 {
        return;
    }
    paint(|t, s| s.push(Shape::rect_filled(rect(t, x, y, w, h), 0.0, color.to_egui())));
}

/// An outline drawn inside the rectangle, like the old API.
pub fn draw_rectangle_lines(x: f32, y: f32, w: f32, h: f32, thickness: f32, color: Color) {
    if color.a <= 0.0 {
        return;
    }
    paint(|t, s| {
        s.push(Shape::rect_stroke(
            rect(t, x, y, w, h),
            0.0,
            Stroke::new(thickness * t.scale, color.to_egui()),
            egui::StrokeKind::Inside,
        ))
    });
}

fn corner(t: &Transform, radius: f32) -> egui::CornerRadius {
    egui::CornerRadius::same((radius * t.scale).round().clamp(0.0, 255.0) as u8)
}

/// A filled rectangle with rounded corners (`radius` in drawing units).
pub fn draw_rounded_rectangle(x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
    if w <= 0.0 || h <= 0.0 || color.a <= 0.0 {
        return;
    }
    paint(|t, s| s.push(Shape::rect_filled(rect(t, x, y, w, h), corner(t, radius), color.to_egui())));
}

/// A rounded outline drawn inside the rectangle.
pub fn draw_rounded_rectangle_lines(x: f32, y: f32, w: f32, h: f32, radius: f32, thickness: f32, color: Color) {
    if w <= 0.0 || h <= 0.0 || color.a <= 0.0 {
        return;
    }
    paint(|t, s| {
        s.push(Shape::rect_stroke(
            rect(t, x, y, w, h),
            corner(t, radius),
            Stroke::new(thickness * t.scale, color.to_egui()),
            egui::StrokeKind::Inside,
        ))
    });
}

pub fn draw_circle(x: f32, y: f32, r: f32, color: Color) {
    if r <= 0.0 || color.a <= 0.0 {
        return;
    }
    paint(|t, s| s.push(Shape::circle_filled(t.apply(x, y), r * t.scale, color.to_egui())));
}

pub fn draw_circle_lines(x: f32, y: f32, r: f32, thickness: f32, color: Color) {
    if r <= 0.0 || color.a <= 0.0 {
        return;
    }
    paint(|t, s| {
        s.push(Shape::circle_stroke(
            t.apply(x, y),
            r * t.scale,
            Stroke::new(thickness * t.scale, color.to_egui()),
        ))
    });
}

pub fn draw_line(x1: f32, y1: f32, x2: f32, y2: f32, thickness: f32, color: Color) {
    if color.a <= 0.0 {
        return;
    }
    paint(|t, s| {
        s.push(Shape::line_segment(
            [t.apply(x1, y1), t.apply(x2, y2)],
            Stroke::new(thickness * t.scale, color.to_egui()),
        ))
    });
}

pub fn draw_triangle(v1: Vec2, v2: Vec2, v3: Vec2, color: Color) {
    if color.a <= 0.0 {
        return;
    }
    paint(|t, s| {
        s.push(Shape::convex_polygon(
            vec![t.apply(v1.x, v1.y), t.apply(v2.x, v2.y), t.apply(v3.x, v3.y)],
            color.to_egui(),
            Stroke::NONE,
        ))
    });
}

/// Seconds since the app started.
pub fn get_time() -> f64 {
    start_instant().elapsed().as_secs_f64()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letterbox_fits_and_centres() {
        let t = Transform::letterbox(Rect::from_min_size(Pos2::ZERO, evec2(1280.0, 720.0)));
        assert!((t.scale - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(t.offset, egui::Vec2::ZERO);

        // A taller window gets bars above and below.
        let t = Transform::letterbox(Rect::from_min_size(Pos2::ZERO, evec2(960.0, 1080.0)));
        assert!((t.scale - 0.5).abs() < 1e-6);
        assert_eq!(t.offset, evec2(0.0, (1080.0 - 540.0) / 2.0));
        let p = t.apply(1920.0, 1080.0);
        assert_eq!(p, pos2(960.0, 810.0));
        assert_eq!(t.invert(p), (1920.0, 1080.0));
    }

    #[test]
    fn clipping_applies_to_shapes_drawn_inside_it_only() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, evec2(960.0, 540.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            begin_frame(ui.ctx());
            set_virtual_camera();
            draw_rectangle(0.0, 0.0, 100.0, 100.0, WHITE);
            set_clip(0.0, 200.0, 1920.0, 400.0);
            draw_rectangle(0.0, 0.0, 100.0, 1000.0, WHITE);
            clear_clip();
            draw_rectangle(0.0, 0.0, 50.0, 50.0, WHITE);
            end_frame();
        });
        out.textures_delta.clear();
        let clips: Vec<Rect> = out
            .shapes
            .iter()
            .filter(|s| matches!(s.shape, Shape::Rect(_)))
            .map(|s| s.clip_rect)
            .collect();
        let screen = Rect::from_min_size(Pos2::ZERO, evec2(960.0, 540.0));
        // Virtual 1920×1080 at half size: the clip is y 100..300 in points.
        let clipped = Rect::from_min_max(pos2(0.0, 100.0), pos2(960.0, 300.0));
        assert_eq!(clips, vec![screen, clipped, screen]);
    }

    #[test]
    fn drawing_outside_a_frame_is_a_no_op() {
        draw_rectangle(0.0, 0.0, 10.0, 10.0, WHITE);
        draw_text("hi", 0.0, 0.0, 20.0, WHITE);
        assert_eq!(screen_width(), VIRTUAL_W);
    }

    #[test]
    fn shaken_moves_drawing_not_input() {
        let t = Transform::letterbox(Rect::from_min_size(Pos2::ZERO, evec2(960.0, 540.0)));
        let s = t.shaken(3.0, -2.0);
        assert_eq!(s.scale, t.scale);
        let moved = s.apply(10.0, 10.0);
        let expected = t.apply(13.0, 8.0);
        assert!((moved.x - expected.x).abs() < 1e-4 && (moved.y - expected.y).abs() < 1e-4);
        // The unshaken transform still maps the same point as before.
        assert_eq!(t.invert(t.apply(10.0, 10.0)), (10.0, 10.0));
    }

    #[test]
    fn set_shake_moves_painting_but_not_the_pointer_mapping() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, evec2(960.0, 540.0))),
            ..Default::default()
        };
        let mut mapping = (Transform::IDENTITY, Transform::IDENTITY);
        let mut out = ctx.run_ui(input, |ui| {
            begin_frame(ui.ctx());
            set_virtual_camera();
            mapping.0 = virtual_transform();
            draw_rectangle(100.0, 100.0, 50.0, 50.0, WHITE);
            set_shake(8.0, -4.0);
            mapping.1 = virtual_transform();
            draw_rectangle(100.0, 100.0, 50.0, 50.0, WHITE);
            end_frame();
        });
        out.textures_delta.clear();
        assert_eq!(mapping.0, mapping.1, "input mapping must not move with the shake");
        let rects: Vec<Rect> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r) => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(rects.len(), 2);
        // Half-size window: 8 virtual px right is 4 points, 4 up is 2 points.
        assert!((rects[1].min.x - rects[0].min.x - 4.0).abs() < 0.01);
        assert!((rects[1].min.y - rects[0].min.y + 2.0).abs() < 0.01);
    }

    #[test]
    fn rounded_rectangle_draws_a_rect_with_corner_radius() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, evec2(960.0, 540.0))),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            begin_frame(ui.ctx());
            set_virtual_camera();
            draw_rounded_rectangle(0.0, 0.0, 100.0, 100.0, 10.0, WHITE);
            draw_rounded_rectangle_lines(0.0, 0.0, 100.0, 100.0, 10.0, 2.0, WHITE);
            draw_rounded_rectangle(0.0, 0.0, 0.0, 100.0, 10.0, WHITE);
            end_frame();
        });
        out.textures_delta.clear();
        let rects: Vec<&egui::epaint::RectShape> = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r) => Some(r),
                _ => None,
            })
            .collect();
        // Filled + outline; the zero-width one is skipped.
        assert_eq!(rects.len(), 2);
        // Half-size window: 10 virtual px is 5 points.
        assert_eq!(rects[0].corner_radius, egui::CornerRadius::same(5));
        assert_eq!(rects[1].corner_radius, egui::CornerRadius::same(5));
    }
}
