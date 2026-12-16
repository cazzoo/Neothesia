//! SQLite persistence for progression state. Plain functions over a connection.

use super::achievements::Stats;
use super::challenges::{Challenge, ChallengeKind};
use rusqlite::{Connection, OptionalExtension, Result, params};
use std::collections::{BTreeMap, HashMap};

/// Progression tables. Idempotent; also run by the schema migration.
pub const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS progress_state (
        key TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS xp_events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        day INTEGER NOT NULL,
        kind TEXT NOT NULL,
        key TEXT NOT NULL,
        xp INTEGER NOT NULL,
        ts INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_xp_events_day ON xp_events(day, kind, key);
    CREATE TABLE IF NOT EXISTS streak_days (
        day INTEGER PRIMARY KEY,
        active_secs REAL NOT NULL DEFAULT 0,
        practice_done INTEGER NOT NULL DEFAULT 0,
        lessons INTEGER NOT NULL DEFAULT 0,
        new_stars INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS challenge_state (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        target INTEGER NOT NULL,
        progress INTEGER NOT NULL,
        reward INTEGER NOT NULL,
        day INTEGER NOT NULL,
        weekly INTEGER NOT NULL,
        done INTEGER NOT NULL,
        swapped INTEGER NOT NULL,
        pos INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS achievement_state (
        id TEXT PRIMARY KEY,
        unlocked_at INTEGER NOT NULL,
        silent INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS weak_tag_snapshots (
        tag TEXT PRIMARY KEY,
        since INTEGER NOT NULL,
        notes INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS song_first_play (
        song_key TEXT PRIMARY KEY,
        day INTEGER NOT NULL,
        last_day INTEGER NOT NULL
    );
";

pub fn ensure_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)
}

pub fn get_state(conn: &Connection, key: &str) -> Result<Option<i64>> {
    conn.query_row("SELECT value FROM progress_state WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

pub fn set_state(conn: &Connection, key: &str, value: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO progress_state (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn load_stats(conn: &Connection) -> Result<Stats> {
    let mut stats = Stats::default();
    let mut stmt = conn.prepare("SELECT key, value FROM progress_state WHERE key LIKE 'stat:%'")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    for row in rows {
        let (k, v) = row?;
        stats.raise(&k["stat:".len()..], v.clamp(0, u32::MAX as i64) as u32);
    }
    Ok(stats)
}

pub fn save_stats(conn: &Connection, stats: &Stats) -> Result<()> {
    for (k, v) in stats.iter() {
        set_state(conn, &format!("stat:{k}"), *v as i64)?;
    }
    Ok(())
}

pub fn add_xp_event(conn: &Connection, day: i64, kind: &str, key: &str, xp: u32, ts: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO xp_events (day, kind, key, xp, ts) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![day, kind, key, xp as i64, ts],
    )?;
    Ok(())
}

pub fn count_xp_events(conn: &Connection, day: Option<i64>, kind: &str, key: Option<&str>) -> Result<u32> {
    conn.query_row(
        "SELECT COUNT(*) FROM xp_events WHERE kind = ?1
         AND (?2 IS NULL OR day = ?2) AND (?3 IS NULL OR key = ?3)",
        params![kind, day, key],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| n as u32)
}

pub fn total_xp(conn: &Connection) -> Result<u64> {
    conn.query_row("SELECT COALESCE(SUM(xp), 0) FROM xp_events", [], |r| r.get::<_, i64>(0))
        .map(|n| n.max(0) as u64)
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DayRow {
    pub active_secs: f32,
    pub practice_done: bool,
    pub lessons: u32,
    pub new_stars: u32,
}

pub fn load_days(conn: &Connection) -> Result<BTreeMap<i64, DayRow>> {
    let mut stmt = conn.prepare("SELECT day, active_secs, practice_done, lessons, new_stars FROM streak_days")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            DayRow {
                active_secs: r.get::<_, f64>(1)? as f32,
                practice_done: r.get::<_, i64>(2)? != 0,
                lessons: r.get::<_, i64>(3)? as u32,
                new_stars: r.get::<_, i64>(4)? as u32,
            },
        ))
    })?;
    rows.collect()
}

pub fn save_day(conn: &Connection, day: i64, row: &DayRow) -> Result<()> {
    conn.execute(
        "INSERT INTO streak_days (day, active_secs, practice_done, lessons, new_stars)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(day) DO UPDATE SET active_secs = excluded.active_secs,
            practice_done = excluded.practice_done, lessons = excluded.lessons,
            new_stars = excluded.new_stars",
        params![day, row.active_secs as f64, row.practice_done as i64, row.lessons as i64, row.new_stars as i64],
    )?;
    Ok(())
}

pub fn encode_kind(k: &ChallengeKind) -> String {
    use ChallengeKind::*;
    match k {
        PlayMinutes => "play_minutes".into(),
        FinishLessons => "finish_lessons".into(),
        EarnStars => "earn_stars".into(),
        TodayPractice => "today_practice".into(),
        AccuracyAtFull => "accuracy_full".into(),
        ImprovePassage => "improve_passage".into(),
        RevisitSong => "revisit_song".into(),
        NoteStreak => "note_streak".into(),
        LessonWithTag(t) => format!("tag:{t}"),
        WeekPracticeDays => "week_days".into(),
        WeekStars => "week_stars".into(),
        WeekUnit => "week_unit".into(),
        WeekImprove => "week_improve".into(),
    }
}

pub fn decode_kind(s: &str) -> Option<ChallengeKind> {
    use ChallengeKind::*;
    Some(match s {
        "play_minutes" => PlayMinutes,
        "finish_lessons" => FinishLessons,
        "earn_stars" => EarnStars,
        "today_practice" => TodayPractice,
        "accuracy_full" => AccuracyAtFull,
        "improve_passage" => ImprovePassage,
        "revisit_song" => RevisitSong,
        "note_streak" => NoteStreak,
        "week_days" => WeekPracticeDays,
        "week_stars" => WeekStars,
        "week_unit" => WeekUnit,
        "week_improve" => WeekImprove,
        _ => LessonWithTag(s.strip_prefix("tag:")?.to_string()),
    })
}

/// Replace all stored challenges of one kind (daily or weekly) with `set`.
pub fn replace_challenges(conn: &Connection, weekly: bool, set: &[Challenge]) -> Result<()> {
    conn.execute("DELETE FROM challenge_state WHERE weekly = ?1", [weekly as i64])?;
    for (i, c) in set.iter().enumerate() {
        save_challenge(conn, c, i)?;
    }
    Ok(())
}

pub fn save_challenge(conn: &Connection, c: &Challenge, pos: usize) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO challenge_state
         (id, kind, target, progress, reward, day, weekly, done, swapped, pos)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            c.id, encode_kind(&c.kind), c.target, c.progress, c.reward, c.day,
            c.weekly as i64, c.done as i64, c.swapped as i64, pos as i64
        ],
    )?;
    Ok(())
}

