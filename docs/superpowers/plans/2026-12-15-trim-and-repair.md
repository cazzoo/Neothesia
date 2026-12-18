# Trim and Repair Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Remove dead/duplicate code and stale docs, and make the song library, score saving and Learn/Practice/Play modes actually work.

**Architecture:** In-place changes to the `neothesia` binary crate (macroquad). Data logic stays in `song_library/` and `scoring/` with no macroquad imports, so it is unit-testable and survives a later UI-framework change.

**Tech Stack:** Rust 2024, macroquad-ply, rusqlite (bundled), midi-file.

**Spec:** `docs/superpowers/specs/2026-12-15-trim-and-repair-design.md`

## Global Constraints

- No new features, no visual changes. Keep `lumi_controller.rs`, `achievements/`, `challenges/`, `learning/`, `neothesia-ai` (used by later steps).
- Every task ends with `cargo build` succeeding, `cargo test -p neothesia` fully passing, and no *new* clippy warnings in touched files (`cargo clippy -p neothesia 2>&1 | grep -c warning` must not increase vs. the previous task).
- Build deps on Linux: `libasound2-dev libudev-dev pkg-config libx11-dev libxi-dev libgl1-mesa-dev`.
- Commit messages end with the session attribution lines given by the harness.

## Review Focus

1. Re-scanning on every startup must not duplicate songs (same file → same row). Test in Task 5.
2. A corrupt / non-MIDI `.mid` file in a song folder must be skipped, not crash startup or the scan thread. Test in Task 5.
3. A configured song folder that no longer exists must be ignored. Test in Task 5.
4. Playing the last-opened song (started from the menu, not the library) must still save its score: it needs its `song_id` resolved by path. Test in Task 6.
5. Retrying from the score screen (R key / Retry) and resuming after Settings must keep the chosen mode, not fall back to `SessionConfig::default()`. Covered by Task 7 wiring; check manually in Task 7 Step 6.

---

### Task 1: Green, reliable test baseline

Baseline today: 4 DB tests fail when run in parallel (all share `/tmp/test_song_library.db`), and `scoring::live_score::tests::test_multiplier_effect` fails because the multiplier is applied *before* the streak is updated (10th consecutive Perfect scores 50, should be 100).

**Files:**
- Modify: `neothesia/Cargo.toml` (add `[dev-dependencies] tempfile = "3"`)
- Modify: `neothesia/src/song_library/database.rs` (tests module, `create_test_repo`)
- Modify: `neothesia/src/scoring/live_score.rs` (`on_note_hit`)

**Interfaces:**
- Produces: test helper `fn create_test_repo() -> (tempfile::TempDir, SqliteSongRepository)` in `database.rs` tests (TempDir must be kept alive by the caller). Later tasks' DB tests use the same pattern.

- [ ] **Step 1:** Record `cargo clippy -p neothesia 2>&1 | grep -c warning` as the baseline. Run `cargo test -p neothesia` and confirm exactly these 5 failures: `test_multiplier_effect`, `test_list_songs_with_sort`, `test_song_count`, `test_update_stats`, `test_remove_song`.
- [ ] **Step 2:** Change `create_test_repo` to create the DB inside a fresh `tempfile::tempdir()`; update all callers to `let (_dir, repo) = create_test_repo();`.
- [ ] **Step 3:** In `LiveScoreTracker::on_note_hit`, call `self.streak.update(quality)` before computing `points` so the hit that reaches a threshold earns the new multiplier. Do not change the test.
- [ ] **Step 4:** Run `cargo test -p neothesia` (parallel). Expected: all pass. Run it 3 times to check the flakiness is gone.
- [ ] **Step 5:** Commit `test: isolate song DB tests and apply streak multiplier on the threshold hit`.

---

### Task 2: Remove dead code

Evidence of deadness is in the spec audit; re-verify each with `grep -rn` before deleting.

