//! Courses screens, lesson player and Today's practice.

pub mod course_page;
pub mod lesson_scene;

use crate::course::{Course, Hands, Ladder, Lesson};
use midi_file::MidiNote;

pub use course_page::{CoursesScene, PracticeScene};
pub use lesson_scene::LessonScene;

/// Render a lesson's notes; community songs resolve to the files that were downloaded.
pub fn lesson_notes(lesson: &Lesson) -> Result<Vec<crate::course::LessonNote>, String> {
    crate::course::lesson_notes_with(lesson, &crate::community::local::song_path)
}

/// A hit counts when it lands this close (real seconds) to the expected note.
/// Same as the "Okay" timing window used for songs at normal speed.
pub const HIT_WINDOW_SECS: f32 = 0.2;

pub use crate::coach::recorder::hit_window_song_secs;

fn track_active(active: Hands, rh_track: usize, lh_track: usize, track_id: usize) -> bool {
    match active {
        Hands::Right => track_id == rh_track,
        Hands::Left => track_id == lh_track,
        Hands::Both => track_id == rh_track || track_id == lh_track,
    }
}

/// The notes the player is expected to play in a rung: only the active hand's track.
pub fn scored_notes(
    all: &[MidiNote],
    active: Hands,
    rh_track: usize,
    lh_track: usize,
) -> Vec<&MidiNote> {
    all.iter()
        .filter(|n| track_active(active, rh_track, lh_track, n.track_id))
        .collect()
}

/// Fraction of `expected` notes matched by a press of the same pitch within the timing
/// window. Each press matches at most one note. Presses that match nothing (the other
/// hand's notes, wrong notes) are ignored. No expected notes counts as fully played.
pub fn rung_accuracy(expected: &[&MidiNote], hits: &[(u8, f32)], speed: f32) -> f32 {
    let window = hit_window_song_secs(speed);
    if expected.is_empty() {
        return 1.0;
    }
    let mut used = vec![false; hits.len()];
    let mut matched = 0usize;
    for note in expected {
        let start = note.start.as_secs_f32();
        let best = hits
            .iter()
            .enumerate()
            .filter(|(i, (pitch, t))| {
                !used[*i] && *pitch == note.note && (t - start).abs() <= window
            })
            .min_by(|(_, (_, a)), (_, (_, b))| (a - start).abs().total_cmp(&(b - start).abs()))
            .map(|(i, _)| i);
        if let Some(i) = best {
            used[i] = true;
            matched += 1;
        }
    }
    matched as f32 / expected.len() as f32
}

/// Shown on chord lessons when the microphone is the only enabled input.
pub fn chord_warning(lesson: &Lesson, mic_only: bool) -> Option<&'static str> {
    if mic_only && lesson.tags.iter().any(|t| t == "chord") {
        Some("Chords need a keyboard \u{2014} skip or play anyway")
    } else {
        None
    }
}

/// True when at least one input is enabled and every enabled one is the microphone.
pub fn is_mic_only(devices: &[(devices::DeviceInfo, devices::DeviceSettings, bool)]) -> bool {
    let mut enabled = devices.iter().filter(|(_, s, _)| s.enabled).peekable();
    enabled.peek().is_some() && enabled.all(|(i, _, _)| i.id.0 == devices::MIC_ID)
}

/// Track ids of the right hand (channel 0) and left hand (channel 1) in a lesson song.
/// A hand without notes gets an id nothing matches.
pub fn lesson_tracks(song: &crate::Song) -> (usize, usize) {
    let find = |channel: u8| {
        song.file
            .tracks
            .iter()
            .find(|t| t.notes.iter().any(|n| n.channel == channel))
            .map(|t| t.track_id)
            .unwrap_or(usize::MAX)
    };
    (find(0), find(1))
}

/// What the playing scene needs to run one rung of a lesson.
#[derive(Debug, Clone)]
pub struct LessonPlay {
    pub active: Hands,
    pub rh_track: usize,
    pub lh_track: usize,
    pub learn_mode: bool,
    /// Fraction of the lesson's target tempo.
    pub speed: f32,
    /// "Rung 3/6 · 70 % speed · Right hand"
    pub label: String,
    /// Run-recording key: "lesson:<course>/<lesson>", or "drill:<song path>" for a drill.
    pub song_key: String,
    /// Song seconds the lesson's time 0 sits at in the recorded song (0 outside drills).
    pub time_offset: f32,
}

