# Piano Sound Banks Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Settings "Piano sound" page to import, pick, preview and tune piano banks (bank + preset + per-bank tone), applied without freezing, shared with Freeplay.

**Architecture:** A new `neothesia/src/sound/` module holds pure logic (bank catalogue, preset filter, tone maths, channel router) and a background bank loader. The oxisynth adapter in `output_manager/synth_backend.rs` gains events to swap fonts, select presets per channel, and apply tone, so switching never tears down the stream. Config gets a `SoundConfigV1` section migrated from `SynthConfigV2`.

**Tech Stack:** Rust 2024, oxisynth 0.1 (+ `sf3` feature), `soundfont` 0.1 (preset headers), cpal, macroquad-ply UI.

**Spec:** `docs/superpowers/specs/2026-12-16-piano-sound-design.md` (incl. "Builder-check answers")

## Global Constraints

- Bank sources: `Bundled` (`neothesia_core::utils::resources::default_sf2()` + its folder), `Imported` (`dirs::config_dir()/neothesia/banks/`), `Folder` (existing `soundfont_folders`). Extensions `.sf2`, `.sf3` (case-insensitive).
- Piano presets: GM programs 0–7 in bank 0 first, then names containing `piano|pno|grand|rhodes|keys` (case-insensitive), sorted by (bank, program); "Show all instruments" lists every preset.
- Tone defaults: Room = Small room, Touch = Normal, A4 = 440.0 Hz (range 430–450, step 1), Volume trim = 0 dB (range −12..+6). Tone is keyed by full bank path string.
- Room, Tuning, Volume apply to every channel and to both synth connections (song output and `keyboard_connection`). Touch applies to the player's keys only.
- Channel routing: index 9 = GM drums from whichever loaded font has bank 128; programs 0–7 or no program change yet → chosen (bank, preset) from chosen font; other programs → chosen font if it has (0, program), else bundled default font.
- Preview: channel index 15, ~3 s phrase (C4 E4 G4 C5 arpeggio at 0.25 s each, then C4+E4+G4+C5 chord 1.5 s, velocity 80); disabled while a song is playing or paused; stops on any player key.
- Migration: `velocity_enabled=false` → Touch Fixed, `true` → Normal; new installs Normal. `soundfont_path` → selection (preset = first piano preset). Missing selected file → use bundled default, keep config entry, UI shows `Missing: <file name>`.
- Remove only `Imported` banks (confirm first); never delete other files.
- No blocking file I/O or font parsing on the UI or audio thread; bank swap releases held notes first.
- `cargo test --workspace` green; `cargo clippy -p neothesia 2>&1 | grep -c warning` ≤ 291.
- Commit messages end with the session attribution lines given by the harness.

## Review Focus

1. Unreadable/corrupt bank file (in a folder or imported) → listed as `Unreadable: <name>`, cannot be selected, nothing panics (today `synth_backend.rs` unwraps). Tests in Tasks 1 and 4.
2. Bank with no piano preset (e.g. `sin_wave.sf2`) → shows all presets with "No piano found in this bank", selection still works. Test in Task 1.
3. Switching bank while keys are held or a song plays → no stuck notes. Test in Task 4.
4. Importing a file whose name already exists → saved as `name (2).sf2`, the existing file untouched. Test in Task 1.
5. Old config pointing to a deleted soundfont → bundled default used, `Missing: <name>` shown, entry kept. Test in Task 2.

---

### Task 1: Bank catalogue

**Files:** Create `neothesia/src/sound/mod.rs`, `neothesia/src/sound/bank.rs`; Modify `neothesia/src/main_macroquad.rs` (mod decl), `neothesia/Cargo.toml` (`soundfont = "0.1"` if not reachable via oxisynth).

