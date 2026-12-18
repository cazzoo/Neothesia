//! Spaced review dates and the Today's practice mix.

use super::model::Course;
use super::progress::{LessonProgress, is_unlocked};

/// Review gaps in local calendar days; the last one repeats.
pub const REVIEW_INTERVALS: [i64; 5] = [1, 3, 7, 14, 30];
const MAX_INTERVAL: i64 = 30;

fn interval(step: u8) -> i64 {
    REVIEW_INTERVALS[(step as usize).min(REVIEW_INTERVALS.len() - 1)]
}

/// After a review run: >= 2 stars advances a step, 1 star keeps it, 0 returns to 1 day.
/// Returns the new step and the day the next review is due.
pub fn next_review(step: u8, stars: u8, today: i64) -> (u8, i64) {
    let last = (REVIEW_INTERVALS.len() - 1) as u8;
    let step = step.min(last);
    let new_step = match stars {
        0 => 0,
        1 => step,
        _ => (step + 1).min(last),
    };
    (new_step, today + interval(new_step))
}

pub fn is_due(due_day: i64, today: i64) -> bool {
    due_day <= today
}

/// Local calendar day number for a unix time and the local UTC offset.
pub fn local_day(unix_secs: i64, utc_offset_secs: i32) -> i64 {
    (unix_secs + utc_offset_secs as i64).div_euclid(86_400)
}

/// Day a passed lesson is effectively due, tolerant of a clock that moved backwards:
/// a last run in the future is due today, and a due date further away than the longest
/// interval is pulled in so a lesson can never be stuck.
pub fn effective_due_day(p: &LessonProgress, today: i64) -> i64 {
    if p.last_day > today {
        today
    } else {
        p.due_day.min(today + MAX_INTERVAL)
    }
}

