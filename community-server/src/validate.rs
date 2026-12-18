//! Upload validation: metadata, MIDI and course files.

use crate::config::Limits;
use crate::error::{ApiFail, ApiResult};
use community_proto::api::{ApiErrorCode, ItemKind, ShareMeta};
use course_model::model::{Course, NoteSource};

fn invalid(msg: impl Into<String>) -> ApiFail {
    ApiFail::new(ApiErrorCode::InvalidFile, msg)
}

/// Longest course description (the subtitle of a course).
pub const MAX_COURSE_SUBTITLE: usize = 200;

pub fn check_meta(meta: &ShareMeta, kind: ItemKind, l: &Limits) -> ApiResult<()> {
    if meta.title.trim().is_empty() || meta.title.chars().count() > l.max_title_chars {
        return Err(invalid(format!("title must be 1-{} characters", l.max_title_chars)));
    }
    let max_sub = match kind {
        ItemKind::Song => l.max_title_chars,
        ItemKind::Course => MAX_COURSE_SUBTITLE,
    };
    if meta.subtitle.chars().count() > max_sub {
        return Err(invalid(format!("description is longer than {max_sub} characters")));
    }
    if !(1..=5).contains(&meta.difficulty) {
        return Err(invalid("difficulty must be 1-5"));
    }
    if meta.tags.len() > l.max_tags
        || meta.tags.iter().any(|t| t.trim().is_empty() || t.chars().count() > l.max_tag_chars)
    {
        return Err(invalid(format!(
            "at most {} tags of at most {} characters",
            l.max_tags, l.max_tag_chars
        )));
    }
    Ok(())
}

pub fn check_midi(bytes: &[u8], l: &Limits) -> ApiResult<()> {
    if bytes.len() > l.max_midi_bytes {
        return Err(ApiFail::new(ApiErrorCode::TooLarge, "MIDI file is too large"));
    }
    midi_file::MidiFile::from_bytes("upload", bytes)
        .map(|_| ())
        .map_err(|e| invalid(format!("not a readable MIDI file: {e}")))
}

/// A parsed course plus the community songs it references.
pub struct CourseFile {
    pub course: Course,
    pub song_ids: Vec<String>,
}

pub fn check_course(bytes: &[u8], l: &Limits) -> ApiResult<CourseFile> {
    if bytes.len() > l.max_course_bytes {
        return Err(ApiFail::new(ApiErrorCode::TooLarge, "course file is too large"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("course is not UTF-8 text"))?;
    let course = course_model::parse_course(text).map_err(|e| invalid(format!("invalid course: {e}")))?;
    let ok_id = !course.id.is_empty()
        && course.id.len() <= 64
        && course.id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if !ok_id {
        return Err(invalid("course id must be 1-64 characters of letters, digits, _ - or ."));
    }
    let mut song_ids: Vec<String> = Vec::new();
    for lesson in course.lessons() {
        match &lesson.source {
            NoteSource::SongFile { .. } => {
                return Err(invalid("courses may not use local song files"));
            }
            NoteSource::CommunitySong { id, .. } if !song_ids.contains(id) => {
                song_ids.push(id.clone());
            }
            _ => {}
        }
    }
    Ok(CourseFile { course, song_ids })
}
