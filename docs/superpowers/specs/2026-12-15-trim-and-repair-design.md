# Step 1 — Trim and repair (design)

## Intent
Sonicthesia is becoming a piano-learning rhythm game (desktop Rust client + separate Rust server). Before adding features, remove duplicated/dead code and fix features that look finished but don't work, keeping game logic independent of the renderer so a later move away from macroquad stays cheap.

## Roadmap context
1. Trim & repair (this doc) · 2. Hardware (LUMI BLE, any MIDI, audio-input discovery) · 3. Sound banks · 4. Courses (UI framework decided here) · 5. Progression (challenges, achievements, streaks, XP) · 6. Community server & library · 7. Editor + paid AI transcription.

## Goals
- Remove dead duplicates:
  - `render/ply/{keyboard,guidelines,note_labels,renderer,macroquad_renderer}.rs` and tests that only cover them
  - `render/ply/effects.rs` (unused; live effects are `effects/mod.rs`)
  - `input_manager/`, `input_stubs.rs` (stub), the unreferenced `PlySongLibraryScene`
  - `neothesia-image` crate, empty `lib.rs`, `icons.rs` if unused
- Remove stale docs: `plans/`, `.sisyphus/`, `docs/PLY_*`, `docs/ply_*`, `docs/UNIFIED_INPUT_SYSTEM.md`, root `TODO.md`, `LUMI_PLAN.md`, `LUMI_STATUS.md`, `GAMIFICATION_PLAN.md`, `COLLABORATIVE_LIBRARY_PLAN.md`, `agent.md`.
- Repair:
  - scan configured song folders into the library DB at startup
  - persist score + play stats when a song ends
  - pass the chosen Learn/Practice/Play `SessionConfig` into the playing scene (currently discarded at `main_macroquad.rs:82`)
  - move library / song-selected pages out of `settings/`
  - fix README (no wgpu feature exists)

## Non-goals
New features, visual changes, renderer/framework change, LUMI wiring.

## Kept on purpose (unwired, used later)
`lumi_controller.rs` (step 2), `achievements/`, `challenges/`, `learning/` + their DB tables (step 5), `neothesia-ai` (step 7).

## Approaches
Single sensible approach: in-place trim of the existing workspace. Rewrite-from-scratch was rejected (loses working waterfall, scoring, synth, MIDI hot-plug); deferring the trim until the framework decision was rejected (the dead code obscures what any later step touches).

## Done when
`cargo build`, `cargo clippy` (no new warnings), `cargo test` pass; new tests cover folder scan, score persistence, and mode pass-through.

## Left to the builder
Exact module layout for relocated pages; how scan runs (blocking at startup vs background task) as long as the UI stays responsive.
