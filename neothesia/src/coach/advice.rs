//! Glue between recorded runs and the screens: advice for one song, the weak techniques
//! of the player, and the progress trend of a song's last weak section.

use crate::coach::analysis::{
    section_trend, suggest_lessons, weak_sections_with, weak_tags, NoteTags, WeakSection, WeakTag,
};
use crate::coach::bars::{lesson_bar_map, BarMap};
use crate::coach::recorder::{RunRecord, LESSON_PREFIX};
use crate::course::smf::Hand;
use crate::coach::tags::tag_notes;
use crate::course::{Course, LessonProgress};
use crate::song_library::SongLibraryDatabase;
use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;

/// Sections shown on the coach panel, and techniques with their suggested lessons.
pub const PANEL_SECTIONS: usize = 3;
pub const PANEL_TECHNIQUES: usize = 2;

#[derive(Debug, Clone)]
pub struct TechniqueAdvice {
    pub tag: WeakTag,
    /// Up to `SUGGESTIONS_PER_TAG` (course id, lesson id) to open, best first.
    pub lessons: Vec<(String, String)>,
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

/// Suggested lessons per weak technique (the spec's "up to 3").
pub const SUGGESTIONS_PER_TAG: usize = 3;

/// Computes the technique tags of runs once and shares them: runs over the same notes
/// (every run of one song) are tagged a single time. Lesson runs use the lesson's own
/// tempo and meter, song runs the bars of their MIDI file.
struct Tagger<'a> {
    own: Option<(&'a str, &'a BarMap)>,
    courses: &'a [Course],
    bars: RefCell<HashMap<String, Rc<BarMap>>>,
    tags: RefCell<HashMap<(String, u64), NoteTags>>,
}

impl<'a> Tagger<'a> {
    fn new(own: Option<(&'a str, &'a BarMap)>, courses: &'a [Course]) -> Self {
        Self { own, courses, bars: RefCell::default(), tags: RefCell::default() }
    }

    fn bars_for(&self, key: &str) -> Rc<BarMap> {
        if let Some((k, b)) = self.own {
            if k == key {
                return Rc::new(b.clone());
            }
        }
        self.bars
            .borrow_mut()
            .entry(key.to_string())
            .or_insert_with(|| Rc::new(self.load_bars(key)))
            .clone()
    }

    fn load_bars(&self, key: &str) -> BarMap {
        if let Some(rest) = key.strip_prefix(LESSON_PREFIX) {
            let lesson = rest.split_once('/').and_then(|(c, l)| {
                self.courses.iter().find(|x| x.id == c)?.lesson(l)
            });
            return match lesson {
                Some(l) => lesson_bar_map(l.bpm, l.beats_per_bar),
                None => BarMap::new(480, &[], &[]),
            };
        }
        midi_file::MidiFile::new(Path::new(key))
            .map(|f| BarMap::from_file(&f))
            .unwrap_or_else(|_| BarMap::new(480, &[], &[]))
    }

    fn tags(&self, run: &RunRecord) -> NoteTags {
        let mut h = DefaultHasher::new();
        for n in &run.notes {
            (n.time_s.to_bits(), n.pitch, matches!(n.hand, Hand::Left)).hash(&mut h);
        }
        let id = (run.song_key.clone(), h.finish());
        if let Some(t) = self.tags.borrow().get(&id) {
            return t.clone();
        }
        let input: Vec<_> = run.notes.iter().map(|n| (n.time_s, n.pitch, n.hand)).collect();
        let tags: NoteTags = tag_notes(&input, &self.bars_for(&run.song_key)).into();
        self.tags.borrow_mut().insert(id, tags.clone());
        tags
    }
}

fn weak_tags_of(db: &SongLibraryDatabase, tagger: &Tagger) -> Vec<WeakTag> {
    let runs = match db.recent_timed_runs_all(10) {
        Ok(r) => r,
        Err(e) => {
            log::warn!("Could not read runs: {e}");
            return Vec::new();
        }
    };
    weak_tags(&runs, |run| tagger.tags(run))
}

fn sections_of(runs: &[RunRecord], bars: &BarMap, tagger: &Tagger) -> Vec<WeakSection> {
    weak_sections_with(runs, bars, |run| tagger.tags(run))
}

/// The player's weak techniques over their newest timed runs of all songs. `courses` give
/// lesson runs their own tempo and meter.
pub fn player_weak_tags(
    db: &SongLibraryDatabase,
    own: Option<(&str, &BarMap)>,
    courses: &[Course],
) -> Vec<WeakTag> {
    weak_tags_of(db, &Tagger::new(own, courses))
}

/// Names of the weak techniques, weakest first, for Today's practice.
pub fn weak_tag_names(db: &SongLibraryDatabase, courses: &[Course]) -> Vec<String> {
    player_weak_tags(db, None, courses).into_iter().map(|t| t.tag.to_string()).collect()
}

/// Weak passages of the song with key `song_key` (its path), newest runs first.
pub fn song_sections(db: &SongLibraryDatabase, song_key: &str, bars: &BarMap) -> Vec<WeakSection> {
    match db.recent_runs(song_key, SECTION_RUNS_LOADED) {
        Ok(runs) => sections_of(&runs, bars, &Tagger::new(Some((song_key, bars)), &[])),
        Err(e) => {
            log::warn!("Could not read runs: {e}");
            Vec::new()
        }
    }
}

/// Runs of the song loaded for its weak sections: the newest few are enough.
const SECTION_RUNS_LOADED: usize = 8;

/// Everything the coach panel shows after a song. Run once when the score screen opens:
/// runs are read once and each distinct note list is tagged once.
pub fn song_advice(
    db: &SongLibraryDatabase,
    song_key: &str,
    bars: &BarMap,
    courses: &[Course],
) -> Advice {
    let tagger = Tagger::new(Some((song_key, bars)), courses);
    let mut sections = match db.recent_runs(song_key, SECTION_RUNS_LOADED) {
        Ok(runs) => sections_of(&runs, bars, &tagger),
        Err(e) => {
            log::warn!("Could not read runs: {e}");
            Vec::new()
        }
    };
    sections.truncate(PANEL_SECTIONS);
    let progress: Vec<LessonProgress> = courses
        .iter()
        .flat_map(|c| db.lesson_progress(&c.id).unwrap_or_default())
        .collect();
    let techniques = weak_tags_of(db, &tagger)
        .into_iter()
        .take(PANEL_TECHNIQUES)
        .map(|tag| {
            let lessons = suggest_lessons(courses, &progress, tag.tag, SUGGESTIONS_PER_TAG);
            TechniqueAdvice { tag, lessons }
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
    let tagger = Tagger::new(Some((song_key, bars)), &[]);
    let section = sections_of(&runs, bars, &tagger).into_iter().next()?;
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