/// Days until due, never negative.
pub fn days_until_due(p: &LessonProgress, today: i64) -> i64 {
    (effective_due_day(p, today) - today).max(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PracticePart {
    WarmUp,
    Review,
    New,
}

/// `(course_id, lesson_id)`.
pub type LessonKey = (String, String);

fn passed(p: &LessonProgress) -> bool {
    p.best_stars >= 1
}

/// Build the session: Warm-up, Review, New. Missing parts are left out.
/// Lessons are identified by `(course_id, lesson_id)`.
pub fn todays_practice(
    courses: &[Course],
    progress: &[LessonProgress],
    weak_tags: &[String],
    today: i64,
) -> Vec<(PracticePart, LessonKey)> {
    // Passed lessons in course order, with their progress.
    let mut passed_lessons: Vec<(usize, &str, &super::model::Lesson, &LessonProgress)> = Vec::new();
    let mut order = 0;
    for course in courses {
        for lesson in course.lessons() {
            if let Some(p) = progress
                .iter()
                .find(|p| p.course_id == course.id && p.lesson_id == lesson.id)
                && passed(p)
            {
                passed_lessons.push((order, course.id.as_str(), lesson, p));
            }
            order += 1;
        }
    }

    // Review: earliest due first, course order breaks ties.
    let review = passed_lessons
        .iter()
        .filter(|(_, _, _, p)| is_due(effective_due_day(p, today), today))
        .min_by_key(|(order, _, _, p)| (effective_due_day(p, today), *order))
        .map(|(_, c, l, _)| (c.to_string(), l.id.clone()));

    // Warm-up: weakest technique first, else the most recently passed lesson.
    let candidates = || {
        passed_lessons
            .iter()
            .filter(|(_, c, l, _)| {
                review.as_ref().is_none_or(|(rc, rl)| !(rc == c && rl == &l.id))
            })
    };
    let by_tag = weak_tags.iter().find_map(|tag| {
        candidates()
            .filter(|(_, _, l, _)| l.tags.iter().any(|t| t == tag))
            .min_by(|(oa, _, _, a), (ob, _, _, b)| {
                a.best_stars
                    .cmp(&b.best_stars)
                    .then(a.best_accuracy.total_cmp(&b.best_accuracy))
                    .then(oa.cmp(ob))
            })
    });
    let warm_up = by_tag
        .or_else(|| candidates().max_by_key(|(order, _, _, p)| (p.last_day, *order)))
        .map(|(_, c, l, _)| (c.to_string(), l.id.clone()));

    // New: next unlocked, unstarred, unskipped lesson of the first course that has one.
    let new = courses.iter().find_map(|course| {
        let progress_here: Vec<LessonProgress> = progress
            .iter()
            .filter(|p| p.course_id == course.id)
            .cloned()
            .collect();
        course
            .lessons()
            .find(|l| {
                let p = progress_here.iter().find(|p| p.lesson_id == l.id);
                p.is_none_or(|p| p.best_stars == 0 && !p.skipped)
                    && is_unlocked(course, &progress_here, &l.id)
            })
            .map(|l| (course.id.clone(), l.id.clone()))
    });

    let mut out = Vec::new();
    if let Some(id) = warm_up {
        out.push((PracticePart::WarmUp, id));
    }
    if let Some(id) = review {
        out.push((PracticePart::Review, id));
    }
    if let Some(id) = new {
        out.push((PracticePart::New, id));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::model::{Hands, Lesson, NoteSource, Unit};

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

    fn k(id: &str) -> LessonKey {
        ("c".to_string(), id.to_string())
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
                    lesson("a", &["right_hand"]),
                    lesson("b", &["left_hand"]),
                    lesson("c", &["chord"]),
                    lesson("d", &["leap"]),
                ],
            }],
        }
    }

    fn prog(id: &str, stars: u8, last_day: i64, due_day: i64) -> LessonProgress {
        LessonProgress {
            best_stars: stars,
            last_day,
            due_day,
            best_accuracy: stars as f32 / 3.0,
            ..LessonProgress::new("c", id)
        }
    }

    #[test]
    fn review_steps() {
        assert_eq!(next_review(0, 2, 100), (1, 103));
        assert_eq!(next_review(0, 3, 100), (1, 103));
        assert_eq!(next_review(1, 1, 100), (1, 103));
        assert_eq!(next_review(2, 0, 100), (0, 101));
        assert_eq!(next_review(3, 2, 100), (4, 130));
        assert_eq!(next_review(4, 2, 100), (4, 130)); // 30 repeats
        assert_eq!(next_review(4, 1, 100), (4, 130));
        assert_eq!(next_review(200, 2, 100), (4, 130)); // garbage step stays in range
    }

    #[test]
    fn local_day_uses_offset_and_handles_negatives() {
        assert_eq!(local_day(0, 0), 0);
        assert_eq!(local_day(86_399, 0), 0);
        assert_eq!(local_day(86_399, 1), 1);
        assert_eq!(local_day(0, -3600), -1);
    }

    #[test]
    fn due_never_negative_and_future_last_day_is_due() {
        assert!(is_due(10, 10));
        assert!(is_due(9, 10));
        assert!(!is_due(11, 10));
        // Clock moved backwards: last run is "tomorrow" and due date is far away.
        let p = prog("a", 2, 500, 530);
        assert!(is_due(effective_due_day(&p, 100), 100));
        assert_eq!(days_until_due(&p, 100), 0);
        // Overdue lesson: zero, not negative.
        assert_eq!(days_until_due(&prog("a", 2, 1, 3), 100), 0);
        // A due date beyond the longest interval cannot happen for real; it never sticks.
        let stuck = prog("a", 2, 90, 10_000);
        assert!(effective_due_day(&stuck, 100) <= 130);
        // next_review is always at least a day ahead.
        for step in 0..8 {
            for stars in 0..4 {
                assert!(next_review(step, stars, 100).1 >= 101);
            }
        }
    }

    #[test]
    fn todays_practice_parts_and_fallbacks() {
        let courses = [course()];

        let weak = vec!["left_hand".to_string()];

        // Nothing played: only the first lesson as New.
        assert_eq!(
            todays_practice(&courses, &[], &[], 100),
            vec![(PracticePart::New, k("a"))]
        );

        // a passed yesterday (due today), b passed recently (not due), c is next.
        let progress = vec![prog("a", 1, 99, 100), prog("b", 2, 100, 103)];
        let got = todays_practice(&courses, &progress, &weak, 100);
        assert_eq!(
            got,
            vec![
                (PracticePart::WarmUp, k("b")), // weak tag left_hand
                (PracticePart::Review, k("a")),
                (PracticePart::New, k("c")),
            ]
        );

        // Fallback warm-up: no tag match -> most recently passed lesson.
        let got = todays_practice(&courses, &progress, &["leap".to_string()], 100);
        assert_eq!(got[0], (PracticePart::WarmUp, k("b")));
        let got = todays_practice(&courses, &progress, &[], 100);
        assert_eq!(got[0], (PracticePart::WarmUp, k("b")));

        // Nothing due: no review part.
        let calm = vec![prog("a", 1, 99, 102), prog("b", 2, 100, 103)];
        let got = todays_practice(&courses, &calm, &[], 100);
        assert!(got.iter().all(|(part, _)| *part != PracticePart::Review));
        assert_eq!(got.last().unwrap(), &(PracticePart::New, k("c")));

        // Single passed lesson that is due: it is the Review, not duplicated as Warm-up.
        let one = vec![prog("a", 1, 99, 100)];
        let got = todays_practice(&courses, &one, &[], 100);
        assert_eq!(
            got,
            vec![
                (PracticePart::Review, k("a")),
                (PracticePart::New, k("b"))
            ]
        );

        // Earliest due wins; skipped lessons are not offered as New again.
        let many = vec![
            prog("a", 1, 90, 95),
            prog("b", 1, 90, 92),
            LessonProgress { skipped: true, ..prog("c", 0, 90, 0) },
        ];
        let got = todays_practice(&courses, &many, &[], 100);
        assert!(got.contains(&(PracticePart::Review, k("b"))));
        assert!(got.contains(&(PracticePart::New, k("d"))));

        // Everything finished: only review/warm-up remain.
        let done: Vec<_> = ["a", "b", "c", "d"].iter().map(|id| prog(id, 3, 100, 101)).collect();
        let got = todays_practice(&courses, &done, &[], 100);
        assert!(got.iter().all(|(part, _)| *part != PracticePart::New));
    }

    #[test]
    fn warmup_uses_weak_tag() {
        let courses = [course()];
        let progress = vec![prog("a", 3, 90, 130), prog("b", 2, 99, 130)];
        // Without weak tags the most recently passed lesson (b) warms up.
        let none = todays_practice(&courses, &progress, &[], 100);
        assert_eq!(none[0], (PracticePart::WarmUp, k("b")));
        let weak = |t: &str| vec![t.to_string()];
        let got = todays_practice(&courses, &progress, &weak("right_hand"), 100);
        assert_eq!(got[0], (PracticePart::WarmUp, k("a")));
        let got = todays_practice(&courses, &progress, &weak("left_hand"), 100);
        assert_eq!(got[0], (PracticePart::WarmUp, k("b")));
        // The first weak tag with a matching passed lesson wins.
        let both = vec!["chord".to_string(), "right_hand".to_string()];
        assert_eq!(todays_practice(&courses, &progress, &both, 100)[0], (PracticePart::WarmUp, k("a")));
    }

    #[test]
    fn todays_practice_same_lesson_id_in_two_courses() {
        let mut other = course();
        other.id = "d".into();
        let courses = [course(), other];
        // "a" passed in course d only: it is the review, and c/a stays the new lesson.
        let progress = vec![LessonProgress {
            best_stars: 2,
            last_day: 99,
            due_day: 100,
            ..LessonProgress::new("d", "a")
        }];
        let got = todays_practice(&courses, &progress, &[], 100);
        assert_eq!(got[0], (PracticePart::Review, ("d".to_string(), "a".to_string())));
        assert_eq!(got.last().unwrap(), &(PracticePart::New, k("a")));
    }
}
