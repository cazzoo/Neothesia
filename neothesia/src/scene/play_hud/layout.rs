//! Where every play-screen control sits, as plain rectangles on the 1920×1080 canvas.
//! The same rectangle draws a control and hit-tests it.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    /// Edges count as inside.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }

    #[cfg(test)]
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, self.w - 2.0 * d, self.h - 2.0 * d)
    }

    pub fn center(&self) -> (f32, f32) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Strict overlap: rectangles that only touch do not intersect.
    #[cfg(test)]
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
}

/// Height of the on-screen keyboard at the bottom of the canvas.
pub const KEYBOARD_H: f32 = 150.0;

#[derive(Clone, Copy, Debug)]
pub struct HudLayout {
    pub score_card: Rect,
    /// Where the song title and subtitle are centred.
    pub title_area: Rect,
    pub pill: Rect,
    pub speed_minus: Rect,
    pub speed_value: Rect,
    pub speed_plus: Rect,
    pub play: Rect,
    pub wait: Rect,
    pub looped: Rect,
    pub volume: Rect,
    pub settings: Rect,
    pub close: Rect,
    /// The hit area of the vertical timeline (the drawn track is a thin line in its middle).
    pub timeline_track: Rect,
    pub popover_anchor_volume: Rect,
    pub popover_anchor_settings: Rect,
}

pub fn hud_layout(canvas_w: f32, canvas_h: f32) -> HudLayout {
    const MARGIN: f32 = 40.0;
    const PILL_Y: f32 = 108.0;
    const PILL_H: f32 = 64.0;
    const PAD: f32 = 16.0;
    const GROUP_GAP: f32 = 24.0;
    const ITEM: f32 = 44.0;

    let score_card = Rect::new(MARGIN, MARGIN, 280.0, 150.0);
    let close = Rect::new(canvas_w - MARGIN - 48.0, MARGIN, 48.0, 48.0);
    let title_x = score_card.right() + 24.0;
    let title_area = Rect::new(title_x, 28.0, close.x - 24.0 - title_x, 72.0);

    // Control widths from left to right, with a gap between groups.
    let total = PAD + ITEM + 84.0 + ITEM + GROUP_GAP + 56.0 + GROUP_GAP + 100.0 + 8.0 + 100.0
        + GROUP_GAP + ITEM + 8.0 + ITEM + PAD;
    let pill = Rect::new((canvas_w - total) / 2.0, PILL_Y, total, PILL_H);

    let mut x = pill.x + PAD;
    let mut take = |w: f32, h: f32, gap_after: f32| {
        let r = Rect::new(x, PILL_Y + (PILL_H - h) / 2.0, w, h);
        x += w + gap_after;
        r
    };
    let speed_minus = take(ITEM, ITEM, 0.0);
    let speed_value = take(84.0, ITEM, 0.0);
    let speed_plus = take(ITEM, ITEM, GROUP_GAP);
    let play = take(56.0, 56.0, GROUP_GAP);
    let wait = take(100.0, ITEM, 8.0);
    let looped = take(100.0, ITEM, GROUP_GAP);
    let volume = take(ITEM, ITEM, 8.0);
    let settings = take(ITEM, ITEM, 0.0);

    let top = score_card.bottom() + 110.0;
    let bottom = canvas_h - KEYBOARD_H - 120.0;
    let timeline_track = Rect::new(MARGIN, top, 40.0, bottom - top);

    HudLayout {
        score_card,
        title_area,
        pill,
        speed_minus,
        speed_value,
        speed_plus,
        play,
        wait,
        looped,
        volume,
        settings,
        close,
        timeline_track,
        popover_anchor_volume: volume,
        popover_anchor_settings: settings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn controls(l: &HudLayout) -> Vec<(&'static str, Rect)> {
        vec![
            ("speed_minus", l.speed_minus),
            ("speed_value", l.speed_value),
            ("speed_plus", l.speed_plus),
            ("play", l.play),
            ("wait", l.wait),
            ("looped", l.looped),
            ("volume", l.volume),
            ("settings", l.settings),
            ("close", l.close),
            ("timeline_track", l.timeline_track),
        ]
    }

    #[test]
    fn layout_controls_are_big_enough_and_inside() {
        let l = hud_layout(1920.0, 1080.0);
        for (name, r) in controls(&l) {
            assert!(r.w >= 40.0 && r.h >= 40.0, "{name} is {}x{}", r.w, r.h);
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.right() <= 1920.0 && r.bottom() <= 1080.0,
                "{name} leaves the canvas: {r:?}"
            );
        }
    }

    #[test]
    fn layout_controls_do_not_overlap() {
        let l = hud_layout(1920.0, 1080.0);
        let mut all = controls(&l);
        all.push(("score_card", l.score_card));
        all.push(("title_area", l.title_area));
        for (i, (a_name, a)) in all.iter().enumerate() {
            for (b_name, b) in all.iter().skip(i + 1) {
                assert!(!a.intersects(b), "{a_name} overlaps {b_name}");
            }
        }
        for (name, r) in [("score_card", l.score_card), ("close", l.close), ("title_area", l.title_area)] {
            assert!(!l.pill.intersects(&r), "pill overlaps {name}");
        }
        // The pill is centred and every pill control sits inside it.
        assert!((l.pill.center().0 - 960.0).abs() < 0.5);
        for (name, r) in [("speed_minus", l.speed_minus), ("settings", l.settings), ("play", l.play)] {
            assert!(r.x >= l.pill.x && r.right() <= l.pill.right(), "{name} outside the pill");
        }
        // The timeline stays above the on-screen keyboard (bottom 150 px).
        assert!(l.timeline_track.bottom() <= 1080.0 - 150.0);
    }

    #[test]
    fn rect_contains_edges() {
        let r = Rect::new(10.0, 20.0, 30.0, 40.0);
        assert!(r.contains(10.0, 20.0));
        assert!(r.contains(40.0, 60.0));
        assert!(!r.contains(9.9, 30.0));
        assert!(!r.contains(20.0, 60.1));
        assert_eq!(r.center(), (25.0, 40.0));
        assert_eq!(r.inset(5.0), Rect::new(15.0, 25.0, 20.0, 30.0));
        assert!(!r.intersects(&Rect::new(40.0, 20.0, 10.0, 10.0)), "touching is not overlapping");
        assert!(r.intersects(&Rect::new(39.0, 20.0, 10.0, 10.0)));
    }
}
