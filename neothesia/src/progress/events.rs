//! Events the game emits and the progression rules consume.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Lumi,
    Microphone,
    ImportedBank,
    Freeplay,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProgressEvent {
    RunFinished {
        song_key: String,
        timed: bool,
        speed: f32,
        active_secs: f32,
        notes_played: u32,
        notes_hit: u32,
        /// Fraction of notes hit, 0.0..=1.0.
        accuracy: f32,
        max_streak: u32,
        perfect: bool,
        at_full_speed: bool,
        devices: Vec<Feature>,
    },
    LessonFinished {
        course_id: String,
        lesson_id: String,
        stars: u8,
        previous_best: u8,
        is_review: bool,
        tags: Vec<String>,
        unit_completed: bool,
        course_completed: bool,
    },
    TodayPracticeFinished,
    SectionImproved {
        song_key: String,
        section: (u32, u32),
    },
    Used {
        feature: Feature,
        secs: f32,
    },
    SongPlayedFirstTime {
        song_key: String,
    },
}

use crate::coach::recorder::RunRecord;

/// Longest run of consecutive hits, in note order.
fn longest_hit_streak(r: &RunRecord) -> u32 {
    let mut best = 0;
    let mut run = 0;
    for n in &r.notes {
        run = if n.outcome.is_error() { 0 } else { run + 1 };
        best = best.max(run);
    }
    best
}

/// `RunFinished` for a song or lesson run that played to its end. Untimed (Learn or
/// disturbed) runs are never perfect and never "at full speed".
pub fn run_event_from_record(r: &RunRecord, active_secs: f32, devices: Vec<Feature>) -> ProgressEvent {
    let played = r.notes.len() as u32;
    let hit = r.notes.iter().filter(|n| !n.outcome.is_error()).count() as u32;
    ProgressEvent::RunFinished {
        song_key: r.song_key.clone(),
        timed: r.timed,
        speed: r.speed,
        active_secs,
        notes_played: played,
        notes_hit: hit,
        accuracy: if played == 0 { 0.0 } else { hit as f32 / played as f32 },
        max_streak: longest_hit_streak(r),
        perfect: r.timed && played > 0 && hit == played,
        at_full_speed: r.timed && r.speed >= 0.999,
        devices,
    }
}

/// `RunFinished` for a run left early: only what was played counts, never perfect or full speed.
#[allow(clippy::too_many_arguments)]
pub fn partial_run_event(
    song_key: &str,
    timed: bool,
    speed: f32,
    active_secs: f32,
    notes_played: u32,
    notes_hit: u32,
    max_streak: u32,
    devices: Vec<Feature>,
) -> ProgressEvent {
    ProgressEvent::RunFinished {
        song_key: song_key.to_string(),
        timed,
        speed,
        active_secs,
        notes_played,
        notes_hit,
        accuracy: if notes_played == 0 { 0.0 } else { notes_hit as f32 / notes_played as f32 },
        max_streak,
        perfect: false,
        at_full_speed: false,
        devices,
    }
}

/// A flagged section counts as improved when the error rate over its last three timed runs
/// is at most half of the rate it was first flagged at. `trend` is oldest first.
pub fn section_improved(first_flagged_rate: f32, trend: &[f32]) -> bool {
    if first_flagged_rate <= 0.0 || trend.len() < 3 {
        return false;
    }
    let last = &trend[trend.len() - 3..];
    let mean = last.iter().sum::<f32>() / 3.0;
    mean <= first_flagged_rate * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::recorder::{NoteOutcome, NoteRecord};
    use crate::course::smf::Hand;

    fn rec(timed: bool, speed: f32, outcomes: &[bool]) -> RunRecord {
        RunRecord {
            song_key: "s.mid".into(),
            started_at: 0,
            speed,
            timed,
            notes: outcomes
                .iter()
                .enumerate()
                .map(|(i, hit)| NoteRecord {
                    time_s: i as f32,
                    pitch: 60,
                    hand: Hand::Right,
                    outcome: if *hit { NoteOutcome::Hit { timing_ms: 0.0 } } else { NoteOutcome::Miss },
                    wrong_near: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn run_event_from_record() {
        let ev = super::run_event_from_record(&rec(true, 1.0, &[true, true, false, true, true, true]), 42.0, vec![Feature::Lumi]);
        match ev {
            ProgressEvent::RunFinished { notes_played, notes_hit, max_streak, perfect, at_full_speed, timed, accuracy, active_secs, devices, .. } => {
                assert_eq!((notes_played, notes_hit, max_streak), (6, 5, 3));
                assert!(timed && at_full_speed && !perfect);
                assert!((accuracy - 5.0 / 6.0).abs() < 1e-6);
                assert_eq!(active_secs, 42.0);
                assert_eq!(devices, vec![Feature::Lumi]);
            }
            _ => panic!("wrong event"),
        }
        // Perfect only when timed; untimed never counts as full speed either.
        let perfect = super::run_event_from_record(&rec(true, 1.0, &[true; 5]), 10.0, vec![]);
        assert!(matches!(perfect, ProgressEvent::RunFinished { perfect: true, .. }));
        let learn = super::run_event_from_record(&rec(false, 1.0, &[true; 5]), 10.0, vec![]);
        assert!(matches!(learn, ProgressEvent::RunFinished { perfect: false, at_full_speed: false, timed: false, .. }));
        let slow = super::run_event_from_record(&rec(true, 0.75, &[true; 5]), 10.0, vec![]);
        assert!(matches!(slow, ProgressEvent::RunFinished { at_full_speed: false, .. }));
    }

    #[test]
    fn partial_run_is_never_perfect() {
        let ev = partial_run_event("s.mid", true, 1.0, 40.0, 10, 10, 10, vec![]);
        assert!(matches!(ev, ProgressEvent::RunFinished { perfect: false, at_full_speed: false, .. }));
    }

    #[test]
    fn section_improved_rule() {
        // First flagged at 40 %: needs the last three runs at 20 % or better on average.
        assert!(section_improved(0.4, &[0.4, 0.3, 0.2, 0.2, 0.1]));
        assert!(!section_improved(0.4, &[0.4, 0.3, 0.3, 0.3, 0.3]));
        assert!(section_improved(0.4, &[0.2, 0.2, 0.2])); // exactly half
        assert!(!section_improved(0.4, &[0.0, 0.0])); // too few runs
        assert!(!section_improved(0.0, &[0.0, 0.0, 0.0]));
    }
}
