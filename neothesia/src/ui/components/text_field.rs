//! A single-line text box. Typing comes from `crate::gfx` (egui text events); the field
//! keeps its own text and focus.

use crate::gfx::prelude::*;
use crate::scene::courses::ui::{hit, rgb};
use crate::scene::ply_fonts;
use neothesia_core::design::colors;

pub struct TextField {
    pub text: String,
    pub focused: bool,
    pub max_chars: usize,
    pub placeholder: &'static str,
    allow: fn(char) -> bool,
}

fn any_char(_: char) -> bool {
    true
}

impl TextField {
    pub fn new(max_chars: usize, placeholder: &'static str) -> Self {
        Self { text: String::new(), focused: false, max_chars, placeholder, allow: any_char }
    }

    /// Only characters for which `allow` is true are accepted.
    pub fn allowing(mut self, allow: fn(char) -> bool) -> Self {
        self.allow = allow;
        self
    }

    pub fn with_text(mut self, text: &str) -> Self {
        self.text = text.chars().filter(|c| (self.allow)(*c)).take(self.max_chars).collect();
        self
    }

    /// Apply typed text and backspaces (pure, so it can be tested).
    pub fn type_in(&mut self, typed: &str, backspaces: usize) {
        for _ in 0..backspaces {
            self.text.pop();
        }
        for c in typed.chars() {
            if self.text.chars().count() >= self.max_chars {
                break;
            }
            if !c.is_control() && (self.allow)(c) {
                self.text.push(c);
            }
        }
    }

    /// Draw the field and handle input. Returns true when Enter was pressed in it.
    pub fn render(&mut self, x: f32, y: f32, w: f32, h: f32, (mx, my, pressed): (f32, f32, bool)) -> bool {
        if pressed {
            self.focused = hit(mx, my, x, y, w, h);
        }
        let mut submitted = false;
        if self.focused {
            self.type_in(&crate::gfx::typed_text(), crate::gfx::backspaces());
            submitted = is_key_pressed(KeyCode::Enter);
        }
        draw_rectangle(x, y, w, h, rgb(colors::SURFACE_CONTAINER_HIGHEST));
        if self.focused {
            draw_rectangle_lines(x, y, w, h, 2.0, rgb(colors::PRIMARY));
        }
        let size = (h * 0.5).max(14.0);
        let baseline = y + h / 2.0 + size * 0.35;
        if self.text.is_empty() && !self.focused {
            ply_fonts::draw_body(self.placeholder, x + 12.0, baseline, size, rgb(colors::OUTLINE));
        } else {
            // Keep the end of the text visible.
            let mut shown: String = self.text.clone();
            while shown.chars().count() > 1
                && measure_text(&shown, ply_fonts::body_font(), size as u16, 1.0).width > w - 28.0
            {
                shown.remove(0);
            }
            ply_fonts::draw_body(&shown, x + 12.0, baseline, size, rgb(colors::ON_SURFACE));
            if self.focused && (get_time() * 2.0) as i64 % 2 == 0 {
                let tw = measure_text(&shown, ply_fonts::body_font(), size as u16, 1.0).width;
                draw_rectangle(x + 13.0 + tw, y + 8.0, 2.0, h - 16.0, rgb(colors::ON_SURFACE));
            }
        }
        submitted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_and_backspace() {
        let mut f = TextField::new(5, "");
        f.type_in("abc", 0);
        assert_eq!(f.text, "abc");
        f.type_in("", 1);
        assert_eq!(f.text, "ab");
        f.type_in("cdefgh", 0);
        assert_eq!(f.text, "abcde", "capped at max_chars");
        f.type_in("", 9);
        assert_eq!(f.text, "");
    }

    #[test]
    fn filter_rejects_characters() {
        let mut f = TextField::new(10, "").allowing(|c| c.is_ascii_digit());
        f.type_in("a1b2 3", 0);
        assert_eq!(f.text, "123");
    }
}
