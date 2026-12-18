//! Technique tags per note, computed from the score.

use crate::coach::bars::BarMap;
use crate::course::smf::Hand;

/// Notes within this many seconds count as simultaneous.
const SIMULTANEOUS_S: f32 = 0.05;
const BLACK_KEYS: [u8; 5] = [1, 3, 6, 8, 10];
const FAST_GAP_S: f32 = 1.0 / 6.0;
const REPEAT_GAP_S: f32 = 0.25;
const GRID_TOL_S: f32 = 0.04;

#[derive(Default, Clone, Copy)]
struct Flags {
    chord: bool,
    leap: bool,
    big_leap: bool,
    fast_run: bool,
    syncopation: bool,
    repeated: bool,
}

/// Tags for each note of `notes` (time in seconds, pitch, hand), in input order.
pub fn tag_notes(notes: &[(f32, u8, Hand)], bars: &BarMap) -> Vec<Vec<&'static str>> {
    let n = notes.len();
    let mut flags = vec![Flags::default(); n];
    let mut hands_together = vec![false; n];

    let mut by_hand: [Vec<usize>; 2] = [Vec::new(), Vec::new()];
    for (i, (_, _, h)) in notes.iter().enumerate() {
        by_hand[matches!(h, Hand::Left) as usize].push(i);
    }
    for list in &mut by_hand {
        list.sort_by(|a, b| notes[*a].0.total_cmp(&notes[*b].0));
    }

    for list in &by_hand {
        // Onset groups: notes sounding together within one hand.
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for &i in list {
            match groups.last_mut() {
                Some(g) if notes[i].0 - notes[g[0]].0 <= SIMULTANEOUS_S => g.push(i),
                _ => groups.push(vec![i]),
            }
        }
        for g in &groups {
            if g.len() >= 3 {
                for &i in g {
                    flags[i].chord = true;
                }
            }
        }
        // Leaps: smallest interval between this group and the previous one.
        for w in groups.windows(2) {
            let interval = w[1]
                .iter()
                .flat_map(|&a| w[0].iter().map(move |&b| (notes[a].1 as i32 - notes[b].1 as i32).abs()))
                .min()
                .unwrap_or(0);
            if interval > 7 {
                for &i in &w[1] {
                    flags[i].leap = true;
                    flags[i].big_leap = interval > 12;
                }
            }
        }
        // Fast runs: >= 4 consecutive onsets at >= 6 notes/s.
        let mut start = 0;
        while start < groups.len() {
            let mut end = start;
            while end + 1 < groups.len()
                && notes[groups[end + 1][0]].0 - notes[groups[end][0]].0 <= FAST_GAP_S
            {
                end += 1;
            }
            if end - start + 1 >= 4 {
                for g in &groups[start..=end] {
                    for &i in g {
                        flags[i].fast_run = true;
                    }
                }
            }
            start = end + 1;
        }
        // Repeated notes: the same single pitch >= 3 times in a row at >= 4 notes/s.
        let mut start = 0;
        while start < groups.len() {
            let pitch = notes[groups[start][0]].1;
            let mut end = start;
            while end + 1 < groups.len()
                && notes[groups[end + 1][0]].1 == pitch
                && notes[groups[end + 1][0]].0 - notes[groups[end][0]].0 <= REPEAT_GAP_S
            {
                end += 1;
            }
            if end - start + 1 >= 3 {
                for g in &groups[start..=end] {
                    for &i in g {
                        flags[i].repeated = true;
                    }
                }
            }
            start = end + 1;
        }
    }

    // Both hands sounding within 50 ms of each other: sorted sweep with a moving window
    // over the other hand's onsets, O(n log n) overall (the sorts dominate).
    let mut lo = 0;
    for &i in &by_hand[0] {
        let t = notes[i].0;
        while lo < by_hand[1].len() && notes[by_hand[1][lo]].0 < t - SIMULTANEOUS_S {
            lo += 1;
        }
        let mut k = lo;
        while k < by_hand[1].len() && notes[by_hand[1][k]].0 <= t + SIMULTANEOUS_S {
            hands_together[i] = true;
            hands_together[by_hand[1][k]] = true;
            k += 1;
        }
    }

    notes
        .iter()
        .enumerate()
        .map(|(i, (t, pitch, hand))| {
            let f = flags[i];
            let mut tags = Vec::new();
            tags.push(if matches!(hand, Hand::Left) { "left_hand" } else { "right_hand" });
            if hands_together[i] {
                tags.push("hands_together");
            }
            if f.chord {
                tags.push("chord");
            }
            if BLACK_KEYS.contains(&(pitch % 12)) {
                tags.push("black_keys");
            }
            if f.leap {
                tags.push("leap");
            }
            if f.big_leap {
                tags.push("big_leap");
            }
            if f.fast_run {
                tags.push("fast_run");
            }
            if !bars.is_on_eighth_grid(*t, GRID_TOL_S) {
                tags.push("syncopation");
            }
            if f.repeated {
                tags.push("repeated_notes");
            }
            tags
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bars() -> BarMap {
        BarMap::new(480, &[], &[])
    }

    fn has(tags: &[Vec<&str>], i: usize, t: &str) -> bool {
        tags[i].contains(&t)
    }

    #[test]
    fn tag_hands_together_and_chord() {
        let notes = [
            (0.0, 60, Hand::Right),
            (0.0, 64, Hand::Right),
            (0.0, 67, Hand::Right),
            (0.02, 48, Hand::Left),
            (1.0, 60, Hand::Right),
        ];
        let tags = tag_notes(&notes, &bars());
        assert!(has(&tags, 0, "chord") && has(&tags, 2, "chord"));
        assert!(has(&tags, 0, "hands_together") && has(&tags, 3, "hands_together"));
        assert!(has(&tags, 3, "left_hand") && has(&tags, 4, "right_hand"));
        assert!(!has(&tags, 3, "chord") && !has(&tags, 4, "hands_together"));
    }

    #[test]
    fn tag_leap_and_big_leap() {
        let notes = [
            (0.0, 60, Hand::Right),
            (1.0, 69, Hand::Right), // C4 -> A4: 9
            (2.0, 60, Hand::Right),
            (3.0, 74, Hand::Right), // C4 -> D5: 14
            (4.0, 76, Hand::Right),
        ];
        let tags = tag_notes(&notes, &bars());
        assert!(!has(&tags, 0, "leap"));
        assert!(has(&tags, 1, "leap") && !has(&tags, 1, "big_leap"));
        assert!(has(&tags, 3, "big_leap"));
        assert!(!has(&tags, 4, "leap"));
    }

    #[test]
    fn tag_fast_run() {
        let notes: Vec<_> = (0..8).map(|i| (i as f32 * 0.1, 60 + i as u8, Hand::Right)).collect();
        let tags = tag_notes(&notes, &bars());
        assert!(tags.iter().all(|t| t.contains(&"fast_run")));
        let slow: Vec<_> = (0..8).map(|i| (i as f32 * 0.5, 60 + i as u8, Hand::Right)).collect();
        assert!(tag_notes(&slow, &bars()).iter().all(|t| !t.contains(&"fast_run")));
        let short: Vec<_> = (0..3).map(|i| (i as f32 * 0.1, 60 + i as u8, Hand::Right)).collect();
        assert!(tag_notes(&short, &bars()).iter().all(|t| !t.contains(&"fast_run")));
    }

    #[test]
    fn tag_syncopation_off_grid() {
        // 120 BPM: eighth = 0.25 s.
        let notes = [(0.0, 60, Hand::Right), (0.5, 62, Hand::Right), (0.6, 64, Hand::Right)];
        let tags = tag_notes(&notes, &bars());
        assert!(!has(&tags, 0, "syncopation") && !has(&tags, 1, "syncopation"));
        assert!(has(&tags, 2, "syncopation"));
    }

    #[test]
    fn tag_black_keys() {
        let notes = [(0.0, 61, Hand::Right), (1.0, 60, Hand::Right), (2.0, 70, Hand::Left)];
        let tags = tag_notes(&notes, &bars());
        assert!(has(&tags, 0, "black_keys") && has(&tags, 2, "black_keys"));
        assert!(!has(&tags, 1, "black_keys"));
    }

    #[test]
    fn tag_repeated_notes() {
        let notes = [
            (0.0, 60, Hand::Right),
            (0.25, 60, Hand::Right),
            (0.5, 60, Hand::Right),
            (1.5, 62, Hand::Right),
            (2.0, 62, Hand::Right),
            (3.0, 62, Hand::Right), // too slow
        ];
        let tags = tag_notes(&notes, &bars());
        assert!(has(&tags, 0, "repeated_notes") && has(&tags, 2, "repeated_notes"));
        assert!(!has(&tags, 3, "repeated_notes") && !has(&tags, 5, "repeated_notes"));
    }

    #[test]
    fn tagging_scales_to_large_scores() {
        // 10 000 notes per hand, all within reach of the other hand's window: the old
        // pairwise check needed 100 M comparisons, the sweep needs a few thousand.
        let mut notes = Vec::new();
        for i in 0..10_000 {
            let t = i as f32 * 0.01;
            notes.push((t, 60 + (i % 12) as u8, Hand::Right));
            notes.push((t + 0.001, 40 + (i % 12) as u8, Hand::Left));
        }
        let start = std::time::Instant::now();
        let tags = tag_notes(&notes, &bars());
        let took = start.elapsed();
        assert_eq!(tags.len(), 20_000);
        assert!(tags.iter().all(|t| t.contains(&"hands_together")));
        assert!(took.as_secs() < 5, "tagging took {took:?}");
    }

    #[test]
    fn hands_together_matches_pairwise_definition() {
        let notes = [
            (0.0, 60, Hand::Right),
            (0.049, 48, Hand::Left),
            (0.2, 60, Hand::Right),
            (0.26, 48, Hand::Left),
            (0.4, 62, Hand::Right),
        ];
        let tags = tag_notes(&notes, &bars());
        let expect = [true, true, false, false, false];
        for (i, e) in expect.iter().enumerate() {
            assert_eq!(has(&tags, i, "hands_together"), *e, "note {i}");
        }
    }

    #[test]
    fn empty_input() {
        assert!(tag_notes(&[], &bars()).is_empty());
    }
}
