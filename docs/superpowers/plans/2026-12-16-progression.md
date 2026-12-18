# Progression Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Local XP/levels, forgiving daily streaks, daily/weekly challenges, ~30 achievements, celebrations and a Profile screen, all fed by events the game already produces.

**Architecture:** A new `neothesia/src/progress/` module: pure rule modules (xp, streak, challenges, achievements) driven by an `Engine` that takes `ProgressEvent`s plus an injected clock, persists state in the song-library SQLite DB, and returns `Reward`s (XP lines, unlocks, level-ups) for the UI. Scenes emit events; a toast layer, the score screen, the main menu and a new Profile scene show results. The unused `achievements/` and `challenges/` modules and tables are removed.

**Tech Stack:** Rust 2024, rusqlite (existing migrations), macroquad-ply.

**Spec:** `docs/superpowers/specs/2026-12-16-progression-design.md` (incl. "User feedback" and "Builder-check answers")

## Global Constraints

- XP: 1 per 10 s active play (Learn/untimed × 0.5); +1 per 20 notes hit; +20 per new lesson star; +10 review run ≥ 1★; +50 Today's practice; +100 section improved (once per section); +25 first real run of the local day; challenge/achievement rewards.
- Soft anti-grind per song key per local day: plays 1–3 → 100 %, 4–6 → 50 %, 7+ → 25 % of play/notes XP; `lesson:` and `drill:` keys exempt; runs < 30 s active are not a play. Real play always earns XP.
- Level cost n→n+1 = min(100 + 50·(n−1), 1000); no level cap.
- Streak day counts at ≥ 5 min active play or Today's practice finished; freezes: +1 per 7 consecutive counted days, max 2 held, auto-cover one missed day; freeze-covered days don't advance the 7-day counter nor reset it; ≥ 2 consecutive uncovered missed days → reset; keep longest. Evaluate days in order from last evaluated day.
- Challenges: 3 daily (rewards 50/75/100 by position), 1 weekly (300, week starts Monday local), level bands 1–5 / 6–15 / 16+, pools and targets exactly as in the spec; no duplicate kinds per day; one targets a weak tag if any; one swap per day; generated lazily on first engine touch of a new day; never regenerate for a day earlier than the latest generated.
- Achievements: the spec's list (5 groups, hidden ones show "???"), XP bands easy 50 / medium 100 / hard 200 / epic 300; countable ones expose progress.
- Existing players: XP/level/streak/challenges start at zero; achievements provable from existing data unlock silently (no toast, no XP) on first launch.
- Toasts 3 s, queued, never pause a song; LUMI light show ≤ 1.5 s, only between songs.
- Neutral copy on breaks: "New streak starts today".
- Local calendar days via `course::schedule::local_day`; all engine logic takes `now` explicitly (no direct clock reads in rules).
- Progression only listens; scoring and lesson behaviour unchanged.
- `cargo test --workspace` green; `cargo clippy -p neothesia 2>&1 | grep -c warning` ≤ 275.
- Commit messages end with the session attribution lines given by the harness.

## Review Focus

1. Clock moved backwards / app open across midnight → no duplicate daily challenges, no double first-play bonus, streak not broken or double-counted. Tests in Tasks 2 and 3.
2. Player returns after N days away (1, 2, 10) with 0/1/2 freezes → exact streak outcome per rules, no panic on long gaps. Test in Task 2.
3. Same song replayed 10× in a day → XP keeps rising (25 % floor), never 0 for real play. Test in Task 1.
4. Database from before this step (step-4 data present, no progression tables) → migrates, silent achievement backfill grants no XP and no toasts, runs once only. Test in Task 4.
5. Events arriving during a song (achievement unlocked mid-run) → toast queued, LUMI show deferred until the song ends. Test in Task 5.

---

### Task 1: XP and levels (pure)

**Files:** Create `neothesia/src/progress/mod.rs`, `progress/xp.rs`, `progress/events.rs`; Modify `main_macroquad.rs` (mod).

