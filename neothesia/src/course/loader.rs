//! Course file discovery and loading. A broken file never stops the others loading.

use super::generate::lesson_notes;
use super::model::{Course, NoteSource};
use std::path::{Path, PathBuf};

/// Directory holding the courses shipped with the game.
pub fn bundled_courses_dir() -> PathBuf {
    let relative = PathBuf::from("assets/courses");
    if relative.is_dir() {
        return relative;
    }
    #[cfg(all(target_family = "unix", not(target_os = "macos")))]
    {
        // <prefix>/bin/neothesia -> <prefix>/share/neothesia/courses
        if let Some(path) = std::env::current_exe().ok().and_then(|exe| {
            exe.parent()
                .and_then(|p| p.parent())
                .map(|pfx| pfx.join("share").join("neothesia").join("courses"))
        }) && path.is_dir()
        {
            return path;
        }
        let flatpak = PathBuf::from("/app/share/neothesia/courses");
        if flatpak.is_dir() {
            return flatpak;
        }
    }
    relative
}

/// `<config dir>/neothesia/courses`, scanned for user-made courses.
pub fn user_courses_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("neothesia").join("courses"))
}

fn parse_course(text: &str) -> Result<Course, String> {
    let course: Course = ron::from_str(text).map_err(|e| e.to_string())?;
    course.validate()?;
    for lesson in course.lessons() {
        if matches!(lesson.source, NoteSource::SongFile { .. }) {
            continue;
        }
        lesson_notes(lesson).map_err(|e| format!("lesson '{}': {e}", lesson.id))?;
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
                    if courses.iter().any(|c| c.id == course.id) {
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
