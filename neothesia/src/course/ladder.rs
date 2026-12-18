//! The ramp inside a lesson: hands, then learn mode, then tempo steps.

use super::model::Hands;

/// Timed rungs start here and climb to the target tempo.
const SPEEDS: [f32; 5] = [0.6, 0.7, 0.8, 0.9, 1.0];
/// Slow down never goes below this fraction of the target tempo.
pub const SPEED_FLOOR: f32 = 0.4;
/// Consecutive failed attempts on one rung before choices are offered.
const FAILS_BEFORE_OFFER: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rung {
    pub hand: Hands,
    pub learn_mode: bool,
    /// Fraction of the lesson's target BPM.
    pub speed: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RungOutcome {
    Passed,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    SlowDown,
    OneHand,
    LearnMode,
    KeepTrying,
}

#[derive(Debug, Clone)]
struct Step {
    rung: Rung,
    /// Last rung of a hand set: passing it means the hand set is done.
    ends_set: bool,
}

#[derive(Debug, Clone)]
pub struct Ladder {
    hands: Hands,
    goal: f32,
    steps: Vec<Step>,
    idx: usize,
    fails: u32,
    final_accuracy: Option<f32>,
    passed_sets: Vec<Hands>,
    /// Short review ladder: lesson hands only, 80 % then 100 %.
    review: bool,
}

fn hand_sets(hands: Hands) -> Vec<Hands> {
    match hands {
        Hands::Both => vec![Hands::Right, Hands::Left, Hands::Both],
        h => vec![h],
    }
}

fn round2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}

impl Ladder {
    pub fn new(hands: Hands, goal: f32) -> Self {
        Self::build(hands, goal, &[], false)
    }

    /// Short ladder for a spaced review: all the lesson's hands, timed at 80 % then
    /// 100 %. No learn rung and no one-hand rungs; offers still apply.
    pub fn review(hands: Hands, goal: f32) -> Self {
        Self::build(hands, goal, &[], true)
    }

    fn build(hands: Hands, goal: f32, skip: &[Hands], review: bool) -> Self {
        let mut steps = Vec::new();
        if review {
            for speed in [0.8, 1.0] {
                steps.push(Step {
                    rung: Rung { hand: hands, learn_mode: false, speed },
                    ends_set: speed >= 1.0,
                });
            }
        }
        let sets = if review { Vec::new() } else { hand_sets(hands) };
        for set in sets {
            if set != hands && skip.contains(&set) {
                continue;
            }
            steps.push(Step {
                rung: Rung { hand: set, learn_mode: true, speed: SPEEDS[0] },
                ends_set: false,
            });
            for (i, speed) in SPEEDS.iter().enumerate() {
                steps.push(Step {
                    rung: Rung { hand: set, learn_mode: false, speed: *speed },
                    ends_set: i == SPEEDS.len() - 1,
                });
            }
        }
        Self {
            hands,
            goal,
            steps,
            idx: 0,
            fails: 0,
            final_accuracy: None,
            passed_sets: skip.to_vec(),
            review,
        }
    }

    /// A fresh ladder for retrying the lesson: hand sets already passed in this
    /// visit stay skipped across any number of retries; the full-hands set always restarts.
    pub fn restart(&self) -> Self {
        Self::build(self.hands, self.goal, &self.passed_sets, self.review)
    }

    /// `None` once the lesson is finished.
    pub fn current(&self) -> Option<Rung> {
        self.steps.get(self.idx).map(|s| s.rung)
    }

    /// Number of rungs still ahead including the current one.
    pub fn remaining(&self) -> usize {
        self.steps.len().saturating_sub(self.idx)
    }

    /// Learn-mode rungs pass on report regardless of accuracy.
    pub fn report(&mut self, accuracy: f32) -> RungOutcome {
        let Some(step) = self.steps.get(self.idx).cloned() else {
            return RungOutcome::Passed;
        };
        let rung = step.rung;
        let accuracy = if accuracy.is_finite() { accuracy.clamp(0.0, 1.0) } else { 0.0 };

        if !rung.learn_mode && rung.hand == self.hands && rung.speed >= 1.0 {
            self.final_accuracy = Some(accuracy);
        }

        if rung.learn_mode || accuracy >= self.goal {
            if step.ends_set && rung.hand != self.hands {
                self.passed_sets.push(rung.hand);
            }
            self.idx += 1;
            self.fails = 0;
            RungOutcome::Passed
        } else {
            self.fails += 1;
            RungOutcome::Failed
        }
    }

