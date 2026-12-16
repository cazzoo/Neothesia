//! Events the game emits and the progression rules consume.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    Lumi,
    Microphone,
    ImportedBank,
    Freeplay,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProgressEvent {
    RunFinished {
        song_key: String,
        timed: bool,
        speed: f32,
        active_secs: f32,
        notes_played: u32,
        notes_hit: u32,
        /// Fraction of notes hit, 0.0..=1.0.
        accuracy: f32,
        max_streak: u32,
        perfect: bool,
        at_full_speed: bool,
        devices: Vec<Feature>,
    },
    LessonFinished {
        course_id: String,
        lesson_id: String,
        stars: u8,
        previous_best: u8,
        is_review: bool,
        tags: Vec<String>,
        unit_completed: bool,
        course_completed: bool,
    },
    TodayPracticeFinished,
    SectionImproved {
        song_key: String,
        section: (u32, u32),
    },
    Used {
        feature: Feature,
        secs: f32,
    },
    SongPlayedFirstTime {
        song_key: String,
    },
}
