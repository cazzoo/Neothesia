//! Text: the game's fonts, drawing at a baseline, and measuring.
//!
//! Each family ends with egui's symbol and emoji fonts, so characters the
//! main fonts lack (★, ✓, 👤 …) fall back to a real glyph instead of a box.

use std::cell::RefCell;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontId, Shape};

use super::{Color, Transform, paint};

const SPACE_GROTESK: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../assets/fonts/SpaceGrotesk.ttf"
));
const INTER: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../assets/fonts/Inter-Regular.ttf"
));

/// Which typeface to draw with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Font {
    /// Space Grotesk, for titles.
    Headline,
    /// Inter, for everything else.
    Body,
}

impl Font {
    fn family(self) -> FontFamily {
        match self {
            Font::Headline => FontFamily::Name("headline".into()),
            Font::Body => FontFamily::Proportional,
        }
    }
}

pub static HEADLINE: Font = Font::Headline;
pub static BODY: Font = Font::Body;

/// The game's fonts, each followed by egui's symbol and emoji fallbacks.
pub fn font_definitions() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    defs.font_data.insert(
        "SpaceGrotesk".into(),
        Arc::new(FontData::from_static(SPACE_GROTESK)),
    );
    defs.font_data
        .insert("Inter".into(), Arc::new(FontData::from_static(INTER)));

    // egui's defaults: [Ubuntu-Light, egui-icons, NotoEmoji, emoji-icon-font].
    let fallbacks = defs.families[&FontFamily::Proportional].clone();
    let with_fallbacks = |first: &[&str]| -> Vec<String> {
        first
            .iter()
            .map(|s| s.to_string())
            .chain(fallbacks.iter().cloned())
            .collect()
    };
    defs.families.insert(
        FontFamily::Name("headline".into()),
        with_fallbacks(&["SpaceGrotesk", "Inter"]),
    );
    defs.families
        .insert(FontFamily::Proportional, with_fallbacks(&["Inter"]));
    defs
}

thread_local! {
    static CTX: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
}

pub(super) fn set_context(ctx: &egui::Context) {
    CTX.with_borrow_mut(|c| {
        if c.as_ref() != Some(ctx) {
            *c = Some(ctx.clone());
        }
    });
}

/// The app's context, or a headless one (tests, before the first frame).
fn context() -> egui::Context {
    CTX.with_borrow_mut(|c| {
        c.get_or_insert_with(|| {
            let ctx = egui::Context::default();
            ctx.set_fonts(font_definitions());
            // Fonts load on the first pass; nothing is rendered, so drop its textures.
            ctx.run_ui(egui::RawInput::default(), |_| {})
                .textures_delta
                .clear();
            ctx
        })
        .clone()
    })
}

/// Size of a piece of text, in the units it was drawn in.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextDimensions {
    pub width: f32,
    pub height: f32,
    /// Distance from the top of the text to its baseline.
    pub offset_y: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct TextParams<'a> {
    pub font: Option<&'a Font>,
    pub font_size: u16,
    pub font_scale: f32,
    pub color: Color,
}

impl Default for TextParams<'_> {
    fn default() -> Self {
        Self {
            font: None,
            font_size: 20,
            font_scale: 1.0,
            color: super::WHITE,
        }
    }
}

fn layout(
    ctx: &egui::Context,
    text: &str,
    font: Font,
    size_px: f32,
    color: egui::Color32,
) -> Arc<egui::Galley> {
    ctx.fonts_mut(|f| {
        f.layout_no_wrap(text.to_owned(), FontId::new(size_px, font.family()), color)
    })
}

/// Distance from the galley's top to the first row's baseline.
fn baseline(galley: &egui::Galley) -> f32 {
    galley
        .rows
        .first()
        .map(|r| {
            r.pos.y
                + r.row
                    .glyphs
                    .first()
                    .map_or(r.row.size.y * 0.8, |g| g.pos.y)
        })
        .unwrap_or(0.0)
}

