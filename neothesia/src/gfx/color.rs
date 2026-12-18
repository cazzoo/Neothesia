/// An RGBA colour with 0–1 channels (not premultiplied).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    pub const fn from_rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self::new(
            r as f32 / 255.0,
            g as f32 / 255.0,
            b as f32 / 255.0,
            a as f32 / 255.0,
        )
    }

    /// `0xRRGGBB`, opaque.
    pub const fn from_hex(hex: u32) -> Self {
        Self::from_rgba((hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255)
    }

    pub fn to_egui(self) -> egui::Color32 {
        let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
        egui::Color32::from_rgba_unmultiplied(c(self.r), c(self.g), c(self.b), c(self.a))
    }
}

pub const WHITE: Color = Color::new(1.0, 1.0, 1.0, 1.0);
pub const YELLOW: Color = Color::new(0.99, 0.98, 0.0, 1.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_bytes() {
        assert_eq!(Color::from_hex(0xff8000), Color::from_rgba(255, 128, 0, 255));
        assert_eq!(
            Color::new(1.0, 0.5, 0.0, 0.5).to_egui(),
            egui::Color32::from_rgba_unmultiplied(255, 128, 0, 128)
        );
        assert_eq!(Color::new(2.0, -1.0, 0.0, 1.0).to_egui(), egui::Color32::RED);
    }
}
