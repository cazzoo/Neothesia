//! Course data model, deserialised from RON course files.

use serde::{Deserialize, Serialize};
use std::{collections::HashSet, path::PathBuf};

/// Technique tags a lesson may carry (same set the coach uses).
pub const TECHNIQUE_TAGS: [&str; 10] = [
    "left_hand",
    "right_hand",
    "hands_together",
    "chord",
    "black_keys",
    "leap",
    "big_leap",
    "fast_run",
    "syncopation",
    "repeated_notes",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hands {
    Right,
    Left,
    Both,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum NoteSource {
    Melody {
        right: String,
        #[serde(default)]
        left: Option<String>,
    },
    Scale {
        tonic: String,
        octaves: u8,
        hands: Hands,
        value: u8,
    },
    FiveFinger {
        tonic: String,
        pattern: Vec<u8>,
        hands: Hands,
        value: u8,
        repeats: u8,
    },
    Chords {
        key: String,
        progression: Vec<String>,
        hand: Hands,
        value: u8,
        repeats: u8,
    },
    Rhythm {
        pitch: String,
        pattern: String,
        repeats: u8,
    },
    SongFile {
        path: PathBuf,
        start_bar: u32,
        end_bar: u32,
    },
    /// A song from the community library, identified by its song id (sha256 hex).
    CommunitySong {
        id: String,
        start_bar: u32,
        end_bar: u32,
    },
}

fn default_beats_per_bar() -> u8 {
    4
}

fn default_goal() -> f32 {
    0.8
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lesson {
    pub id: String,
    pub title: String,
    pub instruction: String,
    pub source: NoteSource,
    pub hands: Hands,
    #[serde(default)]
    pub tags: Vec<String>,
    pub bpm: f32,
    #[serde(default = "default_beats_per_bar")]
    pub beats_per_bar: u8,
    #[serde(default = "default_goal")]
    pub goal: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    pub id: String,
    pub title: String,
    pub lessons: Vec<Lesson>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Course {
    pub id: String,
    pub title: String,
    pub description: String,
    pub units: Vec<Unit>,
}

impl Course {
    /// All lessons in course order.
    pub fn lessons(&self) -> impl Iterator<Item = &Lesson> {
        self.units.iter().flat_map(|u| u.lessons.iter())
    }

    pub fn lesson(&self, id: &str) -> Option<&Lesson> {
        self.lessons().find(|l| l.id == id)
    }

    /// Structural checks that serde cannot express. Does not render notes.
    pub fn validate(&self) -> Result<(), String> {
        if self.id.trim().is_empty() {
            return Err("course id is empty".into());
        }
        if self.units.is_empty() {
            return Err(format!("course '{}' has no units", self.id));
        }
        let mut unit_ids = HashSet::new();
        let mut lesson_ids = HashSet::new();
        for unit in &self.units {
            if !unit_ids.insert(unit.id.as_str()) {
                return Err(format!("duplicate unit id '{}'", unit.id));
            }
            if unit.lessons.is_empty() {
                return Err(format!("unit '{}' has no lessons", unit.id));
            }
            for l in &unit.lessons {
                if !lesson_ids.insert(l.id.as_str()) {
                    return Err(format!("duplicate lesson id '{}'", l.id));
                }
                if !(l.bpm.is_finite() && l.bpm > 0.0) {
                    return Err(format!("lesson '{}' has an invalid bpm", l.id));
                }
                if !(l.goal > 0.0 && l.goal <= 1.0) {
                    return Err(format!("lesson '{}' has a goal outside 0..=1", l.id));
                }
                if l.beats_per_bar == 0 {
                    return Err(format!("lesson '{}' has beats_per_bar 0", l.id));
                }
            }
        }
        Ok(())
    }
}