**Files:**
- Delete: `neothesia/src/render/ply/{keyboard,guidelines,note_labels,renderer,macroquad_renderer,effects}.rs` and any test in `render/ply/tests.rs` that only exercises them (delete the file if nothing remains)
- Delete: `neothesia/src/input_manager/`, `neothesia/src/icons.rs`, `neothesia/src/lib.rs`
- Delete: the `PlySongLibraryScene` struct, its impls and the `TopBarButton` helper if only it uses them (`scene/ply_scene.rs` ~379–736)
- Delete: workspace member `neothesia-image` (dir, `Cargo.toml` members + `[workspace.dependencies]`, and the dependency lines in `neothesia/Cargo.toml` and `neothesia-core/Cargo.toml`)
- Move: `neothesia/src/input_stubs.rs` → `neothesia/src/scene/focus.rs`; rename `UnifiedInputManager` → `FocusList`; delete its no-op methods (`priority`, `set_cursor_visibility_callback`, `get_priority`, `has_mouse_priority`, `has_keyboard_priority`) and the `InputPriority` type if unused after that
- Modify: `neothesia/src/main.rs`, `render/ply/mod.rs`, `scene/mod.rs`, `scene/ply_scene.rs` (`PlyMenuScene` uses `FocusList`)

**Interfaces:**
- Produces: `crate::scene::focus::{FocusList, FocusableElement, ElementType}` with methods `new`, `register_element`, `elements`, `set_focus`, `focused_index`, `focused_element` (same behaviour as today).

- [ ] **Step 1:** Delete/move the files above; fix `mod`/`use` lines until `cargo build` succeeds.
- [ ] **Step 2:** `cargo test -p neothesia` passes; test count drops only by tests of deleted code.
- [ ] **Step 3:** Run the app briefly (`timeout 5 cargo run` under `xvfb-run` if available, otherwise skip and say so) to confirm it starts.
- [ ] **Step 4:** Commit `refactor: remove dead renderers, input manager, old library scene and image crate`.

---

### Task 3: Remove stale docs, fix README

**Files:**
- Delete: `plans/`, `.sisyphus/`, `docs/PLY_*.md`, `docs/ply_*.md`, `docs/UNIFIED_INPUT_SYSTEM.md`, root `TODO.md`, `LUMI_PLAN.md`, `LUMI_STATUS.md`, `GAMIFICATION_PLAN.md`, `COLLABORATIVE_LIBRARY_PLAN.md`, `agent.md`
- Modify: `README.md` — replace the "Rendering Engine Options" section with one line: the game renders with macroquad, build with `cargo build`, list the Linux build deps from Global Constraints.

- [ ] **Step 1:** Delete, then `grep -rn "PLY_\|ply_migration\|LUMI_PLAN\|GAMIFICATION_PLAN" docs README.md .github` and fix any links (e.g. in `docs/.vitepress/config.mts`).
- [ ] **Step 2:** Commit `docs: remove stale plans and migration notes, fix README build section`.

---

### Task 4: Move library screens out of `settings/`

**Files:**
- Move: `neothesia/src/settings/pages/song_library.rs` → `neothesia/src/scene/library/list_page.rs`
- Move: `neothesia/src/settings/pages/song_selected.rs` → `neothesia/src/scene/library/selected_page.rs`
- Move: `PlyNewSongLibraryScene` (rename to `PlySongLibraryScene`) and `PlySongSelectedScene` from `scene/ply_scene.rs` → `neothesia/src/scene/library/mod.rs`
- Modify: `settings/pages/mod.rs`, `scene/mod.rs`, `main_macroquad.rs`; drop the `SessionConfig as SessionConfigData` alias in `selected_page.rs` (use `SessionConfig`).

**Interfaces:**
- Produces: `crate::scene::library::{PlySongLibraryScene, PlySongSelectedScene}`; `PlySongLibraryScene::new(song: Option<Song>) -> Self` and `load_songs(&mut self, ctx: &mut MacroquadContext)` unchanged.

- [ ] **Step 1:** Move and rename; `cargo build` and `cargo test -p neothesia` pass. Pure move: no logic changes.
- [ ] **Step 2:** Commit `refactor: move song library screens out of settings`.

---

### Task 5: Scan song folders at startup (background)

`SqliteSongRepository::scan_directories` and `SongScanner::index_directories` exist but nothing calls them.

