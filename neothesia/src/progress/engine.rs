//! Progression engine: owns the state, applies events, persists, returns rewards for the UI.
//! Takes time explicitly; the only I/O is its SQLite connection.

use super::achievements::{AchGroup, AchievementDef, Stats, all_achievements, newly_unlocked, progress_of};
use super::challenges::{self, Challenge, ChallengeContext, DayTotals};
use super::events::{Feature, ProgressEvent};
use super::store::{self, DayRow};
use super::streak::{self, StreakNote, StreakState};
use super::xp::{self, RunXpInput, XpLine};
use crate::coach::recorder::is_song_key;
use crate::course::schedule::local_day;
use rusqlite::Connection;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const CHALLENGE_SEED: u64 = 0x5EED_1234;
/// A stored `max_day` further ahead of the clock than this is a glitch, not a small step back.
const MAX_BACKWARD_DAYS: i64 = 2;
const CALENDAR_DAYS: i64 = 84;
/// Notes that must be observed after a snapshot before a vanished weak tag counts as cleared.
const CLEARED_AFTER_NOTES: u32 = 30;

#[derive(Debug, Clone, PartialEq)]
pub enum Reward {
    Xp(XpLine),
    LevelUp(u32),
    Achievement(&'static AchievementDef),
    ChallengeDone(Challenge),
    Streak(StreakNote),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AchievementView {
    pub def: &'static AchievementDef,
    pub unlocked: bool,
    pub progress: Option<(u32, u32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CalendarDay {
    pub day: i64,
    pub active_secs: f32,
    pub counted: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Totals {
    pub minutes: u32,
    pub notes_hit: u32,
    pub lessons: u32,
    pub songs: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileSnapshot {
    pub level: u32,
    pub xp_into_level: u32,
    pub level_cost: u32,
    pub total_xp: u64,
    pub streak: StreakState,
    pub daily: Vec<Challenge>,
    pub weekly: Option<Challenge>,
    pub swap_available: bool,
    pub achievements: Vec<AchievementView>,
    pub totals: Totals,
    /// 84 days ending today, oldest first.
    pub calendar: Vec<CalendarDay>,
}

pub struct Engine {
    conn: Connection,
    offset: i32,
    total_xp: u64,
    streak: StreakState,
    stats: Stats,
    unlocked: HashMap<String, i64>,
    days: BTreeMap<i64, DayRow>,
    daily: Vec<Challenge>,
    weekly: Option<Challenge>,
    /// Latest local day seen. A clock that moves backwards is clamped to it.
    max_day: i64,
}

fn db<T>(r: rusqlite::Result<T>) -> Option<T> {
    r.map_err(|e| log::warn!("progress db: {e}")).ok()
}

fn feature_stat(f: Feature) -> &'static str {
    match f {
        Feature::Lumi => "used_lumi",
        Feature::Microphone => "used_microphone",
        Feature::ImportedBank => "used_importedbank",
        Feature::Freeplay => "used_freeplay",
    }
}

fn line(label: &str, xp: u32) -> XpLine {
    XpLine { label: label.to_string(), xp }
}

impl Engine {
    /// Takes the connection, creates the progression tables if needed and, once, silently
    /// unlocks achievements provable from existing data (no XP, no rewards).
    pub fn open(conn: Connection, now_unix: i64, utc_offset_secs: i32) -> rusqlite::Result<Self> {
        let _ = conn.busy_timeout(std::time::Duration::from_secs(2));
        store::ensure_schema(&conn)?;
        let today = local_day(now_unix, utc_offset_secs);
        let mut eng = Self {
            total_xp: store::total_xp(&conn)?,
            streak: StreakState {
                current: store::get_state(&conn, "streak_current")?.unwrap_or(0) as u32,
                longest: store::get_state(&conn, "streak_longest")?.unwrap_or(0) as u32,
                freezes: store::get_state(&conn, "freezes")?.unwrap_or(0) as u8,
                earn_counter: store::get_state(&conn, "earn_counter")?.unwrap_or(0) as u8,
                last_evaluated_day: store::get_state(&conn, "last_eval_day")?,
                today_counted: false,
            },
            stats: store::load_stats(&conn)?,
            unlocked: store::load_unlocked(&conn)?,
            days: store::load_days(&conn)?,
            daily: store::load_challenges(&conn, false)?,
            weekly: store::load_challenges(&conn, true)?.into_iter().next(),
            max_day: today,
            conn,
            offset: utc_offset_secs,
        };
        let stored = store::get_state(&eng.conn, "max_day")?.unwrap_or(today);
        if stored > today + MAX_BACKWARD_DAYS {
            // A forward clock glitch got persisted: treat the present as a correction.
            if eng.streak.last_evaluated_day.is_some_and(|l| l > today) {
                eng.streak.last_evaluated_day = Some(today - 1);
            }
            eng.persist();
        } else {
            eng.max_day = stored.max(today);
        }
        if store::get_state(&eng.conn, "backfilled")?.is_none() {
            eng.backfill(now_unix);
            store::set_state(&eng.conn, "backfilled", 1)?;
        }
        Ok(eng)
    }

    fn eff_day(&mut self, now: i64) -> i64 {
        self.max_day = self.max_day.max(local_day(now, self.offset));
        self.max_day
    }

    // ---- backfill ----

    fn backfill(&mut self, now: i64) {
        let c = &self.conn;
        let count = |sql: &str| -> u32 { c.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap_or(0) as u32 };
        let lessons = count("SELECT COUNT(*) FROM lesson_progress WHERE best_stars >= 1");
        let threes = count("SELECT COUNT(*) FROM lesson_progress WHERE best_stars >= 3");
        let _ = c.execute(
            "INSERT OR IGNORE INTO song_first_play (song_key, day, last_day)
             SELECT s.file_path, COALESCE(st.first_played_at, st.last_played_at, 0) / 86400,
                    COALESCE(st.last_played_at, 0) / 86400
             FROM songs s JOIN song_stats st ON st.song_id = s.id WHERE st.play_count > 0",
            [],
        );
        let _ = c.execute(
            "INSERT OR IGNORE INTO song_first_play (song_key, day, last_day)
             SELECT song_key, MIN(started_at) / 86400, MAX(started_at) / 86400 FROM runs
             WHERE song_key NOT LIKE 'lesson:%' AND song_key NOT LIKE 'drill:%' GROUP BY song_key",
            [],
        );
        self.stats.raise("lessons_finished", lessons);
        self.stats.raise("three_star_lessons", threes);
        self.stats.raise("songs_played", db(store::songs_played(&self.conn)).unwrap_or(0));
        self.backfill_runs();
        for def in newly_unlocked(&self.stats, &HashSet::new()) {
            db(store::save_unlocked(&self.conn, def.id, now, true));
            self.unlocked.insert(def.id.to_string(), now);
        }
        db(store::save_stats(&self.conn, &self.stats));
    }

    fn backfill_runs(&mut self) {
        let Ok(mut runs) = self.conn.prepare("SELECT id, song_key, speed FROM runs WHERE timed = 1") else {
            return;
        };
        let heads: Vec<(i64, String, f64)> = runs
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default();
        let Ok(mut notes) = self.conn.prepare("SELECT hit FROM run_notes WHERE run_id = ?1 ORDER BY idx") else {
            return;
        };
        let (mut perfect, mut best, mut full95) = (0u32, 0u32, 0u32);
        for (id, key, speed) in heads {
            let hits: Vec<bool> = notes
                .query_map([id], |r| Ok(r.get::<_, i64>(0)? != 0))
                .map(|rows| rows.flatten().collect())
                .unwrap_or_default();
            let n = hits.len() as u32;
            let hit_n = hits.iter().filter(|h| **h).count() as u32;
            let mut run = 0u32;
            for h in &hits {
                run = if *h { run + 1 } else { 0 };
                best = best.max(run);
            }
            if n >= 50 && hit_n == n {
                perfect = 1;
            }
            if is_song_key(&key) && speed >= 0.999 && n >= 200 && hit_n as f32 / n as f32 >= 0.95 {
                full95 = 1;
            }
        }
        self.stats.raise("perfect_runs", perfect);
        self.stats.raise("best_note_streak", best);
        self.stats.raise("full_speed_95", full95);
    }

    // ---- day handling ----

    fn counted_days(&self) -> BTreeSet<i64> {
        self.days
            .iter()
            .filter(|(_, r)| streak::day_counts(r.active_secs, r.practice_done))
            .map(|(d, _)| *d)
            .collect()
    }

    fn advance_streak(&mut self, day: i64, rw: &mut Vec<Reward>) {
        let counted = self.counted_days();
        for note in streak::advance(&mut self.streak, &counted, day) {
            if matches!(note, StreakNote::FreezeUsed { .. }) {
                self.stats.add("freeze_used", 1);
            }
            rw.push(Reward::Streak(note));
        }
        self.stats.raise("best_streak", self.streak.longest);
    }

    fn context(&self) -> ChallengeContext {
        let count = |sql: &str| -> i64 { self.conn.query_row(sql, [], |r| r.get(0)).unwrap_or(0) };
        ChallengeContext {
            level: xp::level_for(self.total_xp).0,
            weak_tag: db(store::load_weak_tags(&self.conn)).and_then(|t| t.into_iter().next().map(|(tag, _)| tag)),
            has_course_progress: self.stats.get("lessons_finished") > 0
                || count("SELECT COUNT(*) FROM lesson_progress") > 0,
            has_songs: self.stats.get("songs_played") > 0 || count("SELECT COUNT(*) FROM songs") > 0,
        }
    }

    /// Lazy day rollover: streak evaluation and challenge generation.
    fn rollover(&mut self, now: i64, rw: &mut Vec<Reward>) -> i64 {
        let day = self.eff_day(now);
        self.advance_streak(day, rw);
        let latest = self.daily.first().map(|c| c.day);
        // Challenges generated for a future day (glitch correction) are replaced too.
        if challenges::should_regenerate(latest, day) || latest.is_some_and(|l| l > day) {
            self.daily = challenges::daily_set(day, &self.context(), CHALLENGE_SEED);
            db(store::replace_challenges(&self.conn, false, &self.daily));
        }
        let ws = challenges::week_start(day);
        if self.weekly.as_ref().is_none_or(|w| ws != w.day) {
            let w = challenges::weekly(ws, &self.context(), CHALLENGE_SEED);
            db(store::replace_challenges(&self.conn, true, std::slice::from_ref(&w)));
            self.weekly = Some(w);
        }
        day
    }

    pub fn touch(&mut self, now_unix: i64) -> Vec<Reward> {
        let mut rw = Vec::new();
        self.rollover(now_unix, &mut rw);
        self.unlock_loop(now_unix, &mut rw);
        self.persist();
        rw
    }

    fn persist(&self) {
        let c = &self.conn;
        db(store::set_state(c, "streak_current", self.streak.current as i64));
        db(store::set_state(c, "streak_longest", self.streak.longest as i64));
        db(store::set_state(c, "freezes", self.streak.freezes as i64));
        db(store::set_state(c, "earn_counter", self.streak.earn_counter as i64));
        if let Some(d) = self.streak.last_evaluated_day {
            db(store::set_state(c, "last_eval_day", d));
        }
        db(store::set_state(c, "max_day", self.max_day));
        db(store::save_stats(c, &self.stats));
    }

    // ---- awarding ----

    #[allow(clippy::too_many_arguments)]
    fn award(&mut self, kind: &str, key: &str, lines: Vec<XpLine>, day: i64, now: i64, force: bool, rw: &mut Vec<Reward>) {
        let sum: u32 = lines.iter().map(|l| l.xp).sum();
        if sum > 0 || force {
            db(store::add_xp_event(&self.conn, day, kind, key, sum, now));
        }
        let before = xp::level_for(self.total_xp).0;
        self.total_xp += sum as u64;
        let after = xp::level_for(self.total_xp).0;
        rw.extend(lines.into_iter().map(Reward::Xp));
        for l in before + 1..=after {
            rw.push(Reward::LevelUp(l));
        }
        self.stats.raise("level", after);
    }

    fn unlock_loop(&mut self, now: i64, rw: &mut Vec<Reward>) {
        loop {
            let new = {
                let have: HashSet<&str> = self.unlocked.keys().map(|s| s.as_str()).collect();
                newly_unlocked(&self.stats, &have)
            };
            if new.is_empty() {
                break;
            }
            let day = self.max_day;
            for def in new {
                self.unlocked.insert(def.id.to_string(), now);
                db(store::save_unlocked(&self.conn, def.id, now, false));
                rw.push(Reward::Achievement(def));
                self.award("achievement", def.id, vec![line("Achievement", def.xp)], day, now, false, rw);
            }
        }
    }

    fn totals_for(&self, day: i64, days_since_last_play: Option<u32>) -> DayTotals {
        let row = self.days.get(&day).cloned().unwrap_or_default();
        let ws = challenges::week_start(day);
        let week: Vec<(&i64, &DayRow)> = self.days.range(ws..=day).collect();
        DayTotals {
            active_secs: row.active_secs,
            lessons: row.lessons,
            new_stars: row.new_stars,
            practice_done: row.practice_done,
            week_days_counted: week
                .iter()
                .filter(|(_, r)| streak::day_counts(r.active_secs, r.practice_done))
                .count() as u32,
            week_stars: week.iter().map(|(_, r)| r.new_stars).sum(),
            days_since_last_play,
        }
    }

    fn apply_challenges(&mut self, ev: &ProgressEvent, day: i64, since: Option<u32>, now: i64, rw: &mut Vec<Reward>) {
        // Run-based progress needs a real play (>= 30 s of active play).
        if let ProgressEvent::RunFinished { active_secs, .. } = ev
            && !xp::counts_as_play(*active_secs)
        {
            return;
        }
        let totals = self.totals_for(day, since);
        let mut daily = std::mem::take(&mut self.daily);
        let mut weekly = self.weekly.take();
        let mut done: Vec<(usize, bool)> = Vec::new();
        for (i, ch) in daily.iter_mut().enumerate() {
            let before = ch.progress;
            if challenges::apply(ch, ev, &totals) {
                done.push((i, false));
            } else if ch.progress != before {
                db(store::save_challenge(&self.conn, ch, i));
            }
        }
        if let Some(w) = weekly.as_mut() {
            let before = w.progress;
            if challenges::apply(w, ev, &totals) {
                done.push((0, true));
            } else if w.progress != before {
                db(store::save_challenge(&self.conn, w, 0));
            }
        }
        for (i, is_weekly) in done {
            let ch = if is_weekly { weekly.as_ref() } else { daily.get(i) };
            let Some(ch) = ch.cloned() else { continue };
            db(store::save_challenge(&self.conn, &ch, i));
            self.stats.add("challenges_done", 1);
            rw.push(Reward::ChallengeDone(ch.clone()));
            self.award("challenge", &ch.id, vec![line("Challenge complete", ch.reward)], day, now, false, rw);
        }
        self.daily = daily;
        self.weekly = weekly;
    }

    // ---- events ----

    pub fn handle(&mut self, ev: ProgressEvent, now_unix: i64) -> Vec<Reward> {
        let mut rw = Vec::new();
        let day = self.rollover(now_unix, &mut rw);
        let mut since: Option<u32> = None;
        match &ev {
            ProgressEvent::RunFinished {
                song_key, timed, active_secs, notes_played, notes_hit, accuracy, max_streak, perfect,
                at_full_speed, devices, ..
            } => {
                let real = xp::counts_as_play(*active_secs);
                let plays_before = if real {
                    db(store::count_xp_events(&self.conn, Some(day), "play", Some(song_key))).unwrap_or(0)
                } else {
                    0
                };
                let first = real && db(store::count_xp_events(&self.conn, Some(day), "play", None)).unwrap_or(0) == 0;
                let lines = xp::run_xp(
                    &RunXpInput {
                        song_key: song_key.clone(),
                        timed: *timed,
                        active_secs: *active_secs,
                        notes_hit: *notes_hit,
                    },
                    plays_before,
                    first,
                );
                self.award(if real { "play" } else { "run" }, song_key, lines, day, now_unix, real, &mut rw);
                let row = self.days.entry(day).or_default();
                row.active_secs += active_secs.max(0.0);
                db(store::save_day(&self.conn, day, row));
                self.stats.add("notes_hit", *notes_hit);
                self.stats.raise("best_note_streak", *max_streak);
                if *perfect && *timed && *notes_played >= 50 {
                    self.stats.add("perfect_runs", 1);
                }
                if is_song_key(song_key) && *timed && *at_full_speed && *notes_played >= 200 && *accuracy >= 0.95 {
                    self.stats.raise("full_speed_95", 1);
                }
                for f in devices {
                    self.stats.raise(feature_stat(*f), 1);
                }
                if real {
                    if (now_unix + self.offset as i64).rem_euclid(86_400) < 4 * 3600 {
                        self.stats.raise("night_play", 1);
                    }
                    if is_song_key(song_key) {
                        since = db(store::song_days(&self.conn, song_key))
                            .flatten()
                            .map(|(_, last)| (day - last).max(0) as u32);
                        db(store::touch_song(&self.conn, song_key, day));
                        self.stats.raise("songs_played", db(store::songs_played(&self.conn)).unwrap_or(0));
                    }
                }
            }
            ProgressEvent::LessonFinished {
                course_id, lesson_id, stars, previous_best, is_review, tags, unit_completed, course_completed,
            } => {
                let lines = xp::lesson_xp(*stars, *previous_best, *is_review);
                self.award("lesson", &format!("{course_id}/{lesson_id}"), lines, day, now_unix, false, &mut rw);
                let row = self.days.entry(day).or_default();
                if *previous_best == 0 && *stars >= 1 {
                    row.lessons += 1;
                }
                row.new_stars += stars.saturating_sub(*previous_best) as u32;
                db(store::save_day(&self.conn, day, row));
                if *previous_best == 0 && *stars >= 1 {
                    self.stats.add("lessons_finished", 1);
                }
                if *previous_best < 3 && *stars >= 3 {
                    self.stats.add("three_star_lessons", 1);
                }
                if *stars >= 3 && tags.iter().any(|t| t == "chord") {
                    self.stats.raise("chord_three_star", 1);
                }
                if *is_review && *stars >= 1 {
                    self.stats.add("reviews", 1);
                }
                if *unit_completed {
                    self.stats.add("units_done", 1);
                }
                if *course_completed {
                    self.stats.add("courses_done", 1);
                }
            }
            ProgressEvent::TodayPracticeFinished => {
                let row = self.days.entry(day).or_default();
                if !row.practice_done {
                    row.practice_done = true;
                    db(store::save_day(&self.conn, day, row));
                    self.stats.add("practice_done", 1);
                    self.award("practice", "today", vec![line("Today's practice", 50)], day, now_unix, false, &mut rw);
                }
            }
            ProgressEvent::SectionImproved { song_key, section } => {
                let key = format!("{song_key}#{}-{}", section.0, section.1);
                if db(store::count_xp_events(&self.conn, None, "section", Some(&key))).unwrap_or(1) == 0 {
                    self.stats.add("passages_improved", 1);
                    self.award("section", &key, vec![line("Passage improved", 100)], day, now_unix, false, &mut rw);
                }
            }
            ProgressEvent::Used { feature, secs } => {
                self.stats.raise(feature_stat(*feature), 1);
                if *feature == Feature::Freeplay {
                    self.stats.add("freeplay_secs", secs.max(0.0).round() as u32);
                }
            }
            ProgressEvent::SongPlayedFirstTime { .. } => {}
        }
        self.advance_streak(day, &mut rw);
        let week_days = self.totals_for(day, None).week_days_counted;
        self.stats.raise("best_week_days", week_days);
        self.apply_challenges(&ev, day, since, now_unix, &mut rw);
        self.unlock_loop(now_unix, &mut rw);
        self.persist();
        rw
    }

    /// Swap a daily challenge. Also returns what the day rollover earned (streak notes), which
    /// the caller must show; rollover and swap are persisted.
    pub fn swap_challenge(&mut self, index: usize, now_unix: i64) -> (bool, Vec<Reward>) {
        let mut rw = Vec::new();
        self.rollover(now_unix, &mut rw);
        let ctx = self.context();
        let ok = challenges::swap(&mut self.daily, index, &ctx, CHALLENGE_SEED);
        if ok {
            db(store::replace_challenges(&self.conn, false, &self.daily));
        }
        self.unlock_loop(now_unix, &mut rw);
        self.persist();
        (ok, rw)
    }

    /// Persist the latest weak-tag set. `notes_since` is how many notes were observed since
    /// the previous call. A tag that vanishes after `CLEARED_AFTER_NOTES` observed notes counts
    /// as cleared.
    pub fn record_weak_tags(&mut self, tags: &[String], notes_since: u32, now_unix: i64) -> Vec<Reward> {
        let mut rw = Vec::new();
        let day = self.eff_day(now_unix);
        let existing = db(store::load_weak_tags(&self.conn)).unwrap_or_default();
        for (tag, notes) in &existing {
            let n = notes.saturating_add(notes_since);
            if tags.contains(tag) {
                db(store::set_weak_tag(&self.conn, tag, now_unix, 0));
            } else if n >= CLEARED_AFTER_NOTES {
                db(store::delete_weak_tag(&self.conn, tag));
                self.stats.add("weak_tags_cleared", 1);
            } else {
                db(store::set_weak_tag_notes(&self.conn, tag, n));
            }
        }
        for tag in tags {
            if !existing.iter().any(|(t, _)| t == tag) {
                db(store::set_weak_tag(&self.conn, tag, now_unix, 0));
            }
        }
        let _ = day;
        self.unlock_loop(now_unix, &mut rw);
        self.persist();
        rw
    }

    // ---- flagged sections (for the improved-passage rule) ----

    /// Remember the error rate a section was first flagged at (kept if already flagged).
    pub fn flag_section(&mut self, song_key: &str, section: (u32, u32), error_rate: f32) {
        let key = format!("flag:{song_key}#{}-{}", section.0, section.1);
        if db(store::get_state(&self.conn, &key)).flatten().is_none() {
            db(store::set_state(&self.conn, &key, (error_rate * 1000.0).round() as i64));
        }
    }

    /// Sections of a song that were flagged and not yet reported improved, with the rate
    /// they were first flagged at.
    pub fn flagged_sections(&self, song_key: &str) -> Vec<((u32, u32), f32)> {
        let prefix = format!("flag:{song_key}#");
        let Some(mut stmt) = db(self.conn.prepare("SELECT key, value FROM progress_state WHERE key LIKE 'flag:%'")) else {
            return Vec::new();
        };
        let rows = db(stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))))
            .map(|rows| rows.flatten().collect::<Vec<_>>())
            .unwrap_or_default();
        rows.into_iter()
            .filter_map(|(k, v)| {
                let (a, b) = k.strip_prefix(&prefix)?.split_once('-')?;
                Some(((a.parse().ok()?, b.parse().ok()?), v as f32 / 1000.0))
            })
            .collect()
    }

    pub fn clear_flag(&mut self, song_key: &str, section: (u32, u32)) {
        let key = format!("flag:{song_key}#{}-{}", section.0, section.1);
        db(self.conn.execute("DELETE FROM progress_state WHERE key = ?1", [key]));
    }

    // ---- read side ----

    pub fn snapshot(&self) -> ProfileSnapshot {
        let (level, into, cost) = xp::level_for(self.total_xp);
        let today = self.max_day;
        let calendar = (today - CALENDAR_DAYS + 1..=today)
            .map(|d| {
                let r = self.days.get(&d);
                CalendarDay {
                    day: d,
                    active_secs: r.map_or(0.0, |r| r.active_secs),
                    counted: r.is_some_and(|r| streak::day_counts(r.active_secs, r.practice_done)),
                }
            })
            .collect();
        let mut streak = self.streak.clone();
        streak.today_counted = self
            .days
            .get(&today)
            .is_some_and(|r| streak::day_counts(r.active_secs, r.practice_done));
        ProfileSnapshot {
            level,
            xp_into_level: into,
            level_cost: cost,
            total_xp: self.total_xp,
            streak,
            daily: self.daily.clone(),
            weekly: self.weekly.clone(),
            swap_available: !self.daily.iter().any(|c| c.swapped) && self.daily.iter().any(|c| !c.done),
            achievements: all_achievements()
                .iter()
                .map(|def| AchievementView {
                    def,
                    unlocked: self.unlocked.contains_key(def.id),
                    progress: progress_of(def, &self.stats),
                })
                .collect(),
            totals: Totals {
                minutes: (self.days.values().map(|r| r.active_secs).sum::<f32>() / 60.0) as u32,
                notes_hit: self.stats.get("notes_hit"),
                lessons: self.stats.get("lessons_finished"),
                songs: self.stats.get("songs_played"),
            },
            calendar,
        }
    }

    pub fn group_achievements(snap: &ProfileSnapshot, group: AchGroup) -> impl Iterator<Item = &AchievementView> {
        snap.achievements.iter().filter(move |a| a.def.group == group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: i64 = 1_700_000_000;
    const DAY: i64 = 86_400;

    fn open(dir: &tempfile::TempDir, now: i64) -> Engine {
        Engine::open(Connection::open(dir.path().join("p.db")).unwrap(), now, 0).unwrap()
    }

    fn run(key: &str, secs: f32, hits: u32) -> ProgressEvent {
        ProgressEvent::RunFinished {
            song_key: key.into(),
            timed: true,
            speed: 1.0,
            active_secs: secs,
            notes_played: hits,
            notes_hit: hits,
            accuracy: 0.9,
            max_streak: 10,
            perfect: false,
            at_full_speed: true,
            devices: vec![],
        }
    }

    fn has_line(rw: &[Reward], label: &str) -> bool {
        rw.iter().any(|r| matches!(r, Reward::Xp(l) if l.label == label))
    }

    #[test]
    fn engine_run_awards_xp_and_levels() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        let rw = e.handle(run("a.mid", 600.0, 200), T0);
        assert!(has_line(&rw, "Play time") && has_line(&rw, "Notes hit"));
        let rw2 = e.handle(run("b.mid", 600.0, 200), T0 + 10);
        assert!(rw.contains(&Reward::LevelUp(2)) || rw2.contains(&Reward::LevelUp(2)));
        let s = e.snapshot();
        assert!(s.level >= 2);
        assert!(s.total_xp >= 165);
        assert_eq!(s.daily.len(), 3);
    }

    #[test]
    fn engine_first_run_bonus_once_per_day() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        e.touch(T0);
        let ids: Vec<_> = e.snapshot().daily.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids.len(), 3);
        assert!(has_line(&e.handle(run("a.mid", 60.0, 40), T0), "First play of the day"));
        assert!(!has_line(&e.handle(run("a.mid", 60.0, 40), T0 + 100), "First play of the day"));
        // The clock moves back to the previous day: still no second bonus, no new challenges.
        let rw = e.handle(run("a.mid", 60.0, 40), T0 - DAY);
        assert!(!has_line(&rw, "First play of the day"));
        let after: Vec<_> = e.snapshot().daily.iter().map(|c| c.id.clone()).collect();
        assert_eq!(ids, after);
    }

    #[test]
    fn engine_day_rollover_regenerates_and_advances_streak() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        e.handle(run("a.mid", 400.0, 100), T0);
        let s1 = e.snapshot();
        assert_eq!(s1.streak.current, 1);
        let d1 = s1.daily[0].day;
        e.touch(T0 + DAY);
        let s2 = e.snapshot();
        assert_eq!(s2.daily[0].day, d1 + 1);
        assert_eq!(s2.streak.current, 1);
        e.handle(run("a.mid", 400.0, 100), T0 + DAY + 5);
        assert_eq!(e.snapshot().streak.current, 2);
        // Touching again the same day changes nothing.
        e.touch(T0 + DAY + 50);
        assert_eq!(e.snapshot().streak.current, 2);
    }

