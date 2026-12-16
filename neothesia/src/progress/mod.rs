//! Progression: XP, levels, streaks, challenges and achievements. Rules are pure; the engine
//! owns the state and takes time explicitly.
#![allow(dead_code)] // wired into the app in the next change


pub mod achievements;
pub mod challenges;
pub mod engine;
pub mod events;
pub mod store;
pub mod streak;
pub mod xp;
