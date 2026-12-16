#![allow(dead_code, unused_imports)] // wired into the UI in later tasks

//! Guided courses: lessons rendered to in-memory songs.

pub mod smf;

pub use smf::{Hand, LessonNote, lesson_song, render_smf};
