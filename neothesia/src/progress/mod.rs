//! Progression: XP, levels, streaks, challenges and achievements. Rules are pure; the engine
//! owns the state and takes time explicitly.

pub mod achievements;
pub mod challenges;
pub mod engine;
pub mod events;
pub mod store;
pub mod streak;
pub mod toasts;
pub mod xp;

/// Current unix time and the local UTC offset in seconds.
pub fn clock_now() -> (i64, i32) {
    use chrono::Offset;
    let now = chrono::Local::now();
    (now.timestamp(), now.offset().fix().local_minus_utc())
}
