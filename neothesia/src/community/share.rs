//! Preparing and uploading songs and courses. No local path ever leaves the computer.

use super::client::{Client, ClientError};
use community_proto::api::{ApiErrorCode, ItemKind, ItemSummary, ShareMeta};
use community_proto::ids::song_id;
use course_model::model::{Course, NoteSource};
use std::path::{Path, PathBuf};

/// What the player chose to share from another page.
#[derive(Debug, Clone, PartialEq)]
pub enum ShareTarget {
    /// A song file in the library.
    Song(PathBuf),
    /// One of the player's own courses, by course id.
    Course(String),
}

/// Courses the player made themselves, with their file text. Downloaded community courses
/// are left out.
pub fn user_courses_in(dir: &Path) -> Vec<(Course, String)> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = read
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "ron"))
        .collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|p| {
            let text = std::fs::read_to_string(&p).ok()?;
            let course = course_model::parse_course(&text).ok()?;
            (!course.id.starts_with(super::local::LOCAL_ID_PREFIX)).then_some((course, text))
        })
        .collect()
}

pub fn user_courses() -> Vec<(Course, String)> {
    crate::course::loader::user_courses_dir().map(|d| user_courses_in(&d)).unwrap_or_default()
}

/// A course ready to upload: its songs (shared first) and its path-free RON text.
#[derive(Debug, Clone, PartialEq)]
pub struct CourseShare {
    /// Local file of each referenced song and its song id.
    pub songs: Vec<(PathBuf, String)>,
    pub ron: String,
}

/// What `run_share` uploads.
pub enum ShareItem {
    Song(Vec<u8>),
    Course(CourseShare),
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .chars()
        .take(80)
        .collect()
}

fn default_meta(title: String, subtitle: String) -> ShareMeta {
    ShareMeta { title, subtitle, difficulty: 3, tags: Vec::new(), rights_confirmed: false }
}

/// Read a song file for sharing; the title is prefilled from the file name and
/// `rights_confirmed` stays false until the player ticks the box.
pub fn prepare_song_share(path: &Path) -> Result<(Vec<u8>, ShareMeta), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read the file: {e}"))?;
    midly::Smf::parse(&bytes).map_err(|_| "this is not a valid MIDI file".to_string())?;
    Ok((bytes, default_meta(file_stem(path), String::new())))
}

/// Replace every `SongFile` source by the `CommunitySong` of the file's hash.
pub fn prepare_course_share(course: &Course, source_text: &str) -> Result<CourseShare, String> {
    let mut course = course.clone();
    let mut songs: Vec<(PathBuf, String)> = Vec::new();
    for lesson in course.units.iter_mut().flat_map(|u| u.lessons.iter_mut()) {
        if let NoteSource::SongFile { path, start_bar, end_bar } = &lesson.source {
            let bytes = std::fs::read(path)
                .map_err(|e| format!("lesson '{}': cannot read its song file: {e}", lesson.id))?;
            let id = song_id(&bytes);
            if !songs.iter().any(|(_, i)| *i == id) {
                songs.push((path.clone(), id.clone()));
            }
            lesson.source = NoteSource::CommunitySong {
                id,
                start_bar: *start_bar,
                end_bar: *end_bar,
            };
        }
    }
    let ron = if songs.is_empty() {
        source_text.to_string()
    } else {
        ron::ser::to_string_pretty(&course, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())?
    };
    course_model::parse_course(&ron)?;
    Ok(CourseShare { songs, ron })
}