**Files:**
- Modify: `neothesia/src/song_library/scanner.rs` (tests), `neothesia/src/song_library/database.rs` (tests)
- Create: `neothesia/src/song_library/background_scan.rs`
- Modify: `neothesia/src/context_macroquad.rs`, `neothesia/src/main_macroquad.rs`, `neothesia/src/scene/ply_scene.rs` (`PlyScene` trait), `neothesia/src/scene/library/mod.rs`

**Interfaces:**
- Consumes: `SqliteSongRepository::new(PathBuf)`, `SongRepository::scan_directories(&[PathBuf]) -> Result<usize>`, `Config::song_directories()`.
- Produces:
  - `pub struct BackgroundScan` with `pub fn start(db_path: PathBuf, dirs: Vec<PathBuf>) -> Self` (spawns a `std::thread`, opens its own repository) and `pub fn poll(&mut self) -> Option<Result<usize, String>>` (non-blocking, `Some` once).
  - `MacroquadContext.library_scan: Option<BackgroundScan>`, started in `MacroquadContext::new()`; `SqliteSongRepository::path(&self) -> &Path` accessor if the path isn't already exposed.
  - `PlyScene::on_library_updated(&mut self, _ctx: &mut MacroquadContext) {}` default no-op; `PlySongLibraryScene` overrides it to call `load_songs`.
  - Main loop: when `poll()` returns `Some(Ok(n))`, call `current_scene.on_library_updated`, and toast `"Library: {n} songs indexed"`; on `Err(e)` log a warning and toast `"Library scan failed"`.

- [ ] **Step 1: Write failing tests** in `scanner.rs` tests (use `tempfile`, copy repo-root `test.mid` via `concat!(env!("CARGO_MANIFEST_DIR"), "/../test.mid")`):
  - `index_adds_midi_files`: dir with `a.mid` → `summary.songs_added == 1`, `repo.song_count() == 1`.
  - `rescan_does_not_duplicate`: index the same dir twice → `song_count() == 1`.
  - `corrupt_midi_is_skipped`: dir with `bad.mid` containing `b"not midi"` and a valid `a.mid` → `songs_skipped == 1`, `song_count() == 1`, no panic.
  - `missing_dir_is_ignored`: dirs `[nonexistent, valid]` → `song_count() == 1`.
  - In `background_scan.rs`: `background_scan_reports_count`: `start(db, vec![dir])`, poll in a loop with 10 ms sleeps up to 5 s → `Some(Ok(1))`.
- [ ] **Step 2:** Run `cargo test -p neothesia song_library` → the background test fails to compile; note which scanner tests already pass (they pin existing behaviour; fix the scanner only if one fails).
- [ ] **Step 3:** Implement `BackgroundScan` (thread + `std::sync::mpsc`), the trait hook, context field and main-loop polling as above.
- [ ] **Step 4:** `cargo test -p neothesia` passes.
- [ ] **Step 5:** Commit `feat: index song folders in the background at startup`.

---

### Task 6: Save scores and play stats when a song ends

`save_high_score` and `update_stats` exist but are never called. Songs started from the menu (last-opened song) have `song_id == None`.

**Files:**
- Create: `neothesia/src/song_library/results.rs`
- Modify: `neothesia/src/song_library/database.rs` (trait + impl + tests), `neothesia/src/song_library/mod.rs`, `neothesia/src/song.rs` (`from_env_macroquad`), `neothesia/src/main_macroquad.rs` (`ShowScore` arm)

**Interfaces:**
- Consumes: `SongRepository::{save_high_score, update_stats, get_best_score}`, `crate::scoring_data::ScoreData`.
- Produces:
  - `SongRepository::find_song_id_by_path(&self, path: &Path) -> Result<Option<i64>>` (matches the stored `file_path`).
  - `pub fn record_result(repo: &dyn SongRepository, song_id: i64, score: &ScoreData) -> Result<()>` in `results.rs`: calls `save_high_score(song_id, score.score, score.accuracy, score.max_streak, score.stars, score.perfect_count, score.good_count, score.okay_count, score.missed_notes as u32)` then `update_stats(song_id, Some(score.accuracy as f32))`.
  - `Song::from_env_macroquad` sets `song_id` via `find_song_id_by_path` when the song came from the last-opened path.
  - `ShowScore` arm: if `song.song_id` is `Some(id)`, call `record_result`; on error log a warning (never block the score screen); if `None`, log at info.