**Interfaces (Produces):**
```rust
pub enum Feature { Lumi, Microphone, ImportedBank, Freeplay }
pub enum ProgressEvent {
    RunFinished { song_key: String, timed: bool, speed: f32, active_secs: f32, notes_played: u32, notes_hit: u32, accuracy: f32, max_streak: u32, perfect: bool, at_full_speed: bool, devices: Vec<Feature> },
    LessonFinished { course_id: String, lesson_id: String, stars: u8, previous_best: u8, is_review: bool, tags: Vec<String>, unit_completed: bool, course_completed: bool },
    TodayPracticeFinished,
    SectionImproved { song_key: String, section: (u32, u32) },
    Used { feature: Feature, secs: f32 },
    SongPlayedFirstTime { song_key: String },
}
pub struct XpLine { pub label: String, pub xp: u32 }
pub fn grind_factor(plays_today_before: u32) -> f32;            // 0,1,2 → 1.0; 3,4,5 → 0.5; ≥6 → 0.25
pub struct RunXpInput { pub song_key: String, pub timed: bool, pub active_secs: f32, pub notes_hit: u32 }
pub fn run_xp(run: &RunXpInput, plays_today_before: u32, first_run_today: bool) -> Vec<XpLine>;
pub fn counts_as_play(active_secs: f32) -> bool; // >= 30
pub fn lesson_xp(stars: u8, previous_best: u8, is_review: bool) -> Vec<XpLine>;
pub fn level_cost(level: u32) -> u32;                           // cost to go level → level+1
pub fn level_for(total_xp: u64) -> (u32 /*level*/, u32 /*xp into level*/, u32 /*cost of level*/);
pub fn is_exempt_key(song_key: &str) -> bool;                   // "lesson:" | "drill:"
```
- [ ] **Step 1: Failing tests:** `level_cost_curve` (1→100, 2→150, 18→950, 19→1000, 50→1000); `level_for_boundaries` (0→(1,0,100); 100→(2,0,150); 249→(2,149,150)); `run_xp_timed_vs_learn` (60 s timed, 40 hits → 6 + 2; same untimed → 3 + 2); `grind_floor_never_zero` (10 plays: 7th+ still > 0, = 25 %; Review Focus 3); `exempt_keys_full_xp`; `first_run_bonus_25`; `short_run_is_not_a_play` (helper `counts_as_play(active_secs) ` < 30 → false); `lesson_xp_only_new_stars` (best 1 → stars 3 = 40; review 1★ = +10).
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5:** Commit `feat(progress): xp and levels`.

### Task 2: Streaks (pure)

**Files:** Create `progress/streak.rs`.

**Interfaces (Produces):**
```rust
pub struct StreakState { pub current: u32, pub longest: u32, pub freezes: u8, pub earn_counter: u8, pub last_evaluated_day: Option<i64>, pub today_counted: bool }
pub enum StreakNote { FreezeEarned, FreezeUsed { day: i64 }, Reset, Milestone(u32) }
pub fn day_counts(active_secs_today: f32, practice_finished_today: bool) -> bool; // ≥ 300 s or practice
pub fn advance(state: &mut StreakState, counted_days: &BTreeSet<i64>, today: i64) -> Vec<StreakNote>; // evaluates days (last_evaluated_day, today]; today uncounted doesn't break
```
Milestones at 3, 7, 30, 100.
- [ ] **Step 1: Failing tests:** `consecutive_days_grow`; `today_not_yet_counted_keeps_streak`; `seven_days_earn_freeze_max_two`; `one_missed_day_uses_freeze`; `two_missed_one_freeze_resets`; `freeze_day_does_not_advance_counter`; `away_10_days_resets_once_no_panic` (Review Focus 2); `clock_backwards_no_change` (today < last_evaluated_day → no notes, state unchanged; Review Focus 1); `longest_kept_after_reset`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5:** Commit `feat(progress): forgiving daily streaks`.

### Task 3: Challenges (pure)

**Files:** Create `progress/challenges.rs`.

