//! Installing downloaded songs and courses into the player's folders.

use community_proto::ids::{local_course_prefix, song_id, validate_course_id, validate_nickname};
use std::path::{Path, PathBuf};

/// `<config dir>/neothesia`.
pub fn base_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("neothesia"))
}

pub fn songs_dir_in(base: &Path) -> PathBuf {
    base.join("community").join("songs")
}

/// Where the game looks for the player's own courses.
pub fn courses_dir_in(base: &Path) -> PathBuf {
    base.join("courses")
}

/// `<config dir>/neothesia/community/songs`.
pub fn community_songs_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| base_dir().map(|b| songs_dir_in(&b))).clone()
}

pub fn install_song_in(dir: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(format!("{}.mid", song_id(bytes)));
    if !path.is_file() {
        std::fs::write(&path, bytes)?;
    }
    Ok(path)
}

/// Re-id a downloaded course so it can never clash with the player's own.
pub fn localize_course(nick: &str, ron_text: &str) -> Result<(String, String), String> {
    let nick = validate_nickname(nick).map_err(|_| "bad uploader name".to_string())?;
    let mut course = course_model::parse_course(ron_text)?;
    let original = course.id.clone();
    // The server is untrusted: the id ends up in a file name.
    if !validate_course_id(&original) {
        return Err("bad course id".into());
    }
    let prefix = local_course_prefix(&nick, &original);
    course.id = prefix.clone();
    for unit in &mut course.units {
        unit.id = format!("{prefix}.{}", unit.id);
        for lesson in &mut unit.lessons {
            lesson.id = format!("{prefix}.{}", lesson.id);
        }
    }
    let text = ron::ser::to_string_pretty(&course, ron::ser::PrettyConfig::default())
        .map_err(|e| e.to_string())?;
    // `@` is in neither part, so two different (nick, id) pairs never share a file name.
    Ok((format!("{nick}@{original}.ron"), text))
}

pub fn install_course_in(dir: &Path, nick: &str, ron_text: &str) -> Result<PathBuf, String> {
    let (name, text) = localize_course(nick, ron_text)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(name);
    if path.parent() != Some(dir) {
        return Err("bad course file name".into());
    }
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Song ids a course file refers to.
pub fn course_song_ids(ron_text: &str) -> Result<Vec<String>, String> {
    let course = course_model::parse_course(ron_text)?;
    let mut ids: Vec<String> = course
        .lessons()
        .filter_map(|l| match &l.source {
            course_model::model::NoteSource::CommunitySong { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::loader::load_courses;

    const COURSE: &str = r#"#![enable(implicit_some)]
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

    #[test]
    fn reinstall_same_song_is_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let a = install_song_in(dir.path(), b"MThd-fake").unwrap();
        let b = install_song_in(dir.path(), b"MThd-fake").unwrap();
        assert_eq!(a, b);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(a.file_name().unwrap().to_str().unwrap(), format!("{}.mid", song_id(b"MThd-fake")));
    }

    #[test]
    fn downloaded_course_ids_do_not_clash() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("mine.ron"), COURSE).unwrap();
        install_course_in(dir.path(), "Bob", COURSE).unwrap();
        let courses = load_courses(&[dir.path().to_path_buf()]);
        assert_eq!(courses.len(), 2, "both load");
        let ids: Vec<&str> = courses.iter().map(|c| c.id.as_str()).collect();
        assert!(ids.contains(&"c1") && ids.contains(&"community.bob.c1"));
        let theirs = courses.iter().find(|c| c.id == "community.bob.c1").unwrap();
        assert_eq!(theirs.units[0].id, "community.bob.c1.u1");
        assert_eq!(theirs.units[0].lessons[0].id, "community.bob.c1.l1");
        assert!(dir.path().join("bob@c1.ron").is_file());
    }

    #[test]
    fn hostile_course_ids_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["../../settings", "x/../y", "x\\..\\y", "..", ".", ".hid", "a b"] {
            let text = COURSE.replacen("id: \"c1\"", &format!("id: \"{bad}\""), 1);
            assert!(install_course_in(dir.path(), "bob", &text).is_err(), "{bad}");
        }
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn colliding_looking_pairs_get_distinct_files() {
        let a = localize_course("abc", &COURSE.replacen("\"c1\"", "\"x__y\"", 1)).unwrap().0;
        let b = localize_course("abc__x", &COURSE.replacen("\"c1\"", "\"y\"", 1)).unwrap().0;
        assert_ne!(a, b);
    }

    #[test]
    fn bad_course_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        assert!(install_course_in(dir.path(), "bob", "nonsense").is_err());
        assert!(install_course_in(dir.path(), "../x", COURSE).is_err());
    }
}
