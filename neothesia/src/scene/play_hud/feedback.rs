//! Hit feedback: labels that float up from the key you played and the streak number's pulse.

use std::collections::VecDeque;

use crate::scene::ply_fonts::draw_headline_centered;
use crate::scoring::TimingQuality;
use neothesia_core::design::colors;

use super::logic::{LABEL_LIFE_SECS, label_pose, streak_pulse};
use super::widgets::token;

/// Labels alive at once; a burst of hits drops the oldest.
const MAX_LABELS: usize = 8;

/// The word and colour a hit of this quality gets.
pub fn style_for(quality: TimingQuality) -> (&'static str, (u8, u8, u8)) {
    match quality {
        TimingQuality::Perfect => ("PERFECT", colors::PRIMARY),
        TimingQuality::Good => ("GOOD", colors::SECONDARY),
        TimingQuality::Okay => ("OKAY", colors::ON_SURFACE_VARIANT),
        TimingQuality::Miss => ("MISS", colors::ERROR),
    }
}

struct Label {
    quality: TimingQuality,
    anchor: (f32, f32),
    age: f32,
}

pub struct Feedback {
    labels: VecDeque<Label>,
    /// Seconds since the streak last grew.
    streak_since: f32,
    last_streak: u32,
}

impl Default for Feedback {
    fn default() -> Self {
        // Start settled: no pulse until the streak actually grows.
        Feedback { labels: VecDeque::new(), streak_since: f32::MAX, last_streak: 0 }
    }
}

impl Feedback {
    /// A hit of `quality` on the key whose label anchor is `anchor`.
    pub fn push_hit(&mut self, quality: TimingQuality, anchor: (f32, f32)) {
        if self.labels.len() == MAX_LABELS {
            self.labels.pop_front();
        }
        self.labels.push_back(Label { quality, anchor, age: 0.0 });
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.labels.len()
    }

    #[cfg(test)]
    fn first_anchor_x(&self) -> Option<f32> {
        self.labels.front().map(|l| l.anchor.0)
    }

    /// Tell it the current streak; a bigger one makes the number pop.
    pub fn note_streak(&mut self, streak: u32) {
        if streak > self.last_streak {
            self.streak_since = 0.0;
        }
        self.last_streak = streak;
    }

    /// Scale of the streak number right now (1.0 at rest).
    pub fn streak_scale(&self) -> f32 {
        streak_pulse(self.streak_since)
    }

    pub fn update(&mut self, dt: f32) {
        self.streak_since = (self.streak_since + dt).min(1000.0);
        for l in &mut self.labels {
            l.age += dt;
        }
        self.labels.retain(|l| l.age < LABEL_LIFE_SECS);
    }

    pub fn render(&self) {
        for l in &self.labels {
            let (rise, alpha, scale) = label_pose(l.age);
            let (text, color) = style_for(l.quality);
            let size = 22.0 * scale;
            let (x, y) = (l.anchor.0, l.anchor.1 - 28.0 - rise);
            draw_headline_centered(text, x, y + 2.0, size, token(colors::BLACK, 0.45 * alpha));
            draw_headline_centered(text, x, y, size, token(color, alpha));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scoring::TimingQuality;

    #[test]
    fn feedback_drops_expired_labels() {
        let mut f = Feedback::default();
        f.push_hit(TimingQuality::Perfect, (500.0, 800.0));
        assert_eq!(f.len(), 1);
        f.update(LABEL_LIFE_SECS * 0.5);
        assert_eq!(f.len(), 1, "still floating");
        f.update(LABEL_LIFE_SECS * 0.5 + 0.1);
        assert_eq!(f.len(), 0);
    }

    #[test]
    fn feedback_keeps_at_most_eight_labels() {
        let mut f = Feedback::default();
        for i in 0..10 {
            f.push_hit(TimingQuality::Good, (i as f32 * 10.0, 800.0));
        }
        assert_eq!(f.len(), 8);
        // The oldest two were dropped, so the first label left is the third push.
        assert_eq!(f.first_anchor_x(), Some(20.0));
    }

    #[test]
    fn streak_pulse_restarts_only_when_the_streak_grows() {
        let mut f = Feedback::default();
        assert_eq!(f.streak_scale(), 1.0, "at rest");
        f.note_streak(1);
        assert!(f.streak_scale() > 1.2, "a bigger streak pops");
        f.update(0.5);
        assert_eq!(f.streak_scale(), 1.0);
        f.note_streak(1);
        assert_eq!(f.streak_scale(), 1.0, "same streak does not pulse again");
        f.note_streak(0);
        f.note_streak(1);
        assert!(f.streak_scale() > 1.2, "a streak that broke and restarted pops");
    }

    #[test]
    fn each_quality_has_its_own_word_and_colour() {
        use neothesia_core::design::colors;
        assert_eq!(style_for(TimingQuality::Perfect), ("PERFECT", colors::PRIMARY));
        assert_eq!(style_for(TimingQuality::Good), ("GOOD", colors::SECONDARY));
        assert_eq!(style_for(TimingQuality::Okay), ("OKAY", colors::ON_SURFACE_VARIANT));
        assert_eq!(style_for(TimingQuality::Miss), ("MISS", colors::ERROR));
    }
}