- [ ] **Step 1: Write failing tests** in `results.rs` (temp repo, upsert one song from `test.mid` metadata):
  - `record_result_saves_high_score`: record a `ScoreData { score: 1234, accuracy: 87.5, stars: 3, max_streak: 20, .. }` → `get_best_score(id)` returns score 1234, stars 3.
  - `record_result_updates_play_count`: record twice → `get_song(id)` play count is 2.
  - In `database.rs`: `find_song_id_by_path_matches_upserted_song` → `Some(id)`; unknown path → `None`.
- [ ] **Step 2:** Run → fails (missing functions).
- [ ] **Step 3:** Implement the interfaces above.
- [ ] **Step 4:** `cargo test -p neothesia` passes.
- [ ] **Step 5:** Commit `feat: save scores and play stats at the end of a song`.

---

### Task 7: Pass the chosen Learn/Practice/Play mode into the game

`main_macroquad.rs` matches `StartSession { song, config: _ }`; menu Play and score-screen Retry send `SessionConfig::default()`; the playing scene overwrites its speed from the global config every frame (`ply_scene.rs` ~2168).

**Files:**
- Modify: `neothesia/src/common.rs` (new `PlaybackSettings`), `neothesia/src/context_macroquad.rs`, `neothesia/src/main_macroquad.rs`, `neothesia/src/scene/ply_scene.rs`

**Interfaces:**
- Consumes: `SessionConfig { mode, speed, .. }`, `SessionConfig::for_mode`.
- Produces:
  - `pub struct PlaybackSettings { pub speed: f32, pub wait_mode: bool }` and `impl From<&SessionConfig> for PlaybackSettings`. Values (my call, from existing `for_mode`): Learn → `wait_mode: true`, speed from config (0.75 by default); Practice → `wait_mode: false`, speed from config; Play → `wait_mode: false`, `speed: 1.0` regardless of config.
  - `MacroquadContext.session: SessionConfig` (default `SessionConfig::default()`), set by the `StartSession` handler.
  - `PlyPlayingScene::new(song: Song, session: &SessionConfig) -> Self` and `new_resumed(song, resume_time, session: &SessionConfig)`; initial `speed_multiplier` / `wait_mode` from `PlaybackSettings`. Up/Down keys change `self.speed_multiplier` only (no longer read back from `ctx.config` each frame).
  - Menu Play, score-screen R/Retry, `ResumePlay` and `ResumeFromSettings` use `ctx.session.clone()` instead of `SessionConfig::default()`.
- Not in this step: hand selection, difficulty, fingering (stored, applied in later steps).

- [ ] **Step 1: Write failing tests** in `common.rs`:
  - `learn_mode_enables_wait`: `PlaybackSettings::from(&SessionConfig::for_mode(PlayMode::Learn))` → `wait_mode == true`, `speed == 0.75`.
  - `practice_mode_keeps_speed`: Practice with `speed = 0.5` → `speed == 0.5`, `wait_mode == false`.
  - `play_mode_forces_full_speed`: Play with `speed = 0.5` → `speed == 1.0`, `wait_mode == false`.
- [ ] **Step 2:** Run → fails to compile.
- [ ] **Step 3:** Implement as above.
- [ ] **Step 4:** `cargo test -p neothesia` passes.
- [ ] **Step 5:** `grep -rn "SessionConfig::default()" neothesia/src` → only the `Default` impl and `MacroquadContext::new`.
- [ ] **Step 6:** If a display is available (`xvfb-run`), start the app, choose Learn on a song, confirm wait mode shows as on. Otherwise state that this was not checked manually.
- [ ] **Step 7:** Commit `feat: apply the chosen play mode in the game`.

---

### Task 8: Final verification

- [ ] `cargo build`, `cargo test` (workspace), `cargo clippy -p neothesia` warning count ≤ the count recorded in Task 1 Step 1.
- [ ] `git status` clean; push `claude/vigilant-sagan-a7e961`.