**Interfaces (Produces):**
```rust
pub enum BankSource { Bundled, Imported, Folder }
pub enum BankFormat { Sf2, Sf3 }
pub struct PresetInfo { pub name: String, pub bank: u16, pub program: u16 }
pub struct BankEntry { pub path: PathBuf, pub name: String /*file stem*/, pub source: BankSource, pub format: BankFormat }
pub fn list_banks(bundled: Option<&Path>, imported_dir: &Path, folders: &[PathBuf]) -> Vec<BankEntry>; // bundled, imported, folders; de-dup by canonical path
pub fn read_presets(path: &Path) -> Result<Vec<PresetInfo>, String>;      // header-only parse; Err for non-soundfont
pub fn piano_presets(all: &[PresetInfo], show_all: bool) -> (Vec<PresetInfo>, bool /*piano_found*/);
pub fn imported_dir() -> PathBuf;
pub fn import_bank(src: &Path, dir: &Path) -> Result<PathBuf, String>;    // copy; "name (2).ext" on clash
pub fn remove_bank(entry: &BankEntry) -> Result<(), String>;             // Err unless Imported
```
Replace `output_manager::discover_soundfonts`/`SoundFontEntry` users with `list_banks` (Freeplay and Audio page switch in Task 5; keep the old fn until then if needed, delete in Task 5).

- [ ] **Step 1: Failing tests** (tempfile dirs; copy `sin_wave.sf2` from repo root via `env!("CARGO_MANIFEST_DIR")/../sin_wave.sf2`): `list_orders_sources_and_filters_ext` (bundled first, then imported, then folders; `.txt` ignored; `.SF2` accepted); `list_dedups_same_file`; `read_presets_sin_wave` (non-empty, names non-empty); `read_presets_garbage_is_err` (file with random bytes → Err; Review Focus 1); `piano_filter_gm_and_names` (input: (0,0,"Grand"),(0,40,"Violin"),(0,4,"EP"),(8,0,"Pno Bright") → piano list [(0,0),(0,4),(8,0)], found=true); `no_piano_returns_all` (only (0,40) → list [(0,40)], found=false; Review Focus 2); `import_renames_on_clash` (Review Focus 4); `remove_only_imported`.
- [ ] **Step 2:** `cargo test -p neothesia sound::bank` → FAIL.
- [ ] **Step 3:** Implement. `read_presets` reads only the RIFF `pdta/phdr` chunk (via `soundfont` raw parser or a minimal RIFF walker); skip the terminal `EOP` record.
- [ ] **Step 4:** Tests pass; clippy ≤ 291.
- [ ] **Step 5:** Commit `feat(sound): bank catalogue, preset listing and import`.

### Task 2: Sound config and migration

**Files:** Modify `neothesia-core/src/config/model.rs`, `neothesia-core/src/config/mod.rs`.

**Interfaces (Produces):**
```rust
pub enum RoomV1 { Dry, SmallRoom /*default*/, Hall }
pub enum TouchV1 { Soft, Normal /*default*/, Hard, Fixed }
pub struct ToneV1 { pub room: RoomV1, pub touch: TouchV1, pub a4_hz: f32 /*440*/, pub trim_db: f32 /*0*/ }
pub struct BankSelectionV1 { pub path: PathBuf, pub bank: u16, pub program: u16 }
pub struct SoundConfigV1 { pub selection: Option<BankSelectionV1>, pub tones: BTreeMap<String, ToneV1>, pub show_all_instruments: bool }
impl Config {
    pub fn sound(&self) -> &SoundConfigV1;
    pub fn bank_selection(&self) -> Option<&BankSelectionV1>;
    pub fn set_bank_selection(&mut self, sel: BankSelectionV1);
    pub fn tone_for(&self, bank_path: &Path) -> ToneV1;          // default when absent
    pub fn set_tone_for(&mut self, bank_path: &Path, tone: ToneV1); // clamps a4 430..=450, trim -12..=6
    pub fn touch(&self) -> TouchV1;                                // touch of the selected bank
}
pub fn resolve_selection(sel: Option<&BankSelectionV1>, exists: impl Fn(&Path)->bool, bundled: Option<PathBuf>) -> (Option<PathBuf> /*to load*/, Option<String> /*missing file name*/);
```
- Model gets `#[serde(default)] sound: Option<SoundConfigV1>`; on load with `sound == None`, build it from `SynthConfigV2`: selection from `soundfont_path` (bank 0, program 0 — Task 5 replaces with first piano preset when the page loads), touch from `velocity_enabled` per Global Constraints, stored as the tone of that path.
- Keep `velocity_enabled()` working (returns `touch() != Fixed`) so existing callers compile.
- [ ] **Step 1: Failing tests:** `sound_defaults`; `migrate_velocity_flag` (false→Fixed, true→Normal); `migrate_soundfont_path_to_selection`; `tone_clamps`; `tone_keyed_by_path` (two paths, same file name, independent); `resolve_missing_falls_back` (selected missing → bundled path + Some("old.sf2"); Review Focus 5); `old_config_without_sound_loads`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5:** Commit `feat(config): sound settings with migration`.

