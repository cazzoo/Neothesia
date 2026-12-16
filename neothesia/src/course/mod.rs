#![allow(dead_code, unused_imports)] // wired into the UI in later tasks

//! Guided courses: lessons rendered to in-memory songs.

pub mod generate;
pub mod loader;
pub mod model;
pub mod notation;
pub mod smf;

pub use generate::lesson_notes;
pub use loader::{bundled_courses_dir, load_courses};
pub use model::{Course, Hands, Lesson, NoteSource, Unit};
pub use notation::parse_notation;
pub use smf::{Hand, LessonNote, lesson_song, render_smf};
