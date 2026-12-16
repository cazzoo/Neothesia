# Step 3 — Piano sound banks (design)

## Intent
Players choose and shape how the piano sounds. A good, personal piano sound makes practice more pleasant, which serves the primary goal: helping people learn and keep playing. Banks shared by the community come later (step 6); this step makes banks manageable locally and leaves a clean seam for downloads.

## Today
- Banks are `.sf2` files found in user-added folders (`SynthConfigV2.soundfont_folders/index/path`), listed by `output_manager::discover_soundfonts`, chosen in Settings → Audio and separately in Freeplay (`PlyFreeplayScene` keeps its own list).
- Switching a bank tears down and rebuilds the synth output (`OutputManager::switch_soundfont`), stalling the UI while 17 MB loads.
- Always the first preset of the bank; reverb/chorus hard-coded in `synth_backend.rs` (`oxisynth_adapter`); a "Buffer Size" dropdown on the Audio page does nothing.
- Mixer (master / song / keyboard gain) and velocity on/off exist and stay.
- Bundled: `default.sf2` (17 MB, GM set) and `sin_wave.sf2` (test tone).
- oxisynth 0.1 can list presets (`Preset::name/banknum/num`), select bank/program per channel, set reverb/chorus params, set per-channel tuning, and read `.sf3` behind its `sf3` feature (lewton).

## Goals
1. One **Piano sound** page in Settings (replaces the soundfont part of the Audio page; mixer stays on Audio).
2. **Bank list**: bundled banks + banks in the game's own bank folder + user folders. **Import…** copies a file into the game's bank folder (`<data dir>/banks/`); **Remove** deletes imported banks only (with confirm); folder banks can only be hidden by removing their folder.
3. Each bank lists its **piano presets** (GM programs 0–7 first, then any preset whose name contains "piano"/"pno"/"grand"/"rhodes"/"keys", case-insensitive; a toggle "Show all instruments" reveals the rest). Selecting chooses bank + preset.
4. **Preview** button on the hovered/selected entry plays a short built-in phrase (C major arpeggio up + chord, ~3 s) with that bank/preset, without changing the selection.
5. **Per-bank tone**, saved per bank file name: Room (Dry / Small room / Hall → reverb presets), Touch (Soft / Normal / Hard / Fixed velocity curve), Tuning (A4 430–450 Hz, step 1), Volume (bank trim −12..+6 dB). Defaults: Small room, Normal, 440, 0 dB.
6. **Who uses the chosen piano**: the player's own keys always; song channels whose program is GM piano (0–7) or that never send a program change. Other song channels keep their GM instrument; if the chosen bank lacks that program, the bundled `default.sf2` supplies it (both loaded; chosen bank first).
7. **No freeze when switching**: load the new bank on a worker thread, swap into the running synth when ready; held notes released; UI shows "Loading…" on the entry.
8. **One list everywhere**: Freeplay's previous/next bank buttons walk the same list and update the same selection.
9. Formats: `.sf2` and `.sf3` (enable oxisynth `sf3`).
10. Remove the dead Buffer Size dropdown.

## Non-goals
- Downloading/sharing banks (step 6). Keep a `BankSource { Bundled, Imported, Folder }` so a `Downloaded` source can be added.
- SFZ, physical-modelling or sample-recording engines.
- Per-song bank choice; EQ/brightness controls.
- The fluidlite engine variant (feature `fluid-synth`) only needs to keep compiling; new controls target oxisynth (default build).

## Anti-goals
- Any change that adds audible latency to the player's keys or stalls frames.
- Losing a user's previous soundfont selection/folders on upgrade (migrate `SynthConfigV2`).
- Deleting files the game did not import.

## Constraints
- Rust workspace, macroquad-ply UI, existing settings page patterns (`settings/pages/*`, `SettingsInteraction`).
- Config: new versioned section, serde defaults, old configs load.
- Tests: pure logic (preset filtering, migration, velocity curves, reverb mapping, tuning table, list merge) unit-tested; no display in CI container, so UI compile-checked only.
- `cargo test --workspace` green; clippy warning count for `neothesia` must not rise (baseline 291).

## Approaches considered
- **A. Extend the current synth in place (chosen).** Keep oxisynth, add preset/tone control and background loading inside `synth_backend.rs`, new settings page. Smallest change, uses what works, oxisynth already has every knob needed.
- **B. New `sound` crate wrapping oxisynth.** Cleaner boundary and easier tests, but moves the audio path (risk of regressions in step-2 feedback guard / keyboard routing) for little user gain now. Could follow later if step 6 needs it.
- **C. Switch engine (e.g. rustysynth).** Better sound quality in some banks, but rewrites working code and loses fluidlite parity; not justified without a quality complaint.
User approved the design built on A.

## Left to the builder
- Exact reverb/chorus parameter values per Room option, velocity curve shapes (Touch), and the dB→gain mapping.
- Where the data dir is (reuse whatever the app uses for its DB/config).
- How the worker-loaded `SoundFont` is handed to the audio thread (message over the existing `SynthEvent` channel is the expected route).
- UI layout of the page within existing component styles.

## Builder-check answers (calls made by the designer; user may override)
1. **One synth, fonts stacked** (chosen bank first, `default.sf2` behind it). Room, Tuning and Volume apply to the whole sound — a room is the room everyone plays in, and one tuning keeps the song in tune with itself. If the keyboard uses its own synth output (`OutputManager::keyboard_connection`), it gets the same bank, preset and tone.
2. **Channel mapping by intercepting `ProgramChange`** in the synth adapter: per-channel state, reset on song start/stop; programs 0–7 and "no program change yet" → chosen bank+preset; channel 10 (index 9) stays the GM drum kit from whichever font has bank 128; everything else → its GM program. The player's keys use the chosen preset on their channel.
3. **Touch applies to the player's keys only** (song velocities are authored). Touch replaces the old velocity on/off toggle; migration: `velocity_enabled = false` → Fixed, `true` → Normal. New installs default to Normal.
4. **Tuning applies to every channel** (see 1).
5. **Preview** plays on reserved channel 16 (index 15) of the running synth through the current output; a previewed bank that isn't loaded is loaded in the background, added to the stack for the preview, and removed afterwards. Preview is disabled while a song is playing or paused, and stops if the player presses a key.
6. **Migration**: `soundfont_folders` keep their meaning (user folders). A saved selection pointing to a missing file falls back to bundled `default.sf2`, keeps the old entry in config, and the page shows "Missing: <name>" so nothing is silently forgotten.
7. **Per-bank tone keyed by full path** (bundled/imported banks by file name inside their folder), so same-named banks in different folders don't collide.
8. **`.sf3`**: enable oxisynth's `sf3` feature (adds `lewton`, MIT/Apache-2.0, pure Rust). Verified by compiling plus a load test only if a small free `.sf3` fixture can be generated or found with a compatible licence; otherwise compile-only, stated in the report.

## Post-review note
Song playback currently sends every waterfall note on channel 0 (the player's channel), so forwarding a song's ProgramChange events would turn the whole song and the player's keys into that instrument. Forwarding was removed; all song notes play on the chosen piano. Per-channel song instruments (goal 6, "other song channels keep their GM instrument") need playback to keep each note's original channel first — deferred. The router already supports it.