**Interfaces (Produces):**
```rust
pub enum ChallengeKind { PlayMinutes, FinishLessons, EarnStars, TodayPractice, AccuracyAtFull, ImprovePassage, RevisitSong, NoteStreak, LessonWithTag(String), WeekPracticeDays, WeekStars, WeekUnit, WeekImprove }
pub struct Challenge { pub id: String, pub kind: ChallengeKind, pub target: u32, pub progress: u32, pub reward: u32, pub day: i64 /*or week start*/, pub weekly: bool, pub done: bool }
pub struct ChallengeContext { pub level: u32, pub weak_tag: Option<String>, pub has_course_progress: bool, pub has_songs: bool }
pub fn daily_set(day: i64, ctx: &ChallengeContext, seed: u64) -> Vec<Challenge>;   // 3, rewards 50/75/100, deterministic for (day, seed)
pub fn weekly(week_start: i64, ctx: &ChallengeContext, seed: u64) -> Challenge;    // reward 300
pub fn week_start(day: i64) -> i64;                                                // Monday (day 0 = 1970-01-01 Thursday)
pub fn swap(set: &mut [Challenge], index: usize, ctx: &ChallengeContext, seed: u64) -> bool; // false if already swapped today or done
pub fn apply(ch: &mut Challenge, ev: &ProgressEvent, ctx_today: &DayTotals) -> bool; // returns true when it just completed
pub struct DayTotals { pub active_secs: f32, pub lessons: u32, pub new_stars: u32, pub practice_done: bool, pub week_days_counted: u32, pub week_stars: u32 }
pub fn should_regenerate(latest_generated_day: Option<i64>, today: i64) -> bool;  // only when today > latest
```
Targets per level band exactly as in the spec (e.g. PlayMinutes 10/15/20; AccuracyAtFull 85/90/95; NoteStreak 30/60/100).
- [ ] **Step 1: Failing tests:** `daily_three_distinct_kinds`; `rewards_by_position`; `targets_scale_with_band`; `weak_tag_gets_one_challenge`; `no_course_prefers_song_challenges`; `deterministic_for_day_and_seed`; `swap_once_per_day`; `play_minutes_progress_and_complete_once`; `revisit_song_needs_7_days`; `regenerate_only_forward` (Review Focus 1); `week_start_is_monday`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5:** Commit `feat(progress): daily and weekly challenges`.

### Task 4: Achievements, engine, storage, migration

**Files:** Create `progress/achievements.rs`, `progress/engine.rs`, `progress/store.rs`; Modify `song_library/database.rs` (migration: `progress_state`, `xp_events`, `streak_days(day, active_secs, practice_done)`, `challenge_state`, `achievement_state`, `weak_tag_snapshots`, `song_first_play(song_key, day)`; drop `achievements`, `challenges` tables); Delete `neothesia/src/achievements/`, `neothesia/src/challenges/`.

