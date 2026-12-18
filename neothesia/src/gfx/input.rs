//! Keyboard and mouse state for the current frame, read from egui once per pass.

use std::cell::RefCell;

use egui::{Event, Key, MouseWheelUnit, PointerButton};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    Escape,
    Enter,
    Space,
    Up,
    Down,
    F3,
    R,
    Left,
    Right,
    L,
    W,
    M,
}

impl KeyCode {
    fn to_egui(self) -> Key {
        match self {
            KeyCode::Escape => Key::Escape,
            KeyCode::Enter => Key::Enter,
            KeyCode::Space => Key::Space,
            KeyCode::Up => Key::ArrowUp,
            KeyCode::Down => Key::ArrowDown,
            KeyCode::F3 => Key::F3,
            KeyCode::R => Key::R,
            KeyCode::Left => Key::ArrowLeft,
            KeyCode::Right => Key::ArrowRight,
            KeyCode::L => Key::L,
            KeyCode::W => Key::W,
            KeyCode::M => Key::M,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
}

impl MouseButton {
    fn to_egui(self) -> PointerButton {
        match self {
            MouseButton::Left => PointerButton::Primary,
        }
    }
}

/// What happened since the last frame.
#[derive(Default)]
struct Input {
    /// Keys that went down this frame (key repeat excluded).
    pressed: Vec<Key>,
    buttons_pressed: Vec<PointerButton>,
    buttons_down: Vec<PointerButton>,
    pointer: egui::Pos2,
    /// Wheel movement in notches (+y is away from the user).
    wheel: egui::Vec2,
    /// Text typed this frame (printable characters, pasted text).
    typed: String,
    /// Backspace presses this frame, key repeat included.
    backspaces: usize,
    fps: f32,
}

thread_local! {
    static INPUT: RefCell<Input> = RefCell::new(Input::default());
}

/// Points per wheel notch, for devices that report pixels.
const POINTS_PER_NOTCH: f32 = 50.0;

pub(super) fn capture(ctx: &egui::Context) {
    ctx.input(|i| {
        INPUT.with_borrow_mut(|s| {
            s.pressed.clear();
            s.buttons_pressed.clear();
            s.wheel = egui::Vec2::ZERO;
            s.typed.clear();
            s.backspaces = 0;
            for event in &i.events {
                match event {
                    Event::Key {
                        key: Key::Backspace,
                        pressed: true,
                        ..
                    } => s.backspaces += 1,
                    Event::Key {
                        key,
                        pressed: true,
                        repeat: false,
                        ..
                    } => s.pressed.push(*key),
                    Event::Text(t) | Event::Paste(t) => {
                        s.typed.extend(t.chars().filter(|c| !c.is_control()));
                    }
                    Event::PointerButton {
                        button, pressed, ..
                    } => {
                        if *pressed {
                            s.buttons_pressed.push(*button);
                        }
                    }
                    Event::MouseWheel { unit, delta, .. } => {
                        s.wheel += match unit {
                            MouseWheelUnit::Line => *delta,
                            MouseWheelUnit::Point => *delta / POINTS_PER_NOTCH,
                            MouseWheelUnit::Page => *delta * 3.0,
                        };
                    }
                    _ => {}
                }
            }
            s.buttons_down.clear();
            for b in [
                PointerButton::Primary,
                PointerButton::Secondary,
                PointerButton::Middle,
            ] {
                if i.pointer.button_down(b) {
                    s.buttons_down.push(b);
                }
            }
            if let Some(p) = i.pointer.latest_pos() {
                s.pointer = p;
            }
            if i.stable_dt > 0.0 {
                s.fps = 1.0 / i.stable_dt;
            }
        })
    });
}

pub fn is_key_pressed(key: KeyCode) -> bool {
    INPUT.with_borrow(|s| s.pressed.contains(&key.to_egui()))
}

/// Printable text typed (or pasted) this frame.
pub fn typed_text() -> String {
    INPUT.with_borrow(|s| s.typed.clone())
}

/// Backspace presses this frame.
pub fn backspaces() -> usize {
    INPUT.with_borrow(|s| s.backspaces)
}

pub fn is_mouse_button_pressed(button: MouseButton) -> bool {
    INPUT.with_borrow(|s| s.buttons_pressed.contains(&button.to_egui()))
}

pub fn is_mouse_button_down(button: MouseButton) -> bool {
    INPUT.with_borrow(|s| s.buttons_down.contains(&button.to_egui()))
}

/// Pointer position in window coordinates (egui points).
pub fn mouse_position() -> (f32, f32) {
    INPUT.with_borrow(|s| (s.pointer.x, s.pointer.y))
}

/// Wheel movement this frame, in notches.
pub fn mouse_wheel() -> (f32, f32) {
    INPUT.with_borrow(|s| (s.wheel.x, s.wheel.y))
}

pub fn get_fps() -> i32 {
    INPUT.with_borrow(|s| s.fps.round() as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_keys_map_to_egui() {
        assert_eq!(KeyCode::Left.to_egui(), Key::ArrowLeft);
        assert_eq!(KeyCode::Right.to_egui(), Key::ArrowRight);
        assert_eq!(KeyCode::L.to_egui(), Key::L);
        assert_eq!(KeyCode::W.to_egui(), Key::W);
        assert_eq!(KeyCode::M.to_egui(), Key::M);
    }
}