pub fn load_challenges(conn: &Connection, weekly: bool) -> Result<Vec<Challenge>> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, target, progress, reward, day, done, swapped
         FROM challenge_state WHERE weekly = ?1 ORDER BY pos",
    )?;
    let rows = stmt.query_map([weekly as i64], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, u32>(2)?,
            r.get::<_, u32>(3)?,
            r.get::<_, u32>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)? != 0,
            r.get::<_, i64>(7)? != 0,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (id, kind, target, progress, reward, day, done, swapped) = row?;
        if let Some(kind) = decode_kind(&kind) {
            out.push(Challenge { id, kind, target, progress, reward, day, weekly, done, swapped });
        }
    }
    Ok(out)
}

pub fn load_unlocked(conn: &Connection) -> Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT id, unlocked_at FROM achievement_state")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    rows.collect()
}

pub fn save_unlocked(conn: &Connection, id: &str, ts: i64, silent: bool) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO achievement_state (id, unlocked_at, silent) VALUES (?1, ?2, ?3)",
        params![id, ts, silent as i64],
    )?;
    Ok(())
}

pub fn load_weak_tags(conn: &Connection) -> Result<Vec<(String, u32)>> {
    let mut stmt = conn.prepare("SELECT tag, notes FROM weak_tag_snapshots ORDER BY since DESC, tag")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))?;
    rows.collect()
}

pub fn set_weak_tag(conn: &Connection, tag: &str, since: i64, notes: u32) -> Result<()> {
    conn.execute(
        "INSERT INTO weak_tag_snapshots (tag, since, notes) VALUES (?1, ?2, ?3)
         ON CONFLICT(tag) DO UPDATE SET since = excluded.since, notes = excluded.notes",
        params![tag, since, notes],
    )?;
    Ok(())
}

pub fn set_weak_tag_notes(conn: &Connection, tag: &str, notes: u32) -> Result<()> {
    conn.execute("UPDATE weak_tag_snapshots SET notes = ?2 WHERE tag = ?1", params![tag, notes])?;
    Ok(())
}

pub fn delete_weak_tag(conn: &Connection, tag: &str) -> Result<()> {
    conn.execute("DELETE FROM weak_tag_snapshots WHERE tag = ?1", [tag])?;
    Ok(())
}

pub fn song_days(conn: &Connection, key: &str) -> Result<Option<(i64, i64)>> {
    conn.query_row("SELECT day, last_day FROM song_first_play WHERE song_key = ?1", [key], |r| {
        Ok((r.get(0)?, r.get(1)?))
    })
    .optional()
}

pub fn touch_song(conn: &Connection, key: &str, day: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO song_first_play (song_key, day, last_day) VALUES (?1, ?2, ?2)
         ON CONFLICT(song_key) DO UPDATE SET last_day = MAX(last_day, excluded.last_day)",
        params![key, day],
    )?;
    Ok(())
}

pub fn songs_played(conn: &Connection) -> Result<u32> {
    conn.query_row("SELECT COUNT(*) FROM song_first_play", [], |r| r.get::<_, i64>(0))
        .map(|n| n as u32)
}