**Interfaces (Produces):**
```rust
pub enum AchGroup { Learning, Habit, Skill, Growth, Explorer }
pub struct AchievementDef { pub id: &'static str, pub group: AchGroup, pub name: &'static str, pub description: &'static str, pub hidden: bool, pub xp: u32, pub goal: Option<u32> /*countable*/ }
pub fn all_achievements() -> &'static [AchievementDef];                    // the spec's list, ~30
pub struct Stats { /* counters the rules need: lessons_finished, three_star_lessons, units_done, courses_done, reviews, songs_played, perfect_runs, best_note_streak, passages_improved, levels, freeze_used, practice_days_this_week, freeplay_secs, used: set of Feature, night_play, weak_tags_cleared, ... */ }
pub fn newly_unlocked(stats: &Stats, unlocked: &HashSet<&str>) -> Vec<&'static AchievementDef>;
pub fn progress_of(def: &AchievementDef, stats: &Stats) -> Option<(u32, u32)>;

pub enum Reward { Xp(XpLine), LevelUp(u32), Achievement(&'static AchievementDef), ChallengeDone(Challenge), Streak(StreakNote) }
pub struct Engine { .. }
impl Engine {
    pub fn open(db: &rusqlite::Connection, now_unix: i64, utc_offset_secs: i32) -> Result<Self>; // migrates; runs silent backfill once
    pub fn handle(&mut self, ev: ProgressEvent, now_unix: i64) -> Vec<Reward>;   // persists
    pub fn touch(&mut self, now_unix: i64) -> Vec<Reward>;                      // day rollover: streak advance + challenge regeneration
    pub fn swap_challenge(&mut self, index: usize, now_unix: i64) -> bool;
    pub fn snapshot(&self) -> ProfileSnapshot; // level, xp into level, cost, streak, longest, freezes, challenges, achievements(+progress), totals, 84-day calendar (day, active_secs, counted)
    pub fn record_weak_tags(&mut self, tags: &[String], notes_since: u32, now_unix: i64) -> Vec<Reward>;
}
```
- Silent backfill: derive Stats from existing `lesson_progress`, `runs` and `songs` data; unlock provable achievements with no XP, no Reward returned; flag stored so it runs once.
- `SongPlayedFirstTime` is derived inside `handle(RunFinished)` from `song_first_play`; callers needn't emit it.
- [ ] **Step 1: Failing tests (tempfile DB, fixed clock):** `achievements_list_shape` (~30, 5 groups, ids unique, hidden ≥ 3, xp ∈ {50,100,200,300}); `unlock_once`; `countable_progress` (7/10 songs); `engine_run_awards_xp_and_levels`; `engine_first_run_bonus_once_per_day` (two runs same day, and after clock moved back → bonus once; Review Focus 1); `engine_day_rollover_regenerates_and_advances_streak`; `engine_persists_across_reopen`; `migration_from_step4_db_backfills_silently` (pre-made DB with lesson_progress 3★ rows and 12 songs played → achievements unlocked, total XP 0, no rewards, second open does nothing; Review Focus 4); `weak_tag_cleared_unlocks`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5:** Commit `feat(progress): achievements, engine and storage`.

### Task 5: Wiring, toasts, menu, score screen, Profile, LUMI show

**Files:** Create `neothesia/src/progress/toasts.rs`, `neothesia/src/scene/profile_scene.rs`; Modify `context_macroquad.rs` (own the `Engine`), `common.rs` (`NeothesiaEvent::ShowProfile`), `main_macroquad.rs` (dispatch; draw toast layer over every scene; `touch` on scene changes), `scene/ply_scene.rs` (menu: level bar "N XP to level L+1", streak flame + count, Profile entry; score screen: XP lines + bar; emit `RunFinished` where the step-4 recorder saves a run, incl. quit-early runs ≥ 30 s), `scene/courses/` (emit `LessonFinished`, `TodayPracticeFinished`), coach (`SectionImproved` when a flagged section's last-3-timed-run error rate ≤ half its first flagged rate; `record_weak_tags` after analysis), sound import (`Used(ImportedBank)`), Freeplay (`Used(Freeplay)` with seconds), `lumi_driver/` (`celebrate()` ≤ 1.5 s rainbow sweep).

**Interfaces:** Consumes Tasks 1–4. Produces:
```rust
pub struct ToastQueue { .. } // push(Reward), update(now) -> Option<&Toast>; each toast 3 s; FIFO
pub fn toast_text(r: &Reward) -> Option<String>; // Xp lines produce no toast; "Level 7!", "Achievement: First Steps", "Challenge complete: Play 15 minutes", "Streak: 7 days", "Freeze earned", "Freeze used — streak safe", Reset → "New streak starts today"
pub struct CelebrationGate { .. } // request(); poll(song_playing: bool) -> bool  (true once, only when no song is playing)
```
- Profile screen per spec (level bar, streaks + freezes, 12-week calendar grid, challenges with progress + Swap, achievements grid by group with "???" for hidden locked, totals).
- [ ] **Step 1: Failing tests:** `toast_texts`; `toast_queue_fifo_3s`; `celebration_deferred_during_song` (Review Focus 5); `run_event_from_record` (pure builder from `RunRecord` + context → `ProgressEvent::RunFinished`, untimed/at_full_speed rules); `section_improved_rule`.
- [ ] **Step 2–4:** red, implement, green; clippy ≤ 275; UI compile-checked only.
- [ ] **Step 5:** Commit `feat: progression wiring, toasts, profile and celebrations`.

### Task 6: Final verification

- [ ] `cargo test --workspace`; clippy count; push `claude/vigilant-sagan-a7e961`.
