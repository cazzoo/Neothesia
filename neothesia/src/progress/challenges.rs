//! Daily and weekly challenge rules. Deterministic for (day, seed); nothing reads the clock.

use super::events::ProgressEvent;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ChallengeKind {
    PlayMinutes,
    FinishLessons,
    EarnStars,
    TodayPractice,
    AccuracyAtFull,
    ImprovePassage,
    RevisitSong,
    NoteStreak,
    LessonWithTag(String),
    WeekPracticeDays,
    WeekStars,
    WeekUnit,
    WeekImprove,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Challenge {
    pub id: String,
    pub kind: ChallengeKind,
    pub target: u32,
    pub progress: u32,
    pub reward: u32,
    /// Local day (daily) or the Monday of the week (weekly).
    pub day: i64,
    pub weekly: bool,
    pub done: bool,
    /// Set on a challenge that replaced another through the daily swap.
    pub swapped: bool,
}

pub struct ChallengeContext {
    pub level: u32,
    pub weak_tag: Option<String>,
    pub has_course_progress: bool,
    pub has_songs: bool,
}

/// Running totals for the current day/week, already including the event being applied.
#[derive(Debug, Clone, Default)]
pub struct DayTotals {
    pub active_secs: f32,
    pub lessons: u32,
    pub new_stars: u32,
    pub practice_done: bool,
    pub week_days_counted: u32,
    pub week_stars: u32,
    /// For a RunFinished: whole days since that song was last played before this run
    /// (None = never played before, which does not count as a revisit).
    pub days_since_last_play: Option<u32>,
}

const DAILY_REWARDS: [u32; 3] = [50, 75, 100];
const WEEKLY_REWARD: u32 = 300;

const DAILY_POOL: [ChallengeKind; 8] = [
    ChallengeKind::PlayMinutes,
    ChallengeKind::FinishLessons,
    ChallengeKind::EarnStars,
    ChallengeKind::TodayPractice,
    ChallengeKind::AccuracyAtFull,
    ChallengeKind::ImprovePassage,
    ChallengeKind::RevisitSong,
    ChallengeKind::NoteStreak,
];

fn is_course_kind(k: &ChallengeKind) -> bool {
    matches!(
        k,
        ChallengeKind::FinishLessons
            | ChallengeKind::EarnStars
            | ChallengeKind::TodayPractice
            | ChallengeKind::LessonWithTag(_)
    )
}

fn is_song_kind(k: &ChallengeKind) -> bool {
    matches!(
        k,
        ChallengeKind::AccuracyAtFull
            | ChallengeKind::ImprovePassage
            | ChallengeKind::RevisitSong
            | ChallengeKind::NoteStreak
    )
}

fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

fn hash(day: i64, seed: u64, salt: u64) -> u64 {
    mix(mix(day as u64) ^ mix(seed) ^ mix(salt.wrapping_add(0xA5A5)))
}

fn band(level: u32) -> usize {
    match level {
        0..=5 => 0,
        6..=15 => 1,
        _ => 2,
    }
}

fn target_for(kind: &ChallengeKind, level: u32) -> u32 {
    let b = band(level);
    match kind {
        ChallengeKind::PlayMinutes => [10, 15, 20][b],
        ChallengeKind::FinishLessons => [1, 2, 3][b],
        ChallengeKind::EarnStars => [2, 3, 4][b],
        ChallengeKind::AccuracyAtFull => [85, 90, 95][b],
        ChallengeKind::NoteStreak => [30, 60, 100][b],
        ChallengeKind::TodayPractice
        | ChallengeKind::ImprovePassage
        | ChallengeKind::RevisitSong
        | ChallengeKind::LessonWithTag(_)
        | ChallengeKind::WeekUnit => 1,
        ChallengeKind::WeekPracticeDays => 5,
        ChallengeKind::WeekStars => 10,
        ChallengeKind::WeekImprove => 2,
    }
}

fn make(kind: ChallengeKind, level: u32, reward: u32, day: i64, weekly: bool, id: String) -> Challenge {
    Challenge {
        target: target_for(&kind, level),
        id,
        kind,
        progress: 0,
        reward,
        day,
        weekly,
        done: false,
        swapped: false,
    }
}

/// Pool candidates ordered by preference then by seeded hash.
fn ordered_candidates(day: i64, ctx: &ChallengeContext, seed: u64, salt: u64) -> Vec<ChallengeKind> {
    let mut preferred: Vec<ChallengeKind> = Vec::new();
    let mut rest: Vec<ChallengeKind> = Vec::new();
    for k in DAILY_POOL.iter() {
        let unfit = (is_course_kind(k) && !ctx.has_course_progress) || (is_song_kind(k) && !ctx.has_songs);
        if unfit {
            rest.push(k.clone());
        } else {
            preferred.push(k.clone());
        }
    }
    let key = |k: &ChallengeKind| hash(day, seed, salt ^ (DAILY_POOL.iter().position(|p| p == k).unwrap_or(0) as u64 + 1));
    preferred.sort_by_key(key);
    rest.sort_by_key(key);
    preferred.extend(rest);
    preferred
}

/// Three daily challenges, rewards 50/75/100 by position, no duplicate kinds.
pub fn daily_set(day: i64, ctx: &ChallengeContext, seed: u64) -> Vec<Challenge> {
    let mut kinds: Vec<ChallengeKind> = Vec::new();
    let mut candidates = ordered_candidates(day, ctx, seed, 0).into_iter();
    if let Some(tag) = &ctx.weak_tag {
        kinds.push(ChallengeKind::LessonWithTag(tag.clone()));
    }
    while kinds.len() < 3 {
        match candidates.next() {
            Some(k) => kinds.push(k),
            None => break,
        }
    }
    // Deterministic order so the tag challenge is not always first.
    kinds.sort_by_key(|k| hash(day, seed, 1000 + DAILY_POOL.iter().position(|p| p == k).map_or(99, |p| p as u64)));
    kinds
        .into_iter()
        .enumerate()
        .map(|(i, k)| make(k, ctx.level, DAILY_REWARDS[i], day, false, format!("d{day}-{i}")))
        .collect()
}

/// Monday on or before `day` (day 0 = 1970-01-01, a Thursday).
pub fn week_start(day: i64) -> i64 {
    day - (day + 3).rem_euclid(7)
}

pub fn weekly(week_start: i64, ctx: &ChallengeContext, seed: u64) -> Challenge {
    let all = [
        ChallengeKind::WeekPracticeDays,
        ChallengeKind::WeekStars,
        ChallengeKind::WeekUnit,
        ChallengeKind::WeekImprove,
    ];
    let pool: Vec<&ChallengeKind> = all
        .iter()
        .filter(|k| ctx.has_course_progress || matches!(k, ChallengeKind::WeekPracticeDays | ChallengeKind::WeekImprove))
        .collect();
    let pool = if pool.is_empty() { all.iter().collect() } else { pool };
    let kind = pool[(hash(week_start, seed, 7) % pool.len() as u64) as usize].clone();
    make(kind, ctx.level, WEEKLY_REWARD, week_start, true, format!("w{week_start}"))
}

/// Replace `set[index]` with another kind. False if a swap already happened in this set,
/// the challenge is done, or nothing else is available.
pub fn swap(set: &mut [Challenge], index: usize, ctx: &ChallengeContext, seed: u64) -> bool {
    if index >= set.len() || set[index].done || set.iter().any(|c| c.swapped) {
        return false;
    }
    let day = set[index].day;
    let taken: Vec<ChallengeKind> = set.iter().map(|c| c.kind.clone()).collect();
    let Some(kind) = ordered_candidates(day, ctx, seed, 500 + index as u64)
        .into_iter()
        .find(|k| !taken.contains(k))
    else {
        return false;
    };
    let old = &set[index];
    let mut new = make(kind, ctx.level, old.reward, day, false, format!("d{day}-{index}s"));
    new.swapped = true;
    set[index] = new;
    true
}

/// Update progress from an event. `totals` already include the event. True when the
/// challenge just completed (never true twice).
pub fn apply(ch: &mut Challenge, ev: &ProgressEvent, totals: &DayTotals) -> bool {
    if ch.done {
        return false;
    }
    let reached = match (&ch.kind, ev) {
        (ChallengeKind::PlayMinutes, _) => Some((totals.active_secs / 60.0) as u32),
        (ChallengeKind::FinishLessons, _) => Some(totals.lessons),
        (ChallengeKind::EarnStars, _) => Some(totals.new_stars),
        (ChallengeKind::TodayPractice, _) => Some(totals.practice_done as u32),
        (ChallengeKind::WeekPracticeDays, _) => Some(totals.week_days_counted),
        (ChallengeKind::WeekStars, _) => Some(totals.week_stars),
        (
            ChallengeKind::AccuracyAtFull,
            ProgressEvent::RunFinished {
                timed: true, at_full_speed: true, accuracy, song_key, notes_played, ..
            },
        ) => {
            // Plain songs only, and long enough to mean something (lessons and drills are tiny).
            if crate::coach::recorder::is_song_key(song_key) && *notes_played >= 50 {
                Some((accuracy * 100.0 + 1e-3).floor().max(0.0) as u32)
            } else {
                None
            }
        }
        (ChallengeKind::NoteStreak, ProgressEvent::RunFinished { max_streak, .. }) => Some(*max_streak),
        (ChallengeKind::RevisitSong, ProgressEvent::RunFinished { .. }) => {
            Some(totals.days_since_last_play.is_some_and(|d| d >= 7) as u32)
        }
        (ChallengeKind::ImprovePassage | ChallengeKind::WeekImprove, ProgressEvent::SectionImproved { .. }) => {
            Some(ch.progress + 1)
        }
        (ChallengeKind::LessonWithTag(tag), ProgressEvent::LessonFinished { tags, stars, .. }) => {
            Some((*stars >= 1 && tags.contains(tag)) as u32)
        }
        (ChallengeKind::WeekUnit, ProgressEvent::LessonFinished { unit_completed, .. }) => {
            Some(*unit_completed as u32)
        }
        _ => None,
    };
    let Some(v) = reached else { return false };
    ch.progress = ch.progress.max(v.min(ch.target));
    if ch.progress >= ch.target {
        ch.done = true;
        return true;
    }
    false
}

/// Generate only for a day after the latest one already generated.
pub fn should_regenerate(latest_generated_day: Option<i64>, today: i64) -> bool {
    latest_generated_day.is_none_or(|l| today > l)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn ctx() -> ChallengeContext {
        ChallengeContext { level: 1, weak_tag: None, has_course_progress: true, has_songs: true }
    }

    fn run(secs_streak: u32, acc: f32, full: bool) -> ProgressEvent {
        ProgressEvent::RunFinished {
            song_key: "s".into(),
            timed: true,
            speed: 1.0,
            active_secs: 60.0,
            notes_played: 100,
            notes_hit: 90,
            accuracy: acc,
            max_streak: secs_streak,
            perfect: false,
            at_full_speed: full,
            devices: vec![],
        }
    }

    fn one(kind: ChallengeKind, level: u32) -> Challenge {
        make(kind, level, 50, 10, false, "x".into())
    }

    #[test]
    fn accuracy_at_full_needs_a_real_song() {
        let mk = |key: &str, notes: u32| ProgressEvent::RunFinished {
            song_key: key.into(),
            timed: true,
            speed: 1.0,
            active_secs: 60.0,
            notes_played: notes,
            notes_hit: notes,
            accuracy: 1.0,
            max_streak: notes,
            perfect: true,
            at_full_speed: true,
            devices: vec![],
        };
        let t = DayTotals::default();
        for (key, notes) in [("drill:x", 100), ("lesson:a/b", 100), ("s.mid", 10)] {
            let mut c = one(ChallengeKind::AccuracyAtFull, 1);
            assert!(!apply(&mut c, &mk(key, notes), &t) && c.progress == 0, "{key} {notes}");
        }
        let mut c = one(ChallengeKind::AccuracyAtFull, 1);
        assert!(apply(&mut c, &mk("s.mid", 60), &t));
    }

    #[test]
    fn daily_three_distinct_kinds() {
        for day in 0..200 {
            for weak in [None, Some("chord".to_string())] {
                let c = ChallengeContext { weak_tag: weak, ..ctx() };
                let set = daily_set(day, &c, 7);
                assert_eq!(set.len(), 3);
                let kinds: HashSet<_> = set.iter().map(|c| c.kind.clone()).collect();
                assert_eq!(kinds.len(), 3, "day {day}");
            }
        }
    }

    #[test]
    fn rewards_by_position() {
        let set = daily_set(5, &ctx(), 1);
        assert_eq!(set.iter().map(|c| c.reward).collect::<Vec<_>>(), vec![50, 75, 100]);
        assert_eq!(weekly(week_start(5), &ctx(), 1).reward, 300);
        assert!(weekly(0, &ctx(), 1).weekly);
    }

    #[test]
    fn targets_scale_with_band() {
        let t = |k: ChallengeKind, l| target_for(&k, l);
        assert_eq!([1, 5, 6, 15, 16].map(|l| t(ChallengeKind::PlayMinutes, l)), [10, 10, 15, 15, 20]);
        assert_eq!([1, 6, 16].map(|l| t(ChallengeKind::AccuracyAtFull, l)), [85, 90, 95]);
        assert_eq!([1, 6, 16].map(|l| t(ChallengeKind::NoteStreak, l)), [30, 60, 100]);
        assert_eq!([1, 6, 16].map(|l| t(ChallengeKind::FinishLessons, l)), [1, 2, 3]);
        assert_eq!([1, 6, 16].map(|l| t(ChallengeKind::EarnStars, l)), [2, 3, 4]);
        let set = daily_set(3, &ChallengeContext { level: 20, ..ctx() }, 1);
        for c in &set {
            assert_eq!(c.target, target_for(&c.kind, 20));
        }
    }

    #[test]
    fn weak_tag_gets_one_challenge() {
        for day in 0..50 {
            let c = ChallengeContext { weak_tag: Some("leap".into()), ..ctx() };
            let n = daily_set(day, &c, 3)
                .iter()
                .filter(|c| c.kind == ChallengeKind::LessonWithTag("leap".into()))
                .count();
            assert_eq!(n, 1);
        }
    }

    #[test]
    fn no_course_prefers_song_challenges() {
        let c = ChallengeContext { has_course_progress: false, ..ctx() };
        for day in 0..50 {
            for ch in daily_set(day, &c, 3) {
                assert!(!is_course_kind(&ch.kind), "{:?}", ch.kind);
            }
        }
        // Vice versa: no songs prefers course/neutral kinds.
        let c = ChallengeContext { has_songs: false, ..ctx() };
        for ch in daily_set(1, &c, 3) {
            assert!(!is_song_kind(&ch.kind));
        }
        // Weekly without courses avoids unit/stars.
        let c = ChallengeContext { has_course_progress: false, ..ctx() };
        for w in 0..30 {
            let k = weekly(w * 7, &c, 2).kind;
            assert!(matches!(k, ChallengeKind::WeekPracticeDays | ChallengeKind::WeekImprove));
        }
    }

    #[test]
    fn deterministic_for_day_and_seed() {
        assert_eq!(daily_set(42, &ctx(), 9), daily_set(42, &ctx(), 9));
        assert_eq!(weekly(40, &ctx(), 9), weekly(40, &ctx(), 9));
        let differs = (0..20).any(|d| daily_set(d, &ctx(), 1) != daily_set(d, &ctx(), 2));
        assert!(differs);
    }

    #[test]
    fn swap_once_per_day() {
        let mut set = daily_set(8, &ctx(), 4);
        let before = set.clone();
        assert!(swap(&mut set, 1, &ctx(), 4));
        assert_ne!(set[1].kind, before[1].kind);
        assert_eq!(set[1].reward, before[1].reward);
        let kinds: HashSet<_> = set.iter().map(|c| c.kind.clone()).collect();
        assert_eq!(kinds.len(), 3);
        assert!(!swap(&mut set, 0, &ctx(), 4));
        // A completed challenge cannot be swapped.
        let mut set = daily_set(8, &ctx(), 4);
        set[0].done = true;
        assert!(!swap(&mut set, 0, &ctx(), 4));
    }

    #[test]
    fn play_minutes_progress_and_complete_once() {
        let mut ch = one(ChallengeKind::PlayMinutes, 1);
        let ev = run(10, 0.5, false);
        let mut t = DayTotals { active_secs: 300.0, ..Default::default() };
        assert!(!apply(&mut ch, &ev, &t));
        assert_eq!(ch.progress, 5);
        t.active_secs = 600.0;
        assert!(apply(&mut ch, &ev, &t));
        assert!(ch.done);
        t.active_secs = 900.0;
        assert!(!apply(&mut ch, &ev, &t));
        assert_eq!(ch.progress, 10);
    }

    #[test]
    fn revisit_song_needs_7_days() {
        let ev = run(10, 0.5, false);
        for (since, ok) in [(None, false), (Some(0), false), (Some(6), false), (Some(7), true)] {
            let mut ch = one(ChallengeKind::RevisitSong, 1);
            let t = DayTotals { days_since_last_play: since, ..Default::default() };
            assert_eq!(apply(&mut ch, &ev, &t), ok, "{since:?}");
        }
    }

    #[test]
    fn event_driven_kinds() {
        let t = DayTotals::default();
        let mut acc = one(ChallengeKind::AccuracyAtFull, 1);
        assert!(!apply(&mut acc, &run(0, 0.95, false), &t));
        assert!(!apply(&mut acc, &run(0, 0.80, true), &t));
        assert!(apply(&mut acc, &run(0, 0.86, true), &t));
        let mut ns = one(ChallengeKind::NoteStreak, 1);
        assert!(apply(&mut ns, &run(30, 0.5, false), &t));
        let mut tag = one(ChallengeKind::LessonWithTag("chord".into()), 1);
        let lf = |tags: Vec<String>, stars| ProgressEvent::LessonFinished {
            course_id: "c".into(), lesson_id: "l".into(), stars, previous_best: 0,
            is_review: false, tags, unit_completed: true, course_completed: false,
        };
        assert!(!apply(&mut tag, &lf(vec!["leap".into()], 3), &t));
        assert!(!apply(&mut tag, &lf(vec!["chord".into()], 0), &t));
        assert!(apply(&mut tag, &lf(vec!["chord".into()], 1), &t));
        let mut wu = one(ChallengeKind::WeekUnit, 1);
        assert!(apply(&mut wu, &lf(vec![], 1), &t));
        let mut wi = one(ChallengeKind::WeekImprove, 1);
        wi.target = 2;
        let si = ProgressEvent::SectionImproved { song_key: "s".into(), section: (0, 4) };
        assert!(!apply(&mut wi, &si, &t));
        assert!(apply(&mut wi, &si, &t));
    }

    #[test]
    fn regenerate_only_forward() {
        assert!(should_regenerate(None, 10));
        assert!(should_regenerate(Some(10), 11));
        assert!(!should_regenerate(Some(10), 10));
        assert!(!should_regenerate(Some(10), 9));
    }

    #[test]
    fn week_start_is_monday() {
        // 1970-01-05 was a Monday (day 4).
        assert_eq!(week_start(4), 4);
        assert_eq!(week_start(10), 4);
        assert_eq!(week_start(11), 11);
        assert_eq!(week_start(0), -3);
        for d in -20..40 {
            let w = week_start(d);
            assert!(w <= d && d - w < 7 && (w - 4).rem_euclid(7) == 0);
        }
    }
}
