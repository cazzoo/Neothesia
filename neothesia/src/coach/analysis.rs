//! Weakness analysis over recorded runs. Pure: no I/O, no clocks.

use crate::coach::bars::BarMap;
use crate::coach::recorder::{is_song_key, RunRecord, DRILL_PREFIX};
use crate::coach::tags::tag_notes;
use crate::course::model::TECHNIQUE_TAGS;
use crate::course::progress::{is_unlocked, LessonProgress};
use crate::course::smf::Hand;
use crate::course::Course;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Tags of each note of a run, aligned with `run.notes`; shared between analyses.
pub type NoteTags = Rc<[Vec<&'static str>]>;

/// Timed runs considered for section analysis, and the minimum needed.
const SECTION_RUNS: usize = 5;
const MIN_SECTION_RUNS: usize = 3;
/// Timed runs (all songs) considered for technique analysis.
const TAG_RUNS: usize = 10;
const MIN_TAG_NOTES: u32 = 30;
const MAX_SECTIONS: usize = 3;
const MAX_SECTION_BARS: u32 = 4;
const MAX_TAGS: usize = 2;
const RELATIVE_FACTOR: f32 = 1.5;
const MIN_SECTION_RATE: f32 = 0.25;
const MOSTLY_HAND_SHARE: f32 = 0.7;
const MAIN_TAG_SHARE: f32 = 0.4;

#[derive(Debug, Clone, PartialEq)]
pub struct WeakSection {
    pub first_bar: u32,
    pub last_bar: u32,
    pub error_rate: f32,
    pub main_tags: Vec<&'static str>,
    pub mostly_hand: Option<Hand>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WeakTag {
    pub tag: &'static str,
    pub error_rate: f32,
    pub notes: u32,
}

#[derive(Default, Clone, Copy)]
struct Count {
    notes: u32,
    errors: u32,
}

impl Count {
    fn rate(&self) -> f32 {
        if self.notes == 0 { 0.0 } else { self.errors as f32 / self.notes as f32 }
    }
}

/// Weak passages of one song from its runs (newest first, as `recent_runs` returns them),
/// tagging each run itself.
pub fn weak_sections(runs: &[RunRecord], bars: &BarMap) -> Vec<WeakSection> {
    weak_sections_with(runs, bars, |run| {
        let input: Vec<(f32, u8, Hand)> =
            run.notes.iter().map(|n| (n.time_s, n.pitch, n.hand)).collect();
        tag_notes(&input, bars).into()
    })
}

/// As `weak_sections`, with the tags supplied by `tags_for` (so they can be computed once
/// and shared). Only runs of the song itself count: drill and lesson runs are ignored.
pub fn weak_sections_with(
    runs: &[RunRecord],
    bars: &BarMap,
    tags_for: impl Fn(&RunRecord) -> NoteTags,
) -> Vec<WeakSection> {
    let timed: Vec<&RunRecord> = runs
        .iter()
        .filter(|r| r.timed && is_song_key(&r.song_key))
        .take(SECTION_RUNS)
        .collect();
    if timed.len() < MIN_SECTION_RUNS {
        return Vec::new();
    }

    let mut per_bar: BTreeMap<u32, Count> = BTreeMap::new();
    let mut total = Count::default();
    // Per bar: error counts by tag and by hand.
    let mut bar_tags: BTreeMap<u32, BTreeMap<&'static str, u32>> = BTreeMap::new();
    let mut bar_hands: BTreeMap<u32, [u32; 2]> = BTreeMap::new();
    for run in &timed {
        let tags = tags_for(run);
        for (note, note_tags) in run.notes.iter().zip(tags.iter()) {
            let bar = bars.bar_at(note.time_s);
            let c = per_bar.entry(bar).or_default();
            c.notes += 1;
            total.notes += 1;
            if note.outcome.is_error() {
                c.errors += 1;
                total.errors += 1;
                for t in note_tags.iter().copied() {
                    *bar_tags.entry(bar).or_default().entry(t).or_insert(0) += 1;
                }
                bar_hands.entry(bar).or_default()[matches!(note.hand, Hand::Left) as usize] += 1;
            }
        }
    }
    if total.errors == 0 {
        return Vec::new();
    }
    let threshold = (total.rate() * RELATIVE_FACTOR).max(MIN_SECTION_RATE);

    // Consecutive qualifying bars, split into chunks of at most 4.
    let qualifying: Vec<u32> = per_bar
        .iter()
        .filter(|(_, c)| c.errors > 0 && c.rate() >= threshold)
        .map(|(b, _)| *b)
        .collect();
    let mut ranges: Vec<(u32, u32)> = Vec::new();
    for bar in qualifying {
        match ranges.last_mut() {
            Some((first, last)) if *last + 1 == bar && bar - *first < MAX_SECTION_BARS => {
                *last = bar;
            }
            _ => ranges.push((bar, bar)),
        }
    }

    let mut sections: Vec<WeakSection> = ranges
        .into_iter()
        .map(|(first, last)| {
            let mut count = Count::default();
            let mut tag_counts: BTreeMap<&'static str, u32> = BTreeMap::new();
            let mut hands = [0u32; 2];
            for bar in first..=last {
                let c = per_bar.get(&bar).copied().unwrap_or_default();
                count.notes += c.notes;
                count.errors += c.errors;
                for (t, n) in bar_tags.get(&bar).into_iter().flatten() {
                    *tag_counts.entry(t).or_insert(0) += n;
                }
                let h = bar_hands.get(&bar).copied().unwrap_or_default();
                hands[0] += h[0];
                hands[1] += h[1];
            }
            let errors = count.errors.max(1) as f32;
            let mut main: Vec<(&'static str, u32)> = tag_counts
                .into_iter()
                .filter(|(t, n)| {
                    *t != "left_hand" && *t != "right_hand" && *n as f32 / errors >= MAIN_TAG_SHARE
                })
                .collect();
            main.sort_by(|a, b| {
                b.1.cmp(&a.1).then_with(|| tag_order(a.0).cmp(&tag_order(b.0)))
            });
            let mostly_hand = if hands[0] as f32 / errors >= MOSTLY_HAND_SHARE {
                Some(Hand::Right)
            } else if hands[1] as f32 / errors >= MOSTLY_HAND_SHARE {
                Some(Hand::Left)
            } else {
                None
            };
            WeakSection {
                first_bar: first,
                last_bar: last,
                error_rate: count.rate(),
                main_tags: main.into_iter().take(2).map(|(t, _)| t).collect(),
                mostly_hand,
            }
        })
        .collect();
    sections.sort_by(|a, b| {
        b.error_rate.total_cmp(&a.error_rate).then(a.first_bar.cmp(&b.first_bar))
    });
    sections.truncate(MAX_SECTIONS);
    sections
}

fn tag_order(tag: &str) -> usize {
    TECHNIQUE_TAGS.iter().position(|t| *t == tag).unwrap_or(usize::MAX)
}

/// Weak techniques over the player's newest timed runs of all songs (newest first); drill
/// runs are ignored, lesson runs count.
/// `tags_for` gives the tags of each note of a run, aligned with `run.notes`.
pub fn weak_tags(
    runs: &[RunRecord],
    tags_for: impl Fn(&RunRecord) -> NoteTags,
) -> Vec<WeakTag> {
    let mut overall = Count::default();
    let mut per_tag: BTreeMap<&'static str, Count> = BTreeMap::new();
    for run in runs
        .iter()
        .filter(|r| r.timed && !r.song_key.starts_with(DRILL_PREFIX))
        .take(TAG_RUNS) {
        let tags = tags_for(run);
        for (note, note_tags) in run.notes.iter().zip(tags.iter()) {
            let error = note.outcome.is_error();
            overall.notes += 1;
            overall.errors += error as u32;
            for t in note_tags.iter().copied() {
                let c = per_tag.entry(t).or_default();
                c.notes += 1;
                c.errors += error as u32;
            }
        }
    }
    if overall.errors == 0 {
        return Vec::new();
    }
    let threshold = overall.rate() * RELATIVE_FACTOR;
    let mut weak: Vec<WeakTag> = per_tag
        .into_iter()
        .filter(|(_, c)| c.notes >= MIN_TAG_NOTES && c.errors > 0 && c.rate() >= threshold)
        .map(|(tag, c)| WeakTag { tag, error_rate: c.rate(), notes: c.notes })
        .collect();
    weak.sort_by(|a, b| {
        b.error_rate.total_cmp(&a.error_rate).then(tag_order(a.tag).cmp(&tag_order(b.tag)))
    });
    weak.truncate(MAX_TAGS);
    weak
}

/// Up to `max` (course id, lesson id) practising `tag`: passed lessons first (refreshers),
/// then lessons that are unlocked but not passed yet.
pub fn suggest_lessons(
    courses: &[Course],
    progress: &[LessonProgress],
    tag: &str,
    max: usize,
) -> Vec<(String, String)> {
    let mut passed = Vec::new();
    let mut unlocked = Vec::new();
    for course in courses {
        for lesson in course.lessons().filter(|l| l.tags.iter().any(|t| t == tag)) {
            let is_passed = progress
                .iter()
                .any(|p| p.course_id == course.id && p.lesson_id == lesson.id && p.passed());
            let entry = (course.id.clone(), lesson.id.clone());
            if is_passed {
                passed.push(entry);
            } else if is_unlocked(course, progress, &lesson.id) {
                unlocked.push(entry);
            }
        }
    }
    passed.into_iter().chain(unlocked).take(max).collect()
}

fn tag_phrase(tag: &str) -> &'static str {
    match tag {
        "leap" => "leaps",
        "big_leap" => "big leaps",
        "chord" => "chords",
        "black_keys" => "black keys",
        "fast_run" => "fast runs",
        "syncopation" => "off-beat rhythms",
        "repeated_notes" => "repeated notes",
        "hands_together" => "playing both hands together",
        "left_hand" => "left-hand passages",
        "right_hand" => "right-hand passages",
        _ => "tricky passages",
    }
}

/// Error rate of bars `section.0..=section.1` in each run that has notes there, oldest
/// first. `runs` is newest first, as `recent_runs` returns them; untimed runs are skipped.
pub fn section_trend(runs: &[RunRecord], bars: &BarMap, section: (u32, u32)) -> Vec<f32> {
    let (first, last) = (section.0.min(section.1), section.0.max(section.1));
    runs.iter()
        .rev()
        .filter(|r| r.timed && is_song_key(&r.song_key))
        .filter_map(|run| {
            let (mut notes, mut errors) = (0u32, 0u32);
            for n in &run.notes {
                let bar = bars.bar_at(n.time_s);
                if (first..=last).contains(&bar) {
                    notes += 1;
                    errors += n.outcome.is_error() as u32;
                }
            }
            (notes > 0).then(|| errors as f32 / notes as f32)
        })
        .collect()
}

/// "Bars 12–16 are tricky — mostly left-hand leaps."
pub fn coach_text(section: &WeakSection) -> String {
    let place = if section.first_bar == section.last_bar {
        format!("Bar {} is", section.first_bar)
    } else {
        format!("Bars {}\u{2013}{} are", section.first_bar, section.last_bar)
    };
    let hand = match section.mostly_hand {
        Some(Hand::Left) => Some("left-hand"),
        Some(Hand::Right) => Some("right-hand"),
        None => None,
    };
    let what = match section.main_tags.as_slice() {
        [] => hand.map(|h| format!("{h} notes")),
        [a] => Some(format!("{}{}", hand.map(|h| format!("{h} ")).unwrap_or_default(), tag_phrase(a))),
        [a, b, ..] => Some(format!(
            "{}{} and {}",
            hand.map(|h| format!("{h} ")).unwrap_or_default(),
            tag_phrase(a),
            tag_phrase(b)
        )),
    };
    match what {
        Some(w) => format!("{place} tricky \u{2014} mostly {w}."),
        None => format!("{place} tricky."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::recorder::{NoteOutcome, NoteRecord};
    use crate::course::model::{Hands, Lesson, NoteSource, Unit};

    fn bars() -> BarMap {
        BarMap::new(480, &[], &[]) // 4/4 at 120 BPM: a bar is 2 s
    }

    /// One note per half second for `n_bars` bars; `bad(bar, i)` marks a miss.
    fn run(n_bars: u32, hand: Hand, bad: impl Fn(u32, u32) -> bool) -> RunRecord {
        let mut notes = Vec::new();
        for bar in 1..=n_bars {
            for i in 0..4u32 {
                let miss = bad(bar, i);
                notes.push(NoteRecord {
                    time_s: (bar - 1) as f32 * 2.0 + i as f32 * 0.5,
                    pitch: 60 + (i as u8 % 2) * 12,
                    hand,
                    outcome: if miss { NoteOutcome::Miss } else { NoteOutcome::Hit { timing_ms: 20.0 } },
                    wrong_near: 0,
                });
            }
        }
        RunRecord { song_key: "s".into(), started_at: 0, speed: 1.0, timed: true, notes }
    }

    fn runs(n: usize, bad: impl Fn(u32, u32) -> bool + Copy) -> Vec<RunRecord> {
        (0..n).map(|_| run(10, Hand::Left, bad)).collect()
    }

    #[test]
    fn section_trend_values() {
        // Newest first: the bar 2 error count falls from 2/4 to 1/4 to 0/4 over time.
        let newest = run(3, Hand::Right, |_, _| false);
        let mid = run(3, Hand::Right, |b, i| b == 2 && i == 0);
        let oldest = run(3, Hand::Right, |b, i| b == 2 && i < 2);
        let mut untimed = run(3, Hand::Right, |_, _| true);
        untimed.timed = false;
        let runs = vec![newest, untimed, mid, oldest];
        assert_eq!(section_trend(&runs, &bars(), (2, 2)), vec![0.5, 0.25, 0.0]);
        // Two bars: 2 errors in 8 notes for the oldest run.
        assert_eq!(section_trend(&runs, &bars(), (2, 3))[0], 0.25);
        // Bars the runs never reached give no points; no runs give none.
        assert!(section_trend(&runs, &bars(), (9, 9)).is_empty());
        assert!(section_trend(&[], &bars(), (2, 2)).is_empty());
    }

    #[test]
    fn no_advice_under_three_runs() {
        assert!(weak_sections(&runs(2, |b, _| b == 5), &bars()).is_empty());
        let mut r = runs(5, |b, _| b == 5);
        r[0].timed = false;
        r[1].timed = false;
        r[2].timed = false;
        assert!(weak_sections(&r, &bars()).is_empty());
        assert_eq!(weak_sections(&runs(3, |b, _| b == 5), &bars()).len(), 1);
    }

    #[test]
    fn section_found_and_merged_max_4_bars() {
        let s = weak_sections(&runs(5, |b, _| (3..=5).contains(&b)), &bars());
        assert_eq!((s[0].first_bar, s[0].last_bar), (3, 5));
        assert_eq!(s[0].error_rate, 1.0);
        assert_eq!(s[0].mostly_hand, Some(Hand::Left));
        // Six consecutive bad bars are split into at most 4 bars per section.
        let s = weak_sections(&runs(5, |b, _| (2..=7).contains(&b)), &bars());
        assert!(s.iter().all(|x| x.last_bar - x.first_bar < 4));
        assert_eq!(s.len(), 2);
    }

    #[test]
    fn section_needs_25pct_and_1_5x() {
        // Every bar has 1 miss in 4 (25 %): rate equals the song rate, not 1.5x.
        assert!(weak_sections(&runs(5, |_, i| i == 0), &bars()).is_empty());
        // Bar 4 has 1/4 = 25 % but the song rate is 25/40... build: bar 4 one miss, others none.
        // song rate 2.5 %, bar rate 25 % passes both.
        assert_eq!(weak_sections(&runs(5, |b, i| b == 4 && i == 0), &bars()).len(), 1);
        // 1.5x holds but under 25 %: needs 2/8 notes; use a bar where 1 of 4 is wrong only
        // in two of five runs (10 % of that bar's notes).
        let mut r = runs(5, |_, _| false);
        for run in r.iter_mut().take(2) {
            run.notes[12].outcome = NoteOutcome::Miss; // bar 4
        }
        assert!(weak_sections(&r, &bars()).is_empty());
    }

    #[test]
    fn max_three_sections_worst_first() {
        // Bars 1, 3, 5, 7 are bad, with decreasing error rates.
        let r = runs(5, |b, i| match b {
            1 => true,
            3 => i < 3,
            5 => i < 2,
            7 => i < 1,
            _ => false,
        });
        let s = weak_sections(&r, &bars());
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].first_bar, 1);
        assert_eq!(s[1].first_bar, 3);
        assert_eq!(s[2].first_bar, 5);
    }

    fn tagged(runs: &[RunRecord]) -> Vec<WeakTag> {
        weak_tags(runs, |r| {
            r.notes
                .iter()
                .map(|n| if n.pitch >= 72 { vec!["leap"] } else { vec!["chord"] })
                .collect::<Vec<_>>()
                .into()
        })
    }

    fn with_key(mut runs: Vec<RunRecord>, key: &str) -> Vec<RunRecord> {
        for r in &mut runs {
            r.song_key = key.into();
        }
        runs
    }

    #[test]
    fn drill_and_lesson_runs_do_not_feed_song_analysis() {
        let bad = |b: u32, _| b == 5;
        for key in ["drill:s", "lesson:c/l"] {
            let r = with_key(runs(5, bad), key);
            assert!(weak_sections(&r, &bars()).is_empty(), "{key}");
            assert!(section_trend(&r, &bars(), (5, 5)).is_empty(), "{key}");
        }
        // Drill runs in front of real runs are skipped, not counted in the 5-run window.
        let mut mixed = with_key(runs(5, |_, _| false), "drill:s");
        mixed.extend(runs(5, bad));
        assert_eq!(weak_sections(&mixed, &bars()).len(), 1);
    }

    #[test]
    fn weak_tags_ignore_drills_but_keep_lessons() {
        let many = runs(5, |_, i| i % 2 == 1);
        assert!(tagged(&with_key(many.clone(), "drill:s")).is_empty());
        assert_eq!(tagged(&with_key(many, "lesson:c/l")).len(), 1);
    }

    #[test]
    fn weak_tag_needs_30_notes() {
        // Notes at index 1 and 3 of each bar have pitch 72 ("leap"); they always miss.
        let many = runs(5, |_, i| i % 2 == 1); // 20 leap notes per ... 10 bars * 2 * 5 = 100
        let w = tagged(&many);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].tag, "leap");
        assert_eq!(w[0].notes, 100);
        assert!((w[0].error_rate - 1.0).abs() < 1e-6);
        // Only 1 run of 10 bars: 20 leap notes < 30.
        assert!(tagged(&many[..1]).is_empty());
    }

    #[test]
    fn zero_errors_no_advice_no_nan() {
        let clean = runs(5, |_, _| false);
        assert!(weak_sections(&clean, &bars()).is_empty());
        assert!(tagged(&clean).is_empty());
        assert!(weak_sections(&[], &bars()).is_empty());
        assert!(tagged(&[]).is_empty());
        let empty_runs: Vec<RunRecord> = (0..5)
            .map(|_| RunRecord { song_key: "s".into(), started_at: 0, speed: 1.0, timed: true, notes: vec![] })
            .collect();
        assert!(weak_sections(&empty_runs, &bars()).is_empty());
        assert!(tagged(&empty_runs).is_empty());
        // A very short song (4 notes) still produces no NaN.
        for w in weak_sections(&(0..3).map(|_| run(1, Hand::Right, |_, i| i == 0)).collect::<Vec<_>>(), &bars()) {
            assert!(w.error_rate.is_finite());
        }
    }

    fn lesson(id: &str, tags: &[&str]) -> Lesson {
        Lesson {
            id: id.into(),
            title: id.into(),
            instruction: String::new(),
            source: NoteSource::Melody { right: "C4/4".into(), left: None },
            hands: Hands::Right,
            tags: tags.iter().map(|t| t.to_string()).collect(),
            bpm: 60.0,
            beats_per_bar: 4,
            goal: 0.8,
        }
    }

    fn course() -> Course {
        Course {
            id: "c".into(),
            title: "C".into(),
            description: String::new(),
            units: vec![Unit {
                id: "u".into(),
                title: "U".into(),
                lessons: vec![
                    lesson("a", &["leap"]),
                    lesson("b", &["chord"]),
                    lesson("c", &["leap"]),
                    lesson("d", &["leap"]),
                    lesson("e", &["leap"]),
                ],
            }],
        }
    }

    #[test]
    fn suggest_passed_first_then_unlocked() {
        let mut pa = LessonProgress::new("c", "a");
        pa.best_stars = 2;
        let mut pb = LessonProgress::new("c", "b");
        pb.best_stars = 1;
        let mut pc = LessonProgress::new("c", "c");
        pc.best_stars = 3;
        // d is unlocked (c passed), e is locked.
        let progress = [pa, pb, pc];
        let got = suggest_lessons(&[course()], &progress, "leap", 3);
        assert_eq!(
            got,
            vec![("c".into(), "a".into()), ("c".into(), "c".into()), ("c".into(), "d".into())]
        );
        assert_eq!(suggest_lessons(&[course()], &progress, "leap", 2).len(), 2);
        assert!(suggest_lessons(&[course()], &progress, "fast_run", 3).is_empty());
        // Nothing passed: only the first lesson is unlocked.
        assert_eq!(suggest_lessons(&[course()], &[], "leap", 3), vec![("c".into(), "a".into())]);
    }

    #[test]
    fn coach_text_examples() {
        let s = WeakSection {
            first_bar: 12,
            last_bar: 16,
            error_rate: 0.5,
            main_tags: vec!["leap"],
            mostly_hand: Some(Hand::Left),
        };
        assert_eq!(coach_text(&s), "Bars 12\u{2013}16 are tricky \u{2014} mostly left-hand leaps.");
        let s = WeakSection { first_bar: 3, last_bar: 3, main_tags: vec!["chord", "fast_run"], mostly_hand: None, ..s };
        assert_eq!(coach_text(&s), "Bar 3 is tricky \u{2014} mostly chords and fast runs.");
        let s = WeakSection { main_tags: vec![], ..s };
        assert_eq!(coach_text(&s), "Bar 3 is tricky.");
    }
}
