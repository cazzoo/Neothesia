//! Course file discovery and loading. A broken file never stops the others loading.

use super::generate::lesson_notes;
use super::model::{Course, Hands, Lesson, NoteSource};
use super::smf::{Hand, LessonNote};
use std::path::{Path, PathBuf};

/// Places the bundled courses may live, best first.
fn bundled_courses_candidates(exe: Option<&Path>) -> Vec<PathBuf> {
    let mut out = vec![PathBuf::from("assets/courses")];
    if let Some(dir) = exe.and_then(|e| e.parent()) {
        // Windows and portable layouts: next to the executable.
        out.push(dir.join("courses"));
        out.push(dir.join("assets").join("courses"));
        // macOS bundle: <App>.app/Contents/MacOS/neothesia -> Contents/Resources
        if let Some(contents) = dir.parent() {
            out.push(contents.join("Resources").join("courses"));
            out.push(contents.join("Resources").join("assets").join("courses"));
            // Unix: <prefix>/bin/neothesia -> <prefix>/share/neothesia/courses
            out.push(contents.join("share").join("neothesia").join("courses"));
        }
    }
    out.push(PathBuf::from("/app/share/neothesia/courses"));
    // Dev builds run from anywhere inside the repo.
    out.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("assets").join("courses"));
    out
}

/// Directory holding the courses shipped with the game.
pub fn bundled_courses_dir() -> PathBuf {
    let exe = std::env::current_exe().ok();
    bundled_courses_candidates(exe.as_deref())
        .into_iter()
        .find(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("assets/courses"))
}

/// `<config dir>/neothesia/courses`, scanned for user-made courses.
pub fn user_courses_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("neothesia").join("courses"))
}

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

fn parse_course(text: &str) -> Result<Course, String> {
    let course: Course = ron::from_str(text).map_err(|e| e.to_string())?;
    course.validate()?;
    for lesson in course.lessons() {
        if matches!(lesson.source, NoteSource::SongFile { .. }) {
            continue;
        }
        let notes = lesson_notes(lesson).map_err(|e| format!("lesson '{}': {e}", lesson.id))?;
        check_notes(lesson, &notes)?;
    }
    Ok(course)
}

fn load_file(path: &Path) -> Result<Course, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse_course(&text)
}

