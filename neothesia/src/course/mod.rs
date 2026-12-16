#![allow(dead_code, unused_imports)] // wired into the UI in later tasks

//! Guided courses: lessons rendered to in-memory songs.

pub mod generate;
pub mod ladder;
pub mod loader;
pub mod model;
pub mod notation;
pub mod progress;
pub mod schedule;
pub mod smf;

pub use generate::lesson_notes;
pub use loader::{bundled_courses_dir, load_courses};
pub use model::{Course, Hands, Lesson, NoteSource, Unit};
pub use notation::parse_notation;
pub use smf::{Hand, LessonNote, lesson_song, render_smf};
pub use ladder::{Ladder, Offer, Rung, RungOutcome, lesson_stars};
pub use progress::{LessonProgress, is_unlocked};
pub use schedule::{PracticePart, is_due, local_day, next_review, todays_practice};
