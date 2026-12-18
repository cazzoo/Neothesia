//! Forgiving daily streak rules. Days are local calendar day numbers; nothing reads the clock.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StreakState {
    pub current: u32,
    pub longest: u32,
    pub freezes: u8,
    /// Consecutive counted days towards the next freeze (0..7).
    pub earn_counter: u8,
    pub last_evaluated_day: Option<i64>,
    pub today_counted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreakNote {
    FreezeEarned,
    FreezeUsed { day: i64 },
    Reset,
    Milestone(u32),
}

const MAX_FREEZES: u8 = 2;
const MILESTONES: [u32; 4] = [3, 7, 30, 100];

/// A day counts with at least 5 minutes of active play or a finished Today's practice.
pub fn day_counts(active_secs_today: f32, practice_finished_today: bool) -> bool {
    active_secs_today >= 300.0 || practice_finished_today
}

/// Evaluate days after `last_evaluated_day` up to `today`, in order. A today that is not
/// counted yet is left pending and never breaks the streak. A `today` before the last
/// evaluated day (clock moved backwards) changes nothing.
pub fn advance(
    state: &mut StreakState,
    counted_days: &BTreeSet<i64>,
    today: i64,
) -> Vec<StreakNote> {
    let mut notes = Vec::new();
    let start = match state.last_evaluated_day {
        Some(last) if today < last => return notes,
        Some(last) => last + 1,
        None => match counted_days.range(..=today).next() {
            Some(&first) => first,
            None => today,
        },
    };
    for day in start..=today {
        if counted_days.contains(&day) {
            state.current += 1;
            state.longest = state.longest.max(state.current);
            state.earn_counter += 1;
            if state.earn_counter >= 7 {
                state.earn_counter = 0;
                if state.freezes < MAX_FREEZES {
                    state.freezes += 1;
                    notes.push(StreakNote::FreezeEarned);
                }
            }
            if MILESTONES.contains(&state.current) {
                notes.push(StreakNote::Milestone(state.current));
            }
            state.last_evaluated_day = Some(day);
        } else if day < today {
            if state.current > 0 {
                if state.freezes > 0 {
                    state.freezes -= 1;
                    notes.push(StreakNote::FreezeUsed { day });
                } else {
                    state.current = 0;
                    state.earn_counter = 0;
                    notes.push(StreakNote::Reset);
                }
            }
            state.last_evaluated_day = Some(day);
        } else {
            // Today, not counted yet: pending.
            state.last_evaluated_day = Some(day - 1);
        }
    }
    state.today_counted = counted_days.contains(&today) && state.last_evaluated_day == Some(today);
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn days(range: std::ops::RangeInclusive<i64>) -> BTreeSet<i64> {
        range.collect()
    }

    #[test]
    fn day_counts_rules() {
        assert!(!day_counts(299.0, false));
        assert!(day_counts(300.0, false));
        assert!(day_counts(0.0, true));
    }

    #[test]
    fn consecutive_days_grow() {
        let mut s = StreakState::default();
        let notes = advance(&mut s, &days(10..=12), 12);
        assert_eq!((s.current, s.longest), (3, 3));
        assert_eq!(notes, vec![StreakNote::Milestone(3)]);
        assert!(s.today_counted);
        // Re-running is idempotent.
        assert!(advance(&mut s, &days(10..=12), 12).is_empty());
        assert_eq!(s.current, 3);
    }

    #[test]
    fn today_not_yet_counted_keeps_streak() {
        let mut s = StreakState::default();
        advance(&mut s, &days(10..=11), 12);
        assert_eq!(s.current, 2);
        assert!(!s.today_counted);
        // Today gets counted later: evaluated once.
        let notes = advance(&mut s, &days(10..=12), 12);
        assert_eq!(s.current, 3);
        assert_eq!(notes, vec![StreakNote::Milestone(3)]);
    }

    #[test]
    fn seven_days_earn_freeze_max_two() {
        let mut s = StreakState::default();
        let notes = advance(&mut s, &days(1..=7), 7);
        assert_eq!(s.freezes, 1);
        assert!(notes.contains(&StreakNote::FreezeEarned));
        advance(&mut s, &days(1..=14), 14);
        assert_eq!(s.freezes, 2);
        let notes = advance(&mut s, &days(1..=21), 21);
        assert_eq!(s.freezes, 2);
        assert!(!notes.contains(&StreakNote::FreezeEarned));
    }

    #[test]
    fn one_missed_day_uses_freeze() {
        let mut s = StreakState {
            current: 7,
            longest: 7,
            freezes: 1,
            earn_counter: 0,
            last_evaluated_day: Some(10),
            today_counted: true,
        };
        let counted: BTreeSet<i64> = [12].into();
        let notes = advance(&mut s, &counted, 12);
        assert_eq!(notes, vec![StreakNote::FreezeUsed { day: 11 }]);
        assert_eq!((s.current, s.freezes), (8, 0));
    }

    #[test]
    fn two_missed_one_freeze_resets() {
        let mut s = StreakState {
            current: 7,
            longest: 7,
            freezes: 1,
            last_evaluated_day: Some(10),
            ..Default::default()
        };
        let counted: BTreeSet<i64> = [13].into();
        let notes = advance(&mut s, &counted, 13);
        assert_eq!(
            notes,
            vec![StreakNote::FreezeUsed { day: 11 }, StreakNote::Reset]
        );
        // The returning day starts a new streak.
        assert_eq!((s.current, s.longest, s.freezes), (1, 7, 0));
    }

    #[test]
    fn freeze_day_does_not_advance_counter() {
        let mut s = StreakState {
            current: 4,
            longest: 4,
            freezes: 1,
            earn_counter: 4,
            last_evaluated_day: Some(10),
            ..Default::default()
        };
        let counted: BTreeSet<i64> = [12].into();
        advance(&mut s, &counted, 12);
        // 11 covered (no change), 12 counted: 4 -> 5, not 6 and not reset.
        assert_eq!(s.earn_counter, 5);
        assert_eq!(s.current, 5);
    }

    #[test]
    fn away_10_days_resets_once_no_panic() {
        for freezes in 0..=2u8 {
            let mut s = StreakState {
                current: 9,
                longest: 9,
                freezes,
                last_evaluated_day: Some(100),
                ..Default::default()
            };
            let notes = advance(&mut s, &BTreeSet::new(), 110);
            let resets = notes.iter().filter(|n| **n == StreakNote::Reset).count();
            let used = notes
                .iter()
                .filter(|n| matches!(n, StreakNote::FreezeUsed { .. }))
                .count();
            assert_eq!(resets, 1);
            assert_eq!(used, freezes as usize);
            assert_eq!((s.current, s.freezes, s.longest), (0, 0, 9));
        }
        // 1 and 2 day gaps.
        let mut s = StreakState {
            current: 3,
            longest: 3,
            freezes: 0,
            last_evaluated_day: Some(100),
            ..Default::default()
        };
        advance(&mut s, &BTreeSet::new(), 101);
        assert_eq!(s.current, 3);
        // Huge gap does not hang.
        advance(&mut s, &BTreeSet::new(), 100_000);
        assert_eq!(s.current, 0);
    }

    #[test]
    fn clock_backwards_no_change() {
        let mut s = StreakState {
            current: 5,
            longest: 5,
            freezes: 1,
            earn_counter: 5,
            last_evaluated_day: Some(50),
            today_counted: true,
        };
        let before = s.clone();
        let notes = advance(&mut s, &days(46..=50), 48);
        assert!(notes.is_empty());
        assert_eq!(s, before);
    }

    #[test]
    fn longest_kept_after_reset() {
        let mut s = StreakState::default();
        advance(&mut s, &days(1..=5), 5);
        advance(&mut s, &days(1..=5), 20);
        assert_eq!(s.current, 0);
        assert_eq!(s.longest, 5);
        advance(&mut s, &[21, 22].into(), 22);
        assert_eq!((s.current, s.longest), (2, 5));
    }
}
