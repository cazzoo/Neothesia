//! Course model, note generators and validation, shared by the game and the community server.

pub mod bars;
pub mod generate;
pub mod model;
pub mod notation;
pub mod smf;

use generate::lesson_notes;
use model::{Course, Hands, Lesson, NoteSource};
use smf::{Hand, LessonNote};

/// A lesson must have notes, and notes for every hand it declares.
fn check_notes(lesson: &Lesson, notes: &[LessonNote]) -> Result<(), String> {
    if notes.is_empty() {
        return Err(format!("lesson '{}' has no notes", lesson.id));
    }
    let has = |h: Hand| notes.iter().any(|n| n.hand == h);
    let (need_right, need_left) = match lesson.hands {
        Hands::Right => (true, false),
        Hands::Left => (false, true),
        Hands::Both => (true, true),
    };
    if (need_right && !has(Hand::Right)) || (need_left && !has(Hand::Left)) {
        return Err(format!(
            "lesson '{}' has no notes for its declared hands",
            lesson.id
        ));
    }
    Ok(())
}

pub fn parse_course(text: &str) -> Result<Course, String> {
    let course: Course = ron::from_str(text).map_err(|e| e.to_string())?;
    course.validate()?;
    for lesson in course.lessons() {
        if matches!(
            lesson.source,
            NoteSource::SongFile { .. } | NoteSource::CommunitySong { .. }
        ) {
            continue;
        }
        let notes = lesson_notes(lesson).map_err(|e| format!("lesson '{}': {e}", lesson.id))?;
        check_notes(lesson, &notes)?;
    }
    Ok(course)
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_course_accepts_community_song_without_file() {
        let text = r#"(
            id: "c", title: "C", description: "d",
            units: [(id: "u", title: "U", lessons: [(
                id: "c.l1", title: "L", instruction: "i",
                source: CommunitySong(id: "abc", start_bar: 1, end_bar: 2),
                hands: Both, tags: [], bpm: 90.0,
            )])],
        )"#;
        let course = parse_course(text).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(course.lessons().count(), 1);
    }
}
