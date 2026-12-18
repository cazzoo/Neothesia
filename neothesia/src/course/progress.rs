//! Lesson progress: stars, attempts, review schedule; unlocking rules.

use super::model::Course;
use super::schedule::{effective_due_day, is_due, next_review};
use crate::song_library::database::{Result, SqliteSongRepository};

#[derive(Debug, Clone, PartialEq)]
pub struct LessonProgress {
    pub course_id: String,
    pub lesson_id: String,
    pub best_stars: u8,
    pub best_accuracy: f32,
    pub attempts: u32,
    pub skipped: bool,
    /// Local calendar day of the last run (see `schedule::local_day`).
    pub last_day: i64,
    pub review_step: u8,
    pub due_day: i64,
}

impl LessonProgress {
    pub fn new(course_id: &str, lesson_id: &str) -> Self {
        Self {
            course_id: course_id.to_string(),
            lesson_id: lesson_id.to_string(),
            best_stars: 0,
            best_accuracy: 0.0,
            attempts: 0,
            skipped: false,
            last_day: 0,
            review_step: 0,
            due_day: 0,
        }
    }

    pub fn passed(&self) -> bool {
        self.best_stars >= 1
    }

    pub fn is_due(&self, today: i64) -> bool {
        self.passed() && is_due(effective_due_day(self, today), today)
    }

    /// Record a finished lesson run. A first pass schedules the first review for the next
    /// day; later runs of a passed lesson only move the schedule when `is_review` is set.
    pub fn record_run(&mut self, stars: u8, accuracy: f32, today: i64, is_review: bool) {
        let was_passed = self.passed();
        self.attempts += 1;
        self.last_day = today;
        if stars > self.best_stars {
            self.best_stars = stars;
        }
        if accuracy > self.best_accuracy {
            self.best_accuracy = accuracy;
        }
        if stars >= 1 && !was_passed {
            self.review_step = 0;
            self.due_day = today + 1;
        } else if was_passed && is_review {
            let (step, due) = next_review(self.review_step, stars, today);
            self.review_step = step;
            self.due_day = due;
        }
    }
}

/// The first lesson is always open; each later one opens when the lesson before it
/// has >= 1 star or was skipped.
pub fn is_unlocked(course: &Course, progress: &[LessonProgress], lesson_id: &str) -> bool {
    let mut previous: Option<&str> = None;
    for lesson in course.lessons() {
        if lesson.id == lesson_id {
            return match previous {
                None => true,
                Some(prev) => progress
                    .iter()
                    .any(|p| p.lesson_id == prev && p.course_id == course.id && (p.best_stars >= 1 || p.skipped)),
            };
        }
        previous = Some(&lesson.id);
    }
    false
}