### Task 3: Tone maths and channel router (pure)

**Files:** Create `neothesia/src/sound/tone.rs`, `neothesia/src/sound/router.rs`.

**Interfaces (Produces):**
```rust
pub struct ReverbSetting { pub roomsize: f32, pub damp: f32, pub width: f32, pub level: f32 }
pub fn reverb_for(room: RoomV1) -> ReverbSetting;   // Dry: level 0.0; SmallRoom: the current hard-coded values (0.5,0.3,0.8,0.7); Hall: larger roomsize & level (builder picks, roomsize > 0.8)
pub fn apply_touch(touch: TouchV1, vel: u8) -> u8;  // 0 stays 0; Fixed → 90; Soft/Hard are monotonic curves (Soft ≥ Normal ≥ Hard for 1..=126), Normal = identity; result 1..=127
pub fn tuning_table(a4_hz: f32) -> [f64; 128];      // cents per key for oxisynth Tuning: 100*key + 1200*log2(a4/440)
pub fn trim_gain(db: f32) -> f32;                   // 10^(db/20)

pub enum FontPick { Chosen, Default }
pub struct ProgramTarget { pub font: FontPick, pub bank: u32, pub program: u32 }
pub struct ChannelRouter { .. }
impl ChannelRouter {
    pub fn new(chosen: (u16,u16), chosen_has: Box<dyn Fn(u16,u16)->bool + Send>) -> Self; // chosen_has(bank, program): does the chosen font have it
    pub fn reset(&mut self) -> Vec<(u8, ProgramTarget)>;          // initial target for all 16 channels
    pub fn program_change(&mut self, ch: u8, program: u8) -> ProgramTarget;
}
```
Routing rules are the Global Constraints' "Channel routing" line; channel 15 is reserved for preview and always targets the chosen preset.
- [ ] **Step 1: Failing tests:** `reverb_dry_silent`; `reverb_small_matches_previous`; `touch_identity_normal`; `touch_order_soft_normal_hard`; `touch_fixed_90_and_zero_stays_zero`; `tuning_440_is_identity` (key 69 = 6900.0); `tuning_432_shift` (key 69 ≈ 6900 − 31.77); `trim_gain_values` (0→1.0, −6≈0.501); `router_initial_all_chosen_except_drums`; `router_piano_program_goes_chosen`; `router_violin_from_chosen_if_present`; `router_violin_falls_back_default`; `router_drums_channel_fixed`.
- [ ] **Step 2–4:** red, implement, green.
- [ ] **Step 5:** Commit `feat(sound): tone maths and channel router`.

### Task 4: Synth engine — background load, swap, routing, tone, preview

**Files:** Create `neothesia/src/sound/loader.rs`; Modify `neothesia/src/output_manager/synth_backend.rs`, `neothesia/src/output_manager/mod.rs`, `neothesia/Cargo.toml` (oxisynth `features = ["sf3"]` via workspace `Cargo.toml`), `neothesia/src/context_macroquad.rs`.