impl LessonPlay {
    /// A drill on a song passage (recorded under its own "drill:<song>" key).
    pub fn is_drill(&self) -> bool {
        self.song_key.starts_with(crate::coach::recorder::DRILL_PREFIX)
    }

    pub fn is_scored(&self, note: &MidiNote) -> bool {
        track_active(self.active, self.rh_track, self.lh_track, note.track_id)
    }
}

/// Is `track_id` the active hand's track in this rung?
pub fn scored_track(play: &LessonPlay, track_id: usize) -> bool {
    track_active(play.active, play.rh_track, play.lh_track, track_id)
}

pub fn hand_name(h: Hands) -> &'static str {
    match h {
        Hands::Right => "Right hand",
        Hands::Left => "Left hand",
        Hands::Both => "Both hands",
    }
}

/// Lesson flow state that outlives the individual scenes.
pub struct LessonSession {
    pub course: Course,
    pub lesson_id: String,
    pub ladder: Ladder,
    /// This run is a spaced review of an already-passed lesson.
    pub is_review: bool,
    /// A failed target-speed attempt of this review already counted as a 0-star review.
    pub review_penalized: bool,
    /// Drill on a passage of a song: no stars or progress are saved.
    pub drill: Option<DrillInfo>,
    /// Rungs passed so far (for the "Rung n/m" indicator).
    pub passed_rungs: usize,
    /// Accuracy of the latest rung, for cards.
    pub last_accuracy: f32,
}

/// Where a drill's runs are recorded.
#[derive(Debug, Clone)]
pub struct DrillInfo {
    pub song_path: std::path::PathBuf,
    /// Start of the passage in the song, in seconds.
    pub offset_secs: f32,
}

impl LessonSession {
    pub fn lesson(&self) -> Option<&Lesson> {
        self.course.lesson(&self.lesson_id)
    }
}

/// Today's local calendar day number.
pub fn today() -> i64 {
    use chrono::Offset;
    let now = chrono::Local::now();
    crate::course::local_day(now.timestamp(), now.offset().fix().local_minus_utc())
}

/// Bundled plus user course folders.
pub fn load_all_courses() -> Vec<Course> {
    let mut dirs = vec![crate::course::bundled_courses_dir()];
    if let Some(d) = crate::course::loader::user_courses_dir() {
        dirs.push(d);
    }
    crate::course::load_courses(&dirs)
}

// ---- small immediate-mode UI helpers shared by the course screens ----

pub(crate) mod ui {
    use crate::scene::ply_fonts;
    use crate::gfx::prelude::*;
    use neothesia_core::design::colors;

    /// Height of the shared header; page content starts below it.
    pub const HEADER_H: f32 = 64.0;
    /// Added to the content's y positions so it sits below the header.
    pub const BELOW_HEADER: f32 = 48.0;

    /// Mouse position and a click that is not on the header.
    pub fn content_input() -> (f32, f32, bool) {
        let (mx, my) = crate::virtual_resolution::vmouse();
        (mx, my, is_mouse_button_pressed(MouseButton::Left) && my > HEADER_H)
    }

    pub fn rgb(c: (u8, u8, u8)) -> Color {
        let (r, g, b) = colors::to_normalized(c);
        Color::new(r, g, b, 1.0)
    }

    pub fn hit(mx: f32, my: f32, x: f32, y: f32, w: f32, h: f32) -> bool {
        mx >= x && mx <= x + w && my >= y && my <= y + h
    }

    /// Filled button with centred label. Returns true when clicked this frame.
    pub fn button(
        label: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        primary: bool,
        (mx, my, pressed): (f32, f32, bool),
    ) -> bool {
        let hovered = hit(mx, my, x, y, w, h);
        let fill = if primary {
            rgb(if hovered { colors::PRIMARY } else { colors::SECONDARY_CONTAINER })
        } else {
            rgb(if hovered { colors::SURFACE_CONTAINER_HIGHEST } else { colors::SURFACE_CONTAINER_HIGH })
        };
        draw_rectangle(x, y, w, h, fill);
        ply_fonts::draw_body_centered(label, x + w / 2.0, y + h / 2.0 + 6.0, 18.0, rgb(colors::ON_SURFACE));
        hovered && pressed
    }

    pub fn stars_text(n: u8) -> String {
        (0..3).map(|i| if i < n { '\u{2605}' } else { '\u{2606}' }).collect()
    }

    pub fn title(text: &str, x: f32, y: f32) {
        ply_fonts::draw_headline(text, x, y, 32.0, rgb(colors::ON_SURFACE));
    }