/// Upload (called on the worker thread). A course's songs go first; a song that is already
/// on the server counts as shared.
pub fn run_share(
    client: &Client,
    item: ShareItem,
    meta: &ShareMeta,
) -> Result<ItemSummary, ClientError> {
    match item {
        ShareItem::Song(bytes) => client.share(ItemKind::Song, bytes, meta),
        ShareItem::Course(course) => {
            for (path, _) in &course.songs {
                let bytes = std::fs::read(path)
                    .map_err(|e| ClientError::BadResponse(format!("cannot read a song: {e}")))?;
                let song_meta = ShareMeta {
                    title: file_stem(path),
                    subtitle: String::new(),
                    difficulty: meta.difficulty,
                    tags: Vec::new(),
                    rights_confirmed: meta.rights_confirmed,
                };
                match client.share(ItemKind::Song, bytes, &song_meta) {
                    Ok(_) => {}
                    Err(ClientError::Api(e)) if e.code == ApiErrorCode::AlreadyShared => {}
                    Err(e) => return Err(e),
                }
            }
            client.share(ItemKind::Course, course.ron.into_bytes(), meta)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::community::testutil::*;
    use community_proto::auth::Identity;

    fn course_with_song_file(path: &Path) -> String {
        format!(
            r#"(id: "c1", title: "T", description: "d", units: [(id: "u", title: "U", lessons: [
                (id: "l1", title: "L", instruction: "i",
                 source: SongFile(path: {:?}, start_bar: 1, end_bar: 1),
                 hands: Both, tags: [], bpm: 90.0)])])"#,
            path.to_str().unwrap()
        )
    }

    #[test]
    fn course_share_rewrites_song_files() {
        let dir = tempfile::tempdir().unwrap();
        let mid = dir.path().join("My Tune.mid");
        let bytes = midi(60);
        std::fs::write(&mid, &bytes).unwrap();
        let text = course_with_song_file(&mid);
        let course: Course = ron::from_str(&text).unwrap();
        let share = prepare_course_share(&course, &text).unwrap();
        assert!(!share.ron.contains("SongFile"));
        assert!(!share.ron.contains(dir.path().to_str().unwrap()));
        assert!(share.ron.contains("CommunitySong"));
        assert!(share.ron.contains(&song_id(&bytes)));
        assert_eq!(share.songs, vec![(mid, song_id(&bytes))]);
    }

    #[test]
    fn course_without_song_files_is_shared_as_written() {
        let text = r#"(id: "c1", title: "T", description: "d", units: [(id: "u", title: "U", lessons: [
            (id: "l1", title: "L", instruction: "i", source: Scale(tonic: "C4", octaves: 1, hands: Both, value: 4),
             hands: Both, tags: [], bpm: 90.0)])])"#;
        let course: Course = ron::from_str(text).unwrap();
        let share = prepare_course_share(&course, text).unwrap();
        assert!(share.songs.is_empty());
        assert_eq!(share.ron, text);
    }

    #[test]
    fn user_courses_skip_downloaded_ones() {
        let dir = tempfile::tempdir().unwrap();
        let text = r#"(id: "c1", title: "T", description: "d", units: [(id: "u", title: "U", lessons: [
            (id: "l1", title: "L", instruction: "i", source: Scale(tonic: "C4", octaves: 1, hands: Both, value: 4),
             hands: Both, tags: [], bpm: 90.0)])])"#;
        std::fs::write(dir.path().join("mine.ron"), text).unwrap();
        crate::community::download::install_course_in(dir.path(), "bob", text).unwrap();
        std::fs::write(dir.path().join("broken.ron"), "nope").unwrap();
        let mine = user_courses_in(dir.path());
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].0.id, "c1");
    }

    #[test]
    fn song_share_prefills_title() {
        let dir = tempfile::tempdir().unwrap();
        let mid = dir.path().join("Moonlight Sonata.mid");
        std::fs::write(&mid, midi(62)).unwrap();
        let (bytes, meta) = prepare_song_share(&mid).unwrap();
        assert_eq!(bytes, midi(62));
        assert_eq!(meta.title, "Moonlight Sonata");
        assert!(!meta.rights_confirmed);
        let bad = dir.path().join("x.mid");
        std::fs::write(&bad, b"nope").unwrap();
        assert!(prepare_song_share(&bad).is_err());
    }

    #[test]
    fn share_without_rights_is_refused_by_server() {
        let srv = start_server(|_| {});
        let client = Client::new(srv.url.clone(), Some(Identity::generate()));
        client.create_account("alice").unwrap();
        match run_share(&client, ShareItem::Song(midi(60)), &share_meta("Tune", false)) {
            Err(ClientError::Api(e)) => assert_eq!(e.code, ApiErrorCode::RightsRequired),
            other => panic!("expected RightsRequired, got {other:?}"),
        }
        run_share(&client, ShareItem::Song(midi(60)), &share_meta("Tune", true)).unwrap();
    }

    #[test]
    fn course_share_uploads_songs_first_and_tolerates_already_shared() {
        let srv = start_server(|_| {});
        let client = Client::new(srv.url.clone(), Some(Identity::generate()));
        client.create_account("alice").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mid = dir.path().join("t.mid");
        std::fs::write(&mid, midi(65)).unwrap();
        // The song is already on the server.
        client.share(ItemKind::Song, midi(65), &share_meta("t", true)).unwrap();
        let text = course_with_song_file(&mid);
        let course: Course = ron::from_str(&text).unwrap();
        let share = prepare_course_share(&course, &text).unwrap();
        let item = run_share(&client, ShareItem::Course(share), &share_meta("Course", true)).unwrap();
        assert_eq!(item.id, "alice/c1");
    }
}
