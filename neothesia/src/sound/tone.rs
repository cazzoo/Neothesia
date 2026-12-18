//! Pure tone maths: reverb presets, touch curves, tuning and trim.

use neothesia_core::config::{RoomV1, TouchV1};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReverbSetting {
    pub roomsize: f32,
    pub damp: f32,
    pub width: f32,
    pub level: f32,
}

pub fn reverb_for(room: RoomV1) -> ReverbSetting {
    match room {
        RoomV1::Dry => ReverbSetting { roomsize: 0.5, damp: 0.3, width: 0.8, level: 0.0 },
        RoomV1::SmallRoom => ReverbSetting { roomsize: 0.5, damp: 0.3, width: 0.8, level: 0.7 },
        RoomV1::Hall => ReverbSetting { roomsize: 0.9, damp: 0.2, width: 1.0, level: 0.9 },
    }
}

/// Maps a player's key velocity. 0 (note off) stays 0, anything else lands in 1..=127.
pub fn apply_touch(touch: TouchV1, vel: u8) -> u8 {
    if vel == 0 {
        return 0;
    }
    let exponent = match touch {
        TouchV1::Fixed => return 90,
        TouchV1::Normal => return vel.min(127),
        TouchV1::Soft => 0.7_f32,
        TouchV1::Hard => 1.4_f32,
    };
    let x = (vel.min(127) as f32) / 127.0;
    ((x.powf(exponent) * 127.0).round() as u8).clamp(1, 127)
}

/// Cents per key for an oxisynth tuning: `100 * key + 1200 * log2(a4 / 440)`.
pub fn tuning_table(a4_hz: f32) -> [f64; 128] {
    let shift = 1200.0 * (a4_hz as f64 / 440.0).log2();
    let mut table = [0.0; 128];
    for (key, cents) in table.iter_mut().enumerate() {
        *cents = key as f64 * 100.0 + shift;
    }
    table
}

pub fn trim_gain(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverb_dry_silent() {
        assert_eq!(reverb_for(RoomV1::Dry).level, 0.0);
    }

    #[test]
    fn reverb_small_matches_previous() {
        let r = reverb_for(RoomV1::SmallRoom);
        assert_eq!((r.roomsize, r.damp, r.width, r.level), (0.5, 0.3, 0.8, 0.7));
        let h = reverb_for(RoomV1::Hall);
        assert!(h.roomsize > 0.8 && h.level > r.level);
    }

    #[test]
    fn touch_identity_normal() {
        for v in 1..=127u8 {
            assert_eq!(apply_touch(TouchV1::Normal, v), v);
        }
    }

    #[test]
    fn touch_order_soft_normal_hard() {
        for v in 1..=126u8 {
            let s = apply_touch(TouchV1::Soft, v);
            let n = apply_touch(TouchV1::Normal, v);
            let h = apply_touch(TouchV1::Hard, v);
            assert!(s >= n && n >= h, "v={v}: {s} {n} {h}");
            assert!((1..=127).contains(&s) && (1..=127).contains(&h));
        }
        assert_eq!(apply_touch(TouchV1::Soft, 40) > 40, true);
        // Monotonic.
        for t in [TouchV1::Soft, TouchV1::Hard] {
            for v in 1..127u8 {
                assert!(apply_touch(t, v) <= apply_touch(t, v + 1));
            }
        }
    }

    #[test]
    fn touch_fixed_90_and_zero_stays_zero() {
        assert_eq!(apply_touch(TouchV1::Fixed, 20), 90);
        assert_eq!(apply_touch(TouchV1::Fixed, 127), 90);
        for t in [TouchV1::Soft, TouchV1::Normal, TouchV1::Hard, TouchV1::Fixed] {
            assert_eq!(apply_touch(t, 0), 0);
        }
    }

    #[test]
    fn tuning_440_is_identity() {
        let t = tuning_table(440.0);
        assert_eq!(t[69], 6900.0);
        assert_eq!(t[0], 0.0);
    }

    #[test]
    fn tuning_432_shift() {
        let t = tuning_table(432.0);
        assert!((t[69] - (6900.0 - 31.77)).abs() < 0.01, "{}", t[69]);
    }

    #[test]
    fn trim_gain_values() {
        assert_eq!(trim_gain(0.0), 1.0);
        assert!((trim_gain(-6.0) - 0.501).abs() < 0.001);
    }
}