/// Load every `*.ron` course in `dirs`. Broken files are skipped and logged.
pub fn load_courses(dirs: &[PathBuf]) -> Vec<Course> {
    let mut courses: Vec<Course> = Vec::new();
    for dir in dirs {
        let Ok(read) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = read
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "ron"))
            .collect();
        files.sort();
        for path in files {
            match load_file(&path) {
                Ok(course) => {
                    let clash = courses.iter().find_map(|c| {
                        course
                            .lessons()
                            .find(|l| c.lesson(&l.id).is_some())
                            .map(|l| l.id.clone())
                    });
                    if let Some(id) = clash {
                        log::error!(
                            "Skipping course file {}: lesson id '{id}' already used by another course",
                            path.display()
                        );
                    } else if courses.iter().any(|c| c.id == course.id) {
                        log::error!(
                            "Skipping course file {}: duplicate course id '{}'",
                            path.display(),
                            course.id
                        );
                    } else {
                        courses.push(course);
                    }
                }
                Err(e) => log::error!("Skipping course file {}: {e}", path.display()),
            }
        }
    }
    courses
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"#![enable(implicit_some)]
Course(
    id: "c1",
    title: "T",
    description: "D",
    units: [Unit(id: "u1", title: "U", lessons: [
        Lesson(id: "l1", title: "L", instruction: "Play", hands: Right, bpm: 60.0,
               source: Melody(right: "C4/4 D4/4"), tags: ["right_hand"]),
    ])],
)
"#;

    fn dir_with(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        dir
    }

    #[test]
    fn load_skips_broken_file() {
        let bad_token = VALID.replace("C4/4 D4/4", "H4/4").replace("c1", "c2");
        let unknown_field = VALID.replace("bpm: 60.0,", "bpm: 60.0, bogus: 1,").replace("c1", "c3");
        let missing_field = VALID.replace("bpm: 60.0,", "").replace("c1", "c4");
        let dir = dir_with(&[
            ("a_valid.ron", VALID),
            ("b_bad_token.ron", &bad_token),
            ("c_unknown.ron", &unknown_field),
            ("d_missing.ron", &missing_field),
            ("e_garbage.ron", "not ron at all ("),
            ("notes.txt", "ignored"),
        ]);
        let courses = load_courses(&[dir.path().to_path_buf(), PathBuf::from("/nonexistent")]);
        assert_eq!(courses.len(), 1);
        assert_eq!(courses[0].id, "c1");
    }

    #[test]
    fn duplicate_ids_invalid() {
        let lesson = |id: &str| {
            format!(
                r#"Lesson(id: "{id}", title: "L", instruction: "Play", hands: Right, bpm: 60.0,
                   source: Melody(right: "C4/4")),"#
            )
        };
        let course = |units: String| {
            format!(r#"Course(id: "c", title: "T", description: "D", units: [{units}])"#)
        };
        let unit = |id: &str, lessons: String| {
            format!(r#"Unit(id: "{id}", title: "U", lessons: [{lessons}]),"#)
        };

        let ok = course(unit("u1", lesson("l1")) + &unit("u2", lesson("l2")));
        assert!(parse_course(&ok).is_ok());

        let dup_lesson = course(unit("u1", lesson("l1") + &lesson("l1")));
        assert!(parse_course(&dup_lesson).unwrap_err().contains("duplicate lesson"));

        let dup_lesson_across = course(unit("u1", lesson("l1")) + &unit("u2", lesson("l1")));
        assert!(parse_course(&dup_lesson_across).unwrap_err().contains("duplicate lesson"));

        let dup_unit = course(unit("u1", lesson("l1")) + &unit("u1", lesson("l2")));
        assert!(parse_course(&dup_unit).unwrap_err().contains("duplicate unit"));

        // Same course id in two files: the second file is skipped.
        let dir = dir_with(&[("a.ron", VALID), ("b.ron", VALID)]);
        assert_eq!(load_courses(&[dir.path().to_path_buf()]).len(), 1);
    }

    #[test]
    fn rejects_lessons_without_notes() {
        let empty = VALID.replace("C4/4 D4/4", "r/4");
        assert!(parse_course(&empty).unwrap_err().contains("no notes"));
        // Right hand claimed, only the left hand has notes.
        let wrong_hand = VALID.replace(r#"Melody(right: "C4/4 D4/4")"#, r#"Melody(right: "r/4", left: "C3/4")"#);
        assert!(parse_course(&wrong_hand).unwrap_err().contains("declared hands"));
        // Both claimed, one hand missing.
        let both = VALID.replace("hands: Right", "hands: Both");
        assert!(parse_course(&both).unwrap_err().contains("declared hands"));
        assert!(parse_course(VALID).is_ok());
    }

    #[test]
    fn lesson_id_duplicated_across_courses_is_rejected() {
        let other = VALID.replace(r#"id: "c1""#, r#"id: "c9""#);
        let dir = dir_with(&[("a.ron", VALID), ("b.ron", &other)]);
        let courses = load_courses(&[dir.path().to_path_buf()]);
        assert_eq!(courses.len(), 1);
        assert_eq!(courses[0].id, "c1");
        let distinct = other.replace(r#"id: "l1""#, r#"id: "l9""#);
        let dir = dir_with(&[("a.ron", VALID), ("b.ron", &distinct)]);
        assert_eq!(load_courses(&[dir.path().to_path_buf()]).len(), 2);
    }

    #[test]
    fn bundled_candidates_cover_all_platforms() {
        let c = bundled_courses_candidates(Some(Path::new("/Apps/N.app/Contents/MacOS/neothesia")));
        assert!(c.contains(&PathBuf::from("/Apps/N.app/Contents/Resources/courses")));
        let c = bundled_courses_candidates(Some(Path::new("C:/Games/N/neothesia.exe")));
        assert!(c.contains(&PathBuf::from("C:/Games/N/courses")));
        let c = bundled_courses_candidates(Some(Path::new("/usr/bin/neothesia")));
        assert!(c.contains(&PathBuf::from("/usr/share/neothesia/courses")));
        assert!(bundled_courses_candidates(None).last().unwrap().ends_with("assets/courses"));
        // In the repo the dev fallback resolves.
        assert!(bundled_courses_dir().is_dir());
    }

    #[test]
    fn defaults_apply() {
        let course = parse_course(VALID).unwrap();
        let l = &course.units[0].lessons[0];
        assert_eq!(l.beats_per_bar, 4);
        assert!((l.goal - 0.8).abs() < 1e-6);
    }

    #[test]
    fn bundled_course_is_valid() {
        use crate::course::model::TECHNIQUE_TAGS;
        use crate::course::{lesson_song, lesson_notes, render_smf};
        use std::collections::HashSet;

        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../assets/courses");
        let courses = load_courses(&[dir]);
        let course = courses
            .iter()
            .find(|c| c.id == "piano_from_zero")
            .expect("Piano from zero course loads");

        assert_eq!(course.units.len(), 8);
        let mut ids = HashSet::new();
        for (i, unit) in course.units.iter().enumerate() {
            assert!(
                (4..=6).contains(&unit.lessons.len()),
                "unit {} has {} lessons",
                unit.id,
                unit.lessons.len()
            );
            assert!(ids.insert(unit.id.clone()), "duplicate id {}", unit.id);
            for l in &unit.lessons {
                assert!(ids.insert(l.id.clone()), "duplicate id {}", l.id);
                let notes = lesson_notes(l).unwrap_or_else(|e| panic!("{}: {e}", l.id));
                assert!(!notes.is_empty(), "{} has no notes", l.id);
                if l.id == "u6_l5" {
                    // Chord roots are below middle C; the top tones may just reach it.
                    assert!(notes.chunks(3).all(|c| c[0].pitch < 60), "u6_l5 sits low");
                    assert!(notes.iter().all(|n| n.pitch <= 62), "u6_l5 sits low");
                }
                assert!(!render_smf(&notes, l.bpm, l.beats_per_bar).is_empty());
                lesson_song(&l.id, &notes, l.bpm, l.beats_per_bar)
                    .unwrap_or_else(|e| panic!("{}: {e}", l.id));
                assert!(
                    !l.tags.is_empty() && l.tags.iter().all(|t| TECHNIQUE_TAGS.contains(&t.as_str())),
                    "{} tags {:?}",
                    l.id,
                    l.tags
                );
                assert!((50.0..=110.0).contains(&l.bpm), "{} bpm {}", l.id, l.bpm);
                assert!(!l.instruction.trim().is_empty() && !l.title.trim().is_empty());
                if i == 5 {
                    assert!(l.tags.iter().any(|t| t == "chord"), "{} needs chord tag", l.id);
                }
            }
        }
        // Unit 1 starts slow, unit 8 reaches the 90-100 range.
        assert!(course.units[0].lessons.iter().all(|l| l.bpm <= 62.0));
        assert!(course.units[7].lessons.iter().any(|l| l.bpm >= 90.0));
    }
}