**Interfaces:**
- Consumes: Task 1 `BankEntry`, Task 2 `ToneV1`/`resolve_selection`, Task 3 everything.
- Produces:
```rust
pub struct BankLoader { .. }                    // worker thread
impl BankLoader {
    pub fn request(&mut self, path: PathBuf);   // newest request wins; older results discarded
    pub fn poll(&mut self) -> Option<(PathBuf, Result<LoadedBank, String>)>;
}
pub struct LoadedBank { /* parsed oxisynth::SoundFont(s) ready to send, one per synth connection if SoundFont isn't Clone */ }
pub enum SynthEvent { SetGain(f32), Midi(oxisynth::MidiEvent), SwapBank(Box<..>, (u16,u16)), SetTone { reverb: ReverbSetting, tuning: [f64;128], trim: f32 }, SelectPreset(u16,u16), PreviewOn/Off .. }
impl OutputManager {
    pub fn apply_bank(&mut self, bank: LoadedBank, preset: (u16,u16));   // to song + keyboard connections; stop_all first
    pub fn apply_tone(&mut self, tone: &ToneV1);
    pub fn preview(&mut self, bank: Option<LoadedBank>, preset: (u16,u16)); // plays the phrase on ch 15
    pub fn stop_preview(&mut self);
}
pub fn swap_sequence(held: &[u8]) -> Vec<SynthCmd>;   // pure: NoteOff for held + AllNotesOff(all ch) precede SwapBank
```
- The audio callback must drain all pending events each callback, not one per sample, and never block. Font load failure at startup: log, keep the stream with the bundled default (no `unwrap` on load).
- `ProgramChange` from songs goes through `ChannelRouter`; synth uses `select_program(ch, font_id, bank, program)`.
- The preview phrase is scheduled by time from the main loop (`OutputManager::update(now)`), not by sleeping.
- `switch_soundfont` and stream teardown on bank change are removed.
- [ ] **Step 1: Failing tests:** `swap_sequence_releases_held_first` (Review Focus 3); `loader_newest_request_wins` (request A then B → only B delivered); `loader_garbage_is_err` (Review Focus 1); `loader_sin_wave_ok`; `preview_schedule_notes` (pure schedule function returns the 4+4 events with the times in Global Constraints).
- [ ] **Step 2–4:** red, implement, green; `cargo build --workspace` and, if it compiled at plan start, `cargo build -p neothesia --no-default-features --features fluid-synth` still compiles (fluidlite path ignores new events).
- [ ] **Step 5:** Commit `feat(sound): background bank swap, routing, tone and preview`.

### Task 5: Piano sound page, Freeplay and cleanup

**Files:** Create `neothesia/src/settings/pages/piano_sound.rs`; Modify `settings/navigation.rs` (`SettingsTab::PianoSound`, label "Piano sound", after Audio), `settings/pages/mod.rs`, `settings/interaction.rs`, `scene/ply_settings.rs`, `settings/pages/audio.rs` (remove soundfont section and Buffer Size dropdown; mixer stays), `settings/pages/midi.rs` (velocity toggle → shows Touch, or removed in favour of Piano sound page), `scene/ply_scene.rs` (Freeplay uses `list_banks` + config selection), `device_routing.rs`/keyboard path (apply `apply_touch` to player NoteOn velocity before the synth), `output_manager/mod.rs` (delete `discover_soundfonts`, `SoundFontEntry`).

**Interfaces:** Consumes Tasks 1–4. Produces pure helpers:
```rust
pub fn bank_row_label(entry: &BankEntry, state: BankRowState) -> String; // "Name", "Name · Loading…", "Unreadable: Name", "Missing: Name"
pub fn room_label(RoomV1) -> &'static str; pub fn touch_label(TouchV1) -> &'static str;
pub fn next_room(RoomV1) -> RoomV1; pub fn next_touch(TouchV1) -> TouchV1;
```
Page layout (existing GlassPanel/slider/dropdown styles): left column bank list (source tag Bundled/Imported/Folder, Import… button opens a file dialog filtered to sf2/sf3, Remove on Imported rows with a confirm step, Add folder / folder list moved here from Audio); right column presets of the highlighted bank (piano list or "No piano found in this bank" + all; "Show all instruments" toggle), Preview button, then Tone: Room selector, Touch selector, Tuning slider (430–450, label "A4 = 440 Hz"), Volume slider (−12..+6 dB). Selecting a preset saves selection, requests load, shows Loading… until applied. Preset lists are read on a worker (cache by path) — never on the UI thread.
- Freeplay previous/next walk the flattened (bank, first piano preset) list from `list_banks`, update the same config selection, and use the loader.
- [ ] **Step 1: Failing tests:** `row_labels`; `room_touch_cycle`; `freeplay_next_bank_wraps` (pure helper over a list); `touch_applied_to_player_velocity` (routing helper with Touch Soft raises vel 40).
- [ ] **Step 2–4:** red, implement, green; clippy ≤ 291. No display: UI compile-checked only.
- [ ] **Step 5:** Commit `feat: piano sound settings page`.

### Task 6: Final verification

- [ ] `cargo test --workspace`; fluid-synth build as in Task 4; clippy count; push `claude/vigilant-sagan-a7e961`.