    #[test]
    fn engine_persists_across_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let before = {
            let mut e = open(&dir, T0);
            e.handle(run("a.mid", 400.0, 100), T0);
            e.snapshot()
        };
        let e = open(&dir, T0 + 5);
        let after = e.snapshot();
        assert_eq!(before.total_xp, after.total_xp);
        assert_eq!(before.streak.current, after.streak.current);
        assert_eq!(before.daily, after.daily);
        assert_eq!(before.weekly, after.weekly);
        assert_eq!(before.totals, after.totals);
    }

    #[test]
    fn migration_from_step4_db_backfills_silently() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("p.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE songs (id INTEGER PRIMARY KEY, file_path TEXT NOT NULL UNIQUE);
                 CREATE TABLE song_stats (song_id INTEGER PRIMARY KEY, play_count INTEGER NOT NULL DEFAULT 0,
                    last_played_at INTEGER, first_played_at INTEGER);
                 CREATE TABLE lesson_progress (course_id TEXT, lesson_id TEXT, best_stars INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY (course_id, lesson_id));",
            )
            .unwrap();
            for i in 0..12 {
                c.execute("INSERT INTO songs (id, file_path) VALUES (?1, ?2)", rusqlite::params![i, format!("s{i}.mid")]).unwrap();
                c.execute("INSERT INTO song_stats (song_id, play_count, last_played_at) VALUES (?1, 2, 1000)", [i]).unwrap();
            }
            for i in 0..3 {
                c.execute("INSERT INTO lesson_progress VALUES ('c', ?1, 3)", [format!("l{i}")]).unwrap();
            }
        }
        let mut e = Engine::open(Connection::open(&path).unwrap(), T0, 0).unwrap();
        let snap = e.snapshot();
        let unlocked: Vec<_> = snap.achievements.iter().filter(|a| a.unlocked).map(|a| a.def.id).collect();
        assert!(unlocked.contains(&"first_lesson"));
        assert!(unlocked.contains(&"first_three_star"));
        assert!(unlocked.contains(&"songs_10"));
        assert!(!unlocked.contains(&"songs_50"));
        assert_eq!(snap.total_xp, 0);
        assert_eq!(snap.level, 1);
        let rw = e.touch(T0);
        assert!(rw.iter().all(|r| !matches!(r, Reward::Achievement(_) | Reward::Xp(_) | Reward::LevelUp(_))));
        let n = unlocked.len();
        drop(e);
        // Second open does nothing, even with new data in place.
        Connection::open(&path).unwrap().execute("INSERT INTO lesson_progress VALUES ('c', 'x', 1)", []).unwrap();
        let e2 = Engine::open(Connection::open(&path).unwrap(), T0 + 10, 0).unwrap();
        assert_eq!(e2.snapshot().achievements.iter().filter(|a| a.unlocked).count(), n);
        assert_eq!(e2.snapshot().total_xp, 0);
    }

    #[test]
    fn weak_tag_cleared_unlocks() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        assert!(e.record_weak_tags(&["chord".to_string()], 0, T0).is_empty());
        // Not enough notes observed yet.
        assert!(e.record_weak_tags(&[], 10, T0 + 1).is_empty());
        let rw = e.record_weak_tags(&[], 25, T0 + 2);
        assert!(rw.iter().any(|r| matches!(r, Reward::Achievement(a) if a.id == "tag_cleared")));
    }

    #[test]
    fn flagged_sections_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        e.flag_section("a#b.mid", (3, 5), 0.4);
        e.flag_section("a#b.mid", (3, 5), 0.1); // first rate is kept
        e.flag_section("other.mid", (1, 2), 0.3);
        assert_eq!(e.flagged_sections("a#b.mid"), vec![((3, 5), 0.4)]);
        e.clear_flag("a#b.mid", (3, 5));
        assert!(e.flagged_sections("a#b.mid").is_empty());
        assert_eq!(e.flagged_sections("other.mid").len(), 1);
    }

    #[test]
    fn lesson_and_practice_events() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        let ev = ProgressEvent::LessonFinished {
            course_id: "c".into(),
            lesson_id: "l".into(),
            stars: 3,
            previous_best: 0,
            is_review: false,
            tags: vec!["chord".into()],
            unit_completed: false,
            course_completed: false,
        };
        let rw = e.handle(ev, T0);
        assert!(has_line(&rw, "New stars"));
        let ids: Vec<_> = rw.iter().filter_map(|r| if let Reward::Achievement(a) = r { Some(a.id) } else { None }).collect();
        assert!(ids.contains(&"first_lesson") && ids.contains(&"chord_star"));
        assert!(has_line(&e.handle(ProgressEvent::TodayPracticeFinished, T0), "Today's practice"));
        assert!(!has_line(&e.handle(ProgressEvent::TodayPracticeFinished, T0), "Today's practice"));
    }

    #[test]
    fn replay_ten_times_never_zero() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        for i in 0..10 {
            let rw = e.handle(run("a.mid", 60.0, 100), T0 + i);
            assert!(rw.iter().any(|r| matches!(r, Reward::Xp(l) if l.xp > 0)), "play {i}");
        }
    }

    fn lesson(prev: u8, stars: u8) -> ProgressEvent {
        ProgressEvent::LessonFinished {
            course_id: "c".into(),
            lesson_id: "l".into(),
            stars,
            previous_best: prev,
            is_review: false,
            tags: vec![],
            unit_completed: false,
            course_completed: false,
        }
    }

    #[test]
    fn lesson_replays_count_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        e.handle(lesson(0, 2), T0);
        for _ in 0..5 {
            e.handle(lesson(2, 2), T0);
        }
        assert_eq!(e.stats.get("lessons_finished"), 1);
        assert_eq!(e.stats.get("three_star_lessons"), 0);
        e.handle(lesson(2, 3), T0);
        e.handle(lesson(3, 3), T0);
        e.handle(lesson(3, 3), T0);
        assert_eq!(e.stats.get("lessons_finished"), 1);
        assert_eq!(e.stats.get("three_star_lessons"), 1);
        assert_eq!(e.days.get(&local_day(T0, 0)).unwrap().lessons, 1);
    }

    #[test]
    fn tiny_run_does_not_progress_challenges() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        e.touch(T0);
        let before = e.snapshot().daily;
        e.handle(run("drill:x", 20.0, 100), T0);
        assert_eq!(e.snapshot().daily, before);
    }

    #[test]
    fn real_run_always_earns_xp() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = open(&dir, T0);
        for i in 0..7 {
            e.handle(run("a.mid", 35.0, 0), T0 + i);
        }
        let rw = e.handle(run("a.mid", 35.0, 0), T0 + 9);
        assert!(rw.iter().any(|r| matches!(r, Reward::Xp(l) if l.xp > 0)));
    }

    #[test]
    fn forward_clock_glitch_is_corrected_on_reopen() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut e = open(&dir, T0 + 400 * DAY);
            e.handle(run("a.mid", 400.0, 100), T0 + 400 * DAY);
        }
        let mut e = open(&dir, T0);
        e.touch(T0);
        assert_eq!(e.max_day, local_day(T0, 0));
        assert_eq!(e.snapshot().daily[0].day, local_day(T0, 0));
        assert_eq!(e.snapshot().weekly.unwrap().day, challenges::week_start(local_day(T0, 0)));
        // A small step back keeps the lock.
        drop(e);
        {
            let mut e = open(&dir, T0 + DAY);
            e.touch(T0 + DAY);
        }
        let e = open(&dir, T0);
        assert_eq!(e.max_day, local_day(T0, 0) + 1);
    }

    #[test]
    fn swap_persists_rollover_and_keeps_state() {
        let dir = tempfile::tempdir().unwrap();
        let (snap, rewarded) = {
            let mut e = open(&dir, T0);
            e.handle(run("a.mid", 400.0, 100), T0);
            let day2 = T0 + 3 * DAY;
            let (ok, rw) = e.swap_challenge(0, day2);
            assert!(ok);
            (e.snapshot(), rw)
        };
        // The rollover's streak note is handed back, not discarded.
        assert!(!rewarded.is_empty());
        let e = open(&dir, T0 + 3 * DAY);
        let after = e.snapshot();
        assert_eq!(after.daily, snap.daily);
        assert!(after.daily.iter().any(|c| c.swapped));
        assert_eq!(after.streak, snap.streak);
        assert_eq!(after.total_xp, snap.total_xp);
    }
}