fn dimensions(galley: &egui::Galley, scale: f32) -> TextDimensions {
    let base = baseline(galley) / scale;
    TextDimensions {
        width: galley.size().x / scale,
        height: base,
        offset_y: base,
    }
}

/// Draw `text` with its baseline at `y`.
fn draw(text: &str, x: f32, y: f32, size: f32, font: Font, color: Color) -> TextDimensions {
    if text.is_empty() || size <= 0.0 {
        return TextDimensions::default();
    }
    let mut dims = TextDimensions::default();
    paint(|t: &Transform, shapes| {
        let ctx = context();
        let c = color.to_egui();
        let galley = layout(&ctx, text, font, size * t.scale, c);
        let base = baseline(&galley);
        let pos = t.apply(x, y) - egui::vec2(0.0, base);
        dims = dimensions(&galley, t.scale);
        shapes.push(Shape::galley(pos, galley, c));
    });
    dims
}

/// Draw `text` in the body font with its baseline at `y`.
pub fn draw_text(text: &str, x: f32, y: f32, font_size: f32, color: Color) -> TextDimensions {
    draw(text, x, y, font_size, Font::Body, color)
}

pub fn draw_text_ex(text: &str, x: f32, y: f32, params: TextParams) -> TextDimensions {
    let font = params.font.copied().unwrap_or(Font::Body);
    draw(
        text,
        x,
        y,
        params.font_size as f32 * params.font_scale,
        font,
        params.color,
    )
}

/// Measure `text` as [`draw_text_ex`] would draw it.
pub fn measure_text(text: &str, font: Option<&Font>, font_size: u16, scale: f32) -> TextDimensions {
    measure(text, font.copied().unwrap_or(Font::Body), font_size as f32 * scale)
}

pub fn measure(text: &str, font: Font, size: f32) -> TextDimensions {
    if text.is_empty() || size <= 0.0 {
        return TextDimensions::default();
    }
    // Lay out at the size it will be drawn, so measurements match the pixels.
    let t = super::FRAME.with_borrow(|f| {
        f.as_ref().map_or(Transform::IDENTITY, |f| {
            if f.virtual_on {
                f.transform
            } else {
                Transform::IDENTITY
            }
        })
    });
    let galley = layout(&context(), text, font, size * t.scale, egui::Color32::WHITE);
    dimensions(&galley, t.scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every non-ASCII character in the game's source has a glyph, so no text
    /// shows up as a box.
    #[test]
    fn every_character_in_the_ui_has_a_glyph() {
        let mut chars = std::collections::BTreeSet::new();
        let src = concat!(env!("CARGO_MANIFEST_DIR"), "/src");
        let mut dirs = vec![std::path::PathBuf::from(src)];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for line in text.lines() {
                        // Only string literals reach the screen; skip comments.
                        let code = line.trim_start();
                        if code.starts_with("//") {
                            continue;
                        }
                        let mut in_str = false;
                        for c in code.chars() {
                            if c == '"' {
                                in_str = !in_str;
                            } else if in_str && !c.is_ascii() && !c.is_control() {
                                chars.insert(c);
                            }
                        }
                    }
                }
            }
        }

        let ctx = context();
        for family in [Font::Headline.family(), Font::Body.family()] {
            let missing: String = ctx.fonts_mut(|f| {
                chars
                    .iter()
                    .filter(|c| !f.has_glyph(&FontId::new(20.0, family.clone()), **c))
                    .collect()
            });
            assert!(missing.is_empty(), "{family:?} has no glyph for: {missing}");
        }
    }

    #[test]
    fn measuring_scales_with_size() {
        let small = measure("Library", Font::Body, 16.0);
        let big = measure("Library", Font::Body, 32.0);
        assert!(small.width > 30.0 && small.width < 80.0, "{small:?}");
        assert!((big.width / small.width - 2.0).abs() < 0.1);
        assert!(small.offset_y > 10.0 && small.offset_y < 18.0, "{small:?}");
        assert_eq!(measure("", Font::Body, 16.0).width, 0.0);
    }
}