    /// Non-empty after 3 consecutive fails on the current rung.
    pub fn offers(&self) -> Vec<Offer> {
        let Some(rung) = self.current() else {
            return Vec::new();
        };
        if self.fails < FAILS_BEFORE_OFFER {
            return Vec::new();
        }
        let mut offers = Vec::new();
        if !rung.learn_mode && rung.speed > SPEED_FLOOR + 1e-3 {
            offers.push(Offer::SlowDown);
        }
        if rung.hand == Hands::Both {
            offers.push(Offer::OneHand);
        }
        if !rung.learn_mode {
            offers.push(Offer::LearnMode);
        }
        offers.push(Offer::KeepTrying);
        offers
    }

    /// Apply a choice made after repeated fails. Inserts rungs before the current one.
    pub fn apply(&mut self, offer: Offer) {
        let Some(rung) = self.current() else {
            return;
        };
        match offer {
            Offer::SlowDown => {
                let speed = round2(rung.speed - 0.1).max(SPEED_FLOOR);
                if speed < rung.speed {
                    self.insert_before_current([Rung { speed, ..rung }]);
                }
            }
            Offer::OneHand => {
                if rung.hand == Hands::Both {
                    self.insert_before_current([
                        Rung { hand: Hands::Right, learn_mode: false, ..rung },
                        Rung { hand: Hands::Left, learn_mode: false, ..rung },
                    ]);
                }
            }
            Offer::LearnMode => {
                if !rung.learn_mode {
                    self.insert_before_current([Rung { learn_mode: true, ..rung }]);
                }
            }
            Offer::KeepTrying => {}
        }
        self.fails = 0;
    }

    fn insert_before_current<const N: usize>(&mut self, rungs: [Rung; N]) {
        for (i, rung) in rungs.into_iter().enumerate() {
            self.steps.insert(self.idx + i, Step { rung, ends_set: false });
        }
    }

    /// Accuracy of the latest target-speed rung with all the lesson's hands.
    pub fn final_accuracy(&self) -> Option<f32> {
        self.final_accuracy
    }
}

