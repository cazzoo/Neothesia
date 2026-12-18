#![allow(dead_code, unused_imports)] // wired into the UI in later tasks

//! Guided courses: lessons rendered to in-memory songs.

pub mod drill;
pub mod ladder;
pub mod loader;
pub mod progress;
pub mod schedule;

pub use course_model::{bars, generate, model, notation, smf};
pub use drill::{drill_lesson, lesson_song};
pub use generate::{lesson_notes, lesson_notes_with};
pub use loader::{bundled_courses_dir, load_courses};
pub use model::{Course, Hands, Lesson, NoteSource, Unit};
pub use notation::parse_notation;
pub use smf::{Hand, LessonNote, render_smf};
pub use ladder::{Ladder, Offer, Rung, RungOutcome, lesson_stars};
pub use progress::{LessonProgress, is_unlocked};
pub use schedule::{PracticePart, is_due, local_day, next_review, todays_practice};
