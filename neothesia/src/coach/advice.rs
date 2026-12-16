//! Glue between recorded runs and the screens: advice for one song, the weak techniques
//! of the player, and the progress trend of a song's last weak section.

use crate::coach::analysis::{
    section_trend, suggest_lessons, weak_sections, weak_tags, WeakSection, WeakTag,
};
use crate::coach::bars::BarMap;
use crate::coach::recorder::RunRecord;
use crate::coach::tags::tag_notes;
use crate::course::{Course, LessonProgress};
use crate::song_library::SongLibraryDatabase;
use std::collections::HashMap;
use std::path::Path;

/// Sections shown on the coach panel, and techniques with their suggested lessons.
pub const PANEL_SECTIONS: usize = 3;
pub const PANEL_TECHNIQUES: usize = 2;

#[derive(Debug, Clone)]
pub struct TechniqueAdvice {
    pub tag: WeakTag,
    /// (course id, lesson id) to open.
    pub lesson: Option<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct Advice {
    pub sections: Vec<WeakSection>,
    pub techniques: Vec<TechniqueAdvice>,
}

impl Advice {
    pub fn is_empty(&self) -> bool {
        self.sections.is_empty() && self.techniques.is_empty()
    }
}

/// Tags of each note of `run`; bars come from `own_bars` when the run is of that song,
/// else from the song file the run was recorded on, else the 4/4 120 BPM default.
fn run_tags(
    run: &RunRecord,
    own_key: Option<&str>,
    own_bars: Option<&BarMap>,
    cache: &mut HashMap<String, BarMap>,
) -> Vec<Vec<&'static str>> {
    let input: Vec<_> = run.notes.iter().map(|n| (n.time_s, n.pitch, n.hand)).collect();
    let bars = match (own_key, own_bars) {
        (Some(k), Some(b)) if k == run.song_key => b.clone(),
        _ => cache
            .entry(run.song_key.clone())
            .or_insert_with(|| {
                if run.song_key.starts_with("lesson:") {
                    return BarMap::new(480, &[], &[]);
                }
                midi_file::MidiFile::new(Path::new(&run.song_key))
                    .map(|f| BarMap::from_file(&f))
                    .unwrap_or_else(|_| BarMap::new(480, &[], &[]))
            })
            .clone(),
    };
    tag_notes(&input, &bars)
}

/// The player's weak techniques over their newest timed runs of all songs.
pub fn player_weak_tags(
    db: &SongLibraryDatabase,
    own: Option<(&str, &BarMap)>,
) -> Vec<WeakTag> {
    let runs = match db.recent_timed_runs_all(10) {
        Ok(r) => r,
        Err(e) => {
            log::warn!("Could not read runs: {e}");
            return Vec::new();
        }
    };
    let cache = std::cell::RefCell::new(HashMap::new());
    weak_tags(&runs, |run| {
        run_tags(run, own.map(|o| o.0), own.map(|o| o.1), &mut cache.borrow_mut())
    })
}

/// Names of the weak techniques, weakest first, for Today's practice.
pub fn weak_tag_names(db: &SongLibraryDatabase) -> Vec<String> {
    player_weak_tags(db, None).into_iter().map(|t| t.tag.to_string()).collect()
}

/// Weak passages of the song with key `song_key` (its path), newest runs first.
pub fn song_sections(db: &SongLibraryDatabase, song_key: &str, bars: &BarMap) -> Vec<WeakSection> {
    match db.recent_runs(song_key, 20) {
        Ok(runs) => weak_sections(&runs, bars),
        Err(e) => {
            log::warn!("Could not read runs: {e}");
            Vec::new()
        }
    }
}

/// Everything the coach panel shows after a song.
pub fn song_advice(
    db: &SongLibraryDatabase,
    song_key: &str,
    bars: &BarMap,
    courses: &[Course],
) -> Advice {
    let mut sections = song_sections(db, song_key, bars);
    sections.truncate(PANEL_SECTIONS);
    let progress: Vec<LessonProgress> = courses
        .iter()
        .flat_map(|c| db.lesson_progress(&c.id).unwrap_or_default())
        .collect();
    let techniques = player_weak_tags(db, Some((song_key, bars)))
        .into_iter()
        .take(PANEL_TECHNIQUES)
        .map(|tag| {
            let lesson = suggest_lessons(courses, &progress, tag.tag, 1).into_iter().next();
            TechniqueAdvice { tag, lesson }
        })
        .collect();
    Advice { sections, techniques }
}

/// Error rates of the song's main (highest error rate) weak section, one per run, oldest first. `None` until
/// the song has a weak section.
pub fn progress_trend(
    db: &SongLibraryDatabase,
    song_key: &str,
    bars: &BarMap,
) -> Option<((u32, u32), Vec<f32>)> {
    let runs = db.recent_runs(song_key, 20).ok()?;
    let section = weak_sections(&runs, bars).into_iter().next()?;
    let range = (section.first_bar, section.last_bar);
    Some((range, section_trend(&runs, bars, range)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_advice_has_no_panel() {
        assert!(Advice::default().is_empty());
        let a = Advice { sections: Vec::new(), techniques: Vec::new() };
        assert!(a.is_empty());
    }
}