/// 1 star at the lesson goal, 2 at 90 %, 3 at 97 % (accuracy at target speed).
pub fn lesson_stars(accuracy_at_target: Option<f32>, goal: f32) -> u8 {
    let Some(acc) = accuracy_at_target else {
        return 0;
    };
    if acc < goal {
        0
    } else if acc >= 0.97 {
        3
    } else if acc >= 0.9 {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_all_pass(l: &mut Ladder) -> Vec<Rung> {
        let mut seen = Vec::new();
        while let Some(r) = l.current() {
            seen.push(r);
            assert_eq!(l.report(1.0), RungOutcome::Passed);
        }
        seen
    }

    #[test]
    fn ladder_both_hands_sequence() {
        let mut l = Ladder::new(Hands::Both, 0.8);
        let seen = run_all_pass(&mut l);
        assert_eq!(seen.len(), 18);
        for (set, hand) in [Hands::Right, Hands::Left, Hands::Both].into_iter().enumerate() {
            let chunk = &seen[set * 6..set * 6 + 6];
            assert!(chunk.iter().all(|r| r.hand == hand));
            assert!(chunk[0].learn_mode);
            let speeds: Vec<f32> = chunk[1..].iter().map(|r| r.speed).collect();
            assert_eq!(speeds, vec![0.6, 0.7, 0.8, 0.9, 1.0]);
            assert!(chunk[1..].iter().all(|r| !r.learn_mode));
        }
        assert_eq!(l.final_accuracy(), Some(1.0));
        assert!(l.current().is_none());

        let mut single = Ladder::new(Hands::Left, 0.8);
        assert_eq!(run_all_pass(&mut single).len(), 6);
    }

    #[test]
    fn ladder_fail_repeats_and_offers_after_three() {
        let mut l = Ladder::new(Hands::Right, 0.8);
        l.report(0.0); // learn rung passes whatever the accuracy
        let rung = l.current().unwrap();
        assert_eq!(rung.speed, 0.6);
        for i in 1..=3 {
            assert!(l.offers().is_empty());
            assert_eq!(l.report(0.5), RungOutcome::Failed, "fail {i}");
            assert_eq!(l.current().unwrap(), rung);
        }
        let offers = l.offers();
        assert_eq!(offers, vec![Offer::SlowDown, Offer::LearnMode, Offer::KeepTrying]);
        l.apply(Offer::KeepTrying);
        assert!(l.offers().is_empty());
        assert_eq!(l.current().unwrap(), rung);
        assert_eq!(l.report(0.8), RungOutcome::Passed);
        assert_eq!(l.current().unwrap().speed, 0.7);
    }

    #[test]
    fn ladder_slow_down_floor_40() {
        let mut l = Ladder::new(Hands::Right, 0.8);
        l.report(1.0);
        let mut speeds = vec![l.current().unwrap().speed];
        for _ in 0..4 {
            for _ in 0..3 {
                l.report(0.1);
            }
            if l.offers().contains(&Offer::SlowDown) {
                l.apply(Offer::SlowDown);
            } else {
                l.apply(Offer::KeepTrying);
            }
            speeds.push(l.current().unwrap().speed);
        }
        assert_eq!(speeds, vec![0.6, 0.5, 0.4, 0.4, 0.4]);
        // At the floor, slowing down is no longer offered and applying it changes nothing.
        for _ in 0..3 {
            l.report(0.1);
        }
        assert!(!l.offers().contains(&Offer::SlowDown));
        let before = l.remaining();
        l.apply(Offer::SlowDown);
        assert_eq!(l.remaining(), before);
        // Slower rungs are passed, then the ladder resumes at the original speed.
        l.report(0.9);
        assert_eq!(l.current().unwrap().speed, 0.5);
    }

    #[test]
    fn ladder_one_hand_offer_inserts_hand_rungs() {
        let mut l = Ladder::new(Hands::Both, 0.8);
        // Skip to the Both set's first timed rung.
        for _ in 0..13 {
            l.report(1.0);
        }
        let both = l.current().unwrap();
        assert_eq!((both.hand, both.learn_mode, both.speed), (Hands::Both, false, 0.6));
        for _ in 0..3 {
            l.report(0.2);
        }
        assert!(l.offers().contains(&Offer::OneHand));
        l.apply(Offer::OneHand);
        let r1 = l.current().unwrap();
        assert_eq!((r1.hand, r1.speed, r1.learn_mode), (Hands::Right, 0.6, false));
        l.report(0.9);
        assert_eq!(l.current().unwrap().hand, Hands::Left);
        l.report(0.9);
        assert_eq!(l.current().unwrap(), both);

        // Single-hand lessons never offer it.
        let mut s = Ladder::new(Hands::Right, 0.8);
        s.report(1.0);
        for _ in 0..3 {
            s.report(0.0);
        }
        assert!(!s.offers().contains(&Offer::OneHand));
    }

    #[test]
    fn ladder_learn_mode_offer_and_restart_skips_passed_hands() {
        let mut l = Ladder::new(Hands::Both, 0.8);
        for _ in 0..13 {
            l.report(1.0);
        }
        for _ in 0..3 {
            l.report(0.2);
        }
        l.apply(Offer::LearnMode);
        let r = l.current().unwrap();
        assert!(r.learn_mode && r.hand == Hands::Both);

        let again = l.restart();
        let first = again.current().unwrap();
        assert_eq!((first.hand, first.learn_mode), (Hands::Both, true));
        assert_eq!(again.remaining(), 6);

        // Hands passed before a retry stay passed on the next one.
        let mut a = Ladder::new(Hands::Both, 0.8);
        for _ in 0..12 {
            a.report(1.0); // RH and LH sets
        }
        let mut b = a.restart();
        assert_eq!(b.remaining(), 6);
        for _ in 0..6 {
            b.report(1.0);
        }
        assert!(b.current().is_none());
        let c = b.restart();
        assert_eq!(c.remaining(), 6);
        assert_eq!(c.current().unwrap().hand, Hands::Both);

        // Nothing passed yet: a restart is the full ladder.
        assert_eq!(Ladder::new(Hands::Both, 0.8).restart().remaining(), 18);
    }

    #[test]
    fn review_ladder_is_short() {
        let mut l = Ladder::review(Hands::Both, 0.8);
        let seen = run_all_pass(&mut l);
        let shape: Vec<_> = seen.iter().map(|r| (r.hand, r.learn_mode, r.speed)).collect();
        assert_eq!(shape, vec![(Hands::Both, false, 0.8), (Hands::Both, false, 1.0)]);
        assert_eq!(l.final_accuracy(), Some(1.0));
        assert_eq!(Ladder::review(Hands::Left, 0.8).remaining(), 2);
        assert_eq!(Ladder::review(Hands::Both, 0.8).restart().remaining(), 2);

        // Offers still apply on a review rung.
        let mut l = Ladder::review(Hands::Both, 0.8);
        for _ in 0..3 {
            l.report(0.1);
        }
        assert!(l.offers().contains(&Offer::SlowDown));
    }

    #[test]
    fn stars_thresholds() {
        assert_eq!(lesson_stars(Some(0.79), 0.8), 0);
        assert_eq!(lesson_stars(Some(0.8), 0.8), 1);
        assert_eq!(lesson_stars(Some(0.9), 0.8), 2);
        assert_eq!(lesson_stars(Some(0.97), 0.8), 3);
        assert_eq!(lesson_stars(Some(1.0), 0.8), 3);
        assert_eq!(lesson_stars(None, 0.8), 0);
    }
}