    pub fn body(text: &str, x: f32, y: f32, size: f32) {
        ply_fonts::draw_body(text, x, y, size, rgb(colors::ON_SURFACE_VARIANT));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::course::{Hands, Lesson, NoteSource};
    use std::time::Duration;

    fn note(pitch: u8, start: f32, track: usize) -> MidiNote {
        MidiNote {
            start: Duration::from_secs_f32(start),
            end: Duration::from_secs_f32(start + 0.4),
            duration: Duration::from_secs_f32(0.4),
            note: pitch,
            velocity: 80,
            channel: track as u8,
            track_id: track,
            track_color_id: track,
        }
    }

    fn lesson(tags: &[&str]) -> Lesson {
        Lesson {
            id: "l".into(),
            title: "t".into(),
            instruction: "i".into(),
            source: NoteSource::Melody { right: "C4/4".into(), left: None },
            hands: Hands::Right,
            tags: tags.iter().map(|s| s.to_string()).collect(),
            bpm: 60.0,
            beats_per_bar: 4,
            goal: 0.8,
        }
    }

    #[test]
    fn scored_notes_one_hand() {
        let all = vec![note(60, 0.0, 1), note(48, 0.0, 2), note(62, 1.0, 1), note(50, 1.0, 2)];
        let rh = scored_notes(&all, Hands::Right, 1, 2);
        assert_eq!(rh.len(), 2);
        assert!(rh.iter().all(|n| n.track_id == 1));
        let lh = scored_notes(&all, Hands::Left, 1, 2);
        assert!(lh.iter().all(|n| n.track_id == 2) && lh.len() == 2);
        assert_eq!(scored_notes(&all, Hands::Both, 1, 2).len(), 4);
    }

    #[test]
    fn other_hand_notes_ignored() {
        let all = vec![note(60, 0.0, 1), note(62, 1.0, 1), note(48, 0.0, 2), note(50, 1.0, 2)];
        let expected = scored_notes(&all, Hands::Right, 1, 2);
        let right_only = [(60u8, 0.02f32), (62, 1.0)];
        let with_left = [(60u8, 0.02f32), (48, 0.0), (62, 1.0), (50, 1.0), (48, 0.5)];
        assert_eq!(rung_accuracy(&expected, &right_only, 1.0), 1.0);
        assert_eq!(rung_accuracy(&expected, &with_left, 1.0), 1.0);
        let partial = [(60u8, 0.02f32), (48, 0.0), (50, 1.0)];
        assert_eq!(rung_accuracy(&expected, &partial, 1.0), 0.5);
    }

    #[test]
    fn rung_accuracy_edges() {
        let all = vec![note(60, 0.0, 1), note(60, 1.0, 1)];
        let expected = scored_notes(&all, Hands::Right, 1, 2);
        // One press cannot satisfy two notes; far-off press does not count.
        assert_eq!(rung_accuracy(&expected, &[(60, 0.5)], 1.0), 0.0);
        assert_eq!(rung_accuracy(&expected, &[(60, 0.1), (60, 0.1)], 1.0), 0.5);
        assert_eq!(rung_accuracy(&[], &[], 1.0), 1.0);
    }

    #[test]
    fn hit_window_constant_in_real_time() {
        assert_eq!(hit_window_song_secs(1.0), HIT_WINDOW_SECS);
        assert!((hit_window_song_secs(0.5) - 0.1).abs() < 1e-6);
        assert_eq!(hit_window_song_secs(0.0), HIT_WINDOW_SECS); // degenerate speed
        // A press 0.15 song-seconds late is 0.25 real seconds at 60 % speed: a miss.
        let all = vec![note(60, 1.0, 1)];
        let expected = scored_notes(&all, Hands::Right, 1, 2);
        let late = [(60u8, 1.15f32)];
        assert_eq!(rung_accuracy(&expected, &late, 1.0), 1.0);
        assert_eq!(rung_accuracy(&expected, &late, 0.6), 0.0);
        let ok = [(60u8, 1.11f32)];
        assert_eq!(rung_accuracy(&expected, &ok, 0.6), 1.0);
    }

    #[test]
    fn chord_warning_only_mic_only() {
        let chord = lesson(&["chord", "right_hand"]);
        let plain = lesson(&["right_hand"]);
        assert!(chord_warning(&chord, true).is_some());
        assert!(chord_warning(&chord, false).is_none());
        assert!(chord_warning(&plain, true).is_none());
    }
}