impl SqliteSongRepository {
    pub fn lesson_progress(&self, course_id: &str) -> Result<Vec<LessonProgress>> {
        let conn = self.connection()?;
        let mut stmt = conn.prepare(
            "SELECT course_id, lesson_id, best_stars, best_accuracy, attempts, skipped,
                    last_day, review_step, due_day
             FROM lesson_progress WHERE course_id = ?1 ORDER BY lesson_id",
        )?;
        let rows = stmt.query_map([course_id], |row| {
            Ok(LessonProgress {
                course_id: row.get(0)?,
                lesson_id: row.get(1)?,
                best_stars: row.get::<_, i64>(2)?.clamp(0, 3) as u8,
                best_accuracy: row.get::<_, f64>(3)? as f32,
                attempts: row.get::<_, i64>(4)?.max(0) as u32,
                skipped: row.get::<_, i64>(5)? != 0,
                last_day: row.get(6)?,
                review_step: row.get::<_, i64>(7)?.clamp(0, 255) as u8,
                due_day: row.get(8)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn save_lesson_progress(&self, p: &LessonProgress) -> Result<()> {
        let conn = self.connection()?;
        conn.execute(
            "INSERT INTO lesson_progress
                (course_id, lesson_id, best_stars, best_accuracy, attempts, skipped,
                 last_day, review_step, due_day)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(course_id, lesson_id) DO UPDATE SET
                best_stars = excluded.best_stars,
                best_accuracy = excluded.best_accuracy,
                attempts = excluded.attempts,
                skipped = excluded.skipped,
                last_day = excluded.last_day,
                review_step = excluded.review_step,
                due_day = excluded.due_day",
            rusqlite::params![
                p.course_id,
                p.lesson_id,
                p.best_stars as i64,
                p.best_accuracy as f64,
                p.attempts as i64,
                p.skipped as i64,
                p.last_day,
                p.review_step as i64,
                p.due_day,
            ],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::model::{Hands, Lesson, NoteSource, Unit};

    fn lesson(id: &str) -> Lesson {
        Lesson {
            id: id.into(),
            title: id.into(),
            instruction: String::new(),
            source: NoteSource::Melody { right: "C4/4".into(), left: None },
            hands: Hands::Right,
            tags: vec![],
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
            units: vec![
                Unit { id: "u1".into(), title: "U1".into(), lessons: vec![lesson("a"), lesson("b")] },
                Unit { id: "u2".into(), title: "U2".into(), lessons: vec![lesson("c")] },
            ],
        }
    }

    #[test]
    fn unlock_by_star_or_skip() {
        let course = course();
        let mut progress = Vec::new();
        assert!(is_unlocked(&course, &progress, "a"));
        assert!(!is_unlocked(&course, &progress, "b"));
        assert!(!is_unlocked(&course, &progress, "missing"));

        let mut a = LessonProgress::new("c", "a");
        progress.push(a.clone());
        assert!(!is_unlocked(&course, &progress, "b"), "0 stars keeps b locked");

        a.best_stars = 1;
        progress[0] = a.clone();
        assert!(is_unlocked(&course, &progress, "b"));
        assert!(!is_unlocked(&course, &progress, "c"));

        // Skipping b opens c across the unit boundary.
        let mut b = LessonProgress::new("c", "b");
        b.skipped = true;
        progress.push(b);
        assert!(is_unlocked(&course, &progress, "c"));

        // Progress of another course does not count.
        let other = vec![LessonProgress { best_stars: 3, ..LessonProgress::new("other", "a") }];
        assert!(!is_unlocked(&course, &other, "b"));
    }

    #[test]
    fn record_run_schedules_reviews() {
        let mut p = LessonProgress::new("c", "a");
        p.record_run(0, 0.5, 10, false);
        assert_eq!((p.best_stars, p.attempts), (0, 1));
        p.record_run(3, 0.98, 10, false);
        assert_eq!((p.best_stars, p.review_step, p.due_day), (3, 0, 11));
        // A casual replay does not move the schedule.
        p.record_run(1, 0.82, 12, false);
        assert_eq!((p.best_stars, p.review_step, p.due_day, p.last_day), (3, 0, 11, 12));
        // A review run does.
        p.record_run(2, 0.92, 13, true);
        assert_eq!((p.review_step, p.due_day), (1, 16));
        p.record_run(0, 0.4, 16, true);
        assert_eq!((p.review_step, p.due_day, p.best_stars), (0, 17, 3));
        assert!(p.is_due(17));
        assert!(!p.is_due(16));
    }

    #[test]
    fn progress_db_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("lib.db")).unwrap();
        assert!(repo.lesson_progress("c").unwrap().is_empty());

        let mut p = LessonProgress::new("c", "a");
        p.record_run(2, 0.93, 20_000, false);
        repo.save_lesson_progress(&p).unwrap();
        repo.save_lesson_progress(&LessonProgress::new("other", "a")).unwrap();

        let loaded = repo.lesson_progress("c").unwrap();
        assert_eq!(loaded, vec![p.clone()]);

        // Saving again updates in place.
        p.skipped = true;
        p.record_run(3, 0.99, 20_001, true);
        repo.save_lesson_progress(&p).unwrap();
        assert_eq!(repo.lesson_progress("c").unwrap(), vec![p]);
        assert_eq!(repo.lesson_progress("other").unwrap().len(), 1);
    }

    #[test]
    fn migration_from_v3_adds_table_and_drops_unused_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE schema_version (version INTEGER PRIMARY KEY);
                 INSERT INTO schema_version VALUES (3);
                 CREATE TABLE songs (id INTEGER PRIMARY KEY, file_path TEXT);
                 CREATE TABLE learning_progress (path_id TEXT, stage_id TEXT);
                 CREATE TABLE skill_metrics (date INTEGER);",
            )
            .unwrap();
        }
        let repo = SqliteSongRepository::new(path.clone()).unwrap();
        repo.save_lesson_progress(&LessonProgress::new("c", "a")).unwrap();
        let conn = rusqlite::Connection::open(&path).unwrap();
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert!(tables.contains(&"lesson_progress".to_string()));
        assert!(!tables.contains(&"learning_progress".to_string()));
        assert!(!tables.contains(&"skill_metrics".to_string()));
        let version: i32 = conn
            .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, 7);
    }
}
