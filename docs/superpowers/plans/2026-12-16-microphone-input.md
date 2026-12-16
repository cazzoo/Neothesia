# Microphone Input Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Turn single notes heard through the microphone into note events that score like any keyboard, with calibration and a feedback guard.

**Architecture:** A pure `MonophonicDetector` (behind a `NoteDetector` trait) in `devices/src/mic/`; a cpal capture thread feeds it and emits `DeviceEvent::Midi` from a `DeviceKind::Microphone` device through the existing `DeviceManager` channel. The app subtracts calibrated latency, filters notes the game itself is sounding, and adds a Microphone entry plus a calibration screen.

**Tech Stack:** Rust 2024, cpal 0.17 (workspace), `pitch-detection` 0.3 (MIT/Apache-2.0), macroquad-ply UI.

**Spec:** `docs/superpowers/specs/2026-12-16-microphone-input-design.md`

## Global Constraints

- Single notes only; chords register only the strongest note. Detector behind `trait NoteDetector { fn process(&mut self, frame: &[f32]) -> Vec<DetectedNote>; }`.
- Analysis window ≈2048 samples at 44.1 kHz, 50 % hop (~23 ms); scale window to keep ~46 ms windows at other rates.
- NoteOn: same MIDI note stable for 2 consecutive windows with RMS above threshold, or an energy rise ≥ 6 dB on the current note (re-strike). NoteOff: RMS below threshold − 3 dB (hysteresis) or pitch change. Range MIDI 21–108. A4 = 440 Hz.
- Threshold = noise floor + 12 dB, adjusted by sensitivity ±12 dB.
- Calibration: 2 s silence → noise floor; 8 clicks at 80 BPM, play C4 (MIDI 60) on each; ignore first 2; latency = median offset; reject if < 5 onsets or spread (max − min of used offsets) > 80 ms.
- Scoring subtracts `latency_ms` for microphone events; scoring windows unchanged.
- Feedback guard: drop detected notes equal to a note the game's synth is sounding, during its sounding time + 150 ms.
- Microphone device: off by default; its Game sound defaults to off.
- `cargo test --workspace` green; `cargo clippy -p neothesia 2>&1 | grep -c warning` ≤ 291; `devices` clippy clean.
- Commit messages end with the session attribution lines given by the harness.

## Review Focus

1. No input device or microphone permission denied (macOS) → Microphone entry shows "unavailable: <reason>", nothing crashes. Test in Task 2.
2. 48 kHz vs 44.1 kHz input → same notes detected. Test in Task 1.
3. Slowly decaying sustained note → exactly one NoteOn and one NoteOff, no flicker near the threshold. Test in Task 1.
4. Harmonic-rich low note (A2) → detected as A2, not an octave up. Test in Task 1.
5. Calibration where the user plays nothing → "No notes heard — try again", previous calibration kept. Test in Task 4.

---

### Task 1: Monophonic detector (pure)

**Files:** Create `devices/src/mic/mod.rs`, `devices/src/mic/detector.rs`; Modify `devices/Cargo.toml` (`pitch-detection = "0.3"`), `devices/src/lib.rs`.

**Interfaces (Produces):**
```rust
pub struct DetectedNote { pub note: u8, pub on: bool, pub velocity: u8, pub offset_samples: usize }
pub trait NoteDetector: Send { fn process(&mut self, frame: &[f32]) -> Vec<DetectedNote>; }
pub struct DetectorConfig { pub sample_rate: u32, pub threshold_db: f32 }
pub struct MonophonicDetector { .. }
impl MonophonicDetector { pub fn new(cfg: DetectorConfig) -> Self; pub fn set_threshold_db(&mut self, db: f32); }
impl NoteDetector for MonophonicDetector { .. }   // frames of any length; buffers internally
pub fn rms_db(frame: &[f32]) -> f32;              // dBFS, silence → -120.0
pub fn freq_to_midi(hz: f32) -> Option<u8>;       // nearest, 21..=108 else None
```
- Velocity: map onset RMS from threshold..threshold+40 dB linearly to 1..127.
- Test signals generated in tests (no audio files): sine; "piano-like" = fundamental + harmonics 2–6 with amplitudes 1, 0.6, 0.4, 0.25, 0.15, 0.1 and exponential decay τ = 1.5 s; white noise via a simple LCG.

- [ ] **Step 1: Failing tests:** `freq_to_midi_basics` (440→69, 27.5→21, 4186→108, 20→None); `sine_notes_detected` (A3, C4, A4, C6 sines, 0.5 s each at −20 dBFS, threshold −50 → one NoteOn with right note each); `harmonic_rich_a2_not_octave_up` (Review Focus 4); `rates_44k_and_48k_agree` (Review Focus 2); `silence_and_noise_below_threshold_no_notes` (noise at −60 dBFS, threshold −50); `sustained_decay_single_on_off` (piano-like C4, 3 s, decays through threshold → exactly 1 on + 1 off; Review Focus 3); `restrike_same_note_two_ons` (two C4 strikes 0.4 s apart); `pitch_change_off_then_on` (C4 → E4 legato); `edges_a0_c8`.
- [ ] **Step 2:** `cargo test -p devices mic` → fails.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass; `cargo clippy -p devices --all-targets` clean.
- [ ] **Step 5:** Commit `feat(devices): monophonic microphone note detector`.

### Task 2: Microphone capture as a device

**Files:** Create `devices/src/mic/capture.rs`; Modify `devices/src/types.rs` (`DeviceKind::Microphone`), `devices/src/manager.rs`, `devices/src/lib.rs`, `devices/Cargo.toml` (cpal workspace dep), `neothesia-core/src/config/model.rs` + `config/mod.rs` (`KnownDeviceV1.mic: Option<MicSettingsV1>`, `#[serde(default)]`).

**Interfaces (Produces):**
```rust
pub struct MicSettings { pub input_device: Option<String>, pub latency_ms: f32, pub noise_floor_db: f32, pub sensitivity_db: f32 }
pub trait AudioCapture: Send { fn start(&mut self, device: Option<&str>, sink: Box<dyn FnMut(&[f32], u32 /*rate*/) + Send>) -> Result<(), String>; fn stop(&mut self); fn list_inputs(&self) -> Result<Vec<String>, String>; }
pub struct CpalCapture;                         // impl AudioCapture (mono mixdown)
impl<B: PortBackend> DeviceManager<B> {
    pub fn set_microphone(&mut self, capture: Option<Box<dyn AudioCapture>>, settings: MicSettings, enabled: bool);
    pub fn microphone_status(&self) -> MicStatus;   // Off | Running | Unavailable(String)
    pub fn microphone_level_db(&self) -> f32;       // last frame RMS, for the meter
    pub fn microphone_inputs(&self) -> Vec<String>;
}
pub struct MicSettingsV1 { pub input_device: Option<String>, pub latency_ms: f32 /*0*/, pub noise_floor_db: f32 /*-60*/, pub sensitivity_db: f32 /*0*/ }
```
- Microphone device id `"Microphone"`, kind `Microphone`, capabilities all false, listed by `devices()`; default settings `enabled: false, game_sound: false` (Global Constraints). Events emitted as `DeviceEvent::Midi { device: "Microphone", channel: 0, .. }` via the existing channel; NoteOffs for held notes on disable (reuse existing behaviour).
- Detector threshold = `noise_floor_db + 12 + sensitivity_db`.
- [ ] **Step 1: Failing tests** with a fake `AudioCapture` that replays generated frames: `mic_emits_note_events`; `mic_disabled_emits_nothing`; `mic_start_failure_is_unavailable` (fake start → Err("permission denied") → `MicStatus::Unavailable("permission denied")`, no panic; Review Focus 1); `mic_defaults_off_and_silent` (default settings enabled false, game_sound false); config `mic_settings_roundtrip` and old config without `mic` loads.
- [ ] **Step 2–4:** red, implement, green; clippy.
- [ ] **Step 5:** Commit `feat(devices): microphone as an input device`.

### Task 3: Game wiring — latency and feedback guard

**Files:** Create `neothesia/src/mic_filter.rs`; Modify `neothesia/src/device_routing.rs`, `neothesia/src/main_macroquad.rs`, `neothesia/src/midi_input_macroquad.rs` (start mic from config), `neothesia/src/scene/ply_scene.rs` (timing uses event time minus latency).

**Interfaces:**
- Consumes: Task 2 manager API and events.
- Produces:
```rust
pub struct SoundingNotes { .. }                 // notes the game's synth is sounding
impl SoundingNotes { pub fn note_on(&mut self, note: u8, now: f64); pub fn note_off(&mut self, note: u8, now: f64); pub fn is_guarded(&self, note: u8, now: f64) -> bool; } // sounding or released < 150 ms ago
pub fn timing_offset_secs(device_kind: DeviceKind, mic_latency_ms: f32) -> f64;   // Microphone → -latency/1000, else 0
```
- Every note sent to the synth (backing track + `to_synth` routes) updates `SoundingNotes`; microphone NoteOns with `is_guarded` true are dropped (and their NoteOffs). Scenes receive the microphone note with timing shifted by `timing_offset_secs` (add an optional time-offset parameter where the playing scene timestamps hits; keep `handle_midi_event` signature for other scenes).
- First time the microphone is enabled: toast "Tip: use headphones so the microphone only hears your piano".
- [ ] **Step 1: Failing tests:** `guard_drops_game_sounded_note`; `guard_expires_after_150ms`; `guard_ignores_other_notes`; `mic_offset_negative_latency`; `midi_offset_zero`.
- [ ] **Step 2–4:** red, implement, green; clippy ≤ 291.
- [ ] **Step 5:** Commit `feat: microphone latency compensation and feedback guard`.

### Task 4: Devices page entry and calibration

**Files:** Create `neothesia/src/mic_calibration.rs` (pure maths + state machine), `neothesia/src/scene/mic_calibration_scene.rs`; Modify `settings/pages/devices.rs`, `scene/mod.rs`, `common.rs` (`NeothesiaEvent::ShowMicCalibration`), `main_macroquad.rs`.

**Interfaces (Produces):**
```rust
pub enum CalibrationResult { Ok { latency_ms: f32, noise_floor_db: f32 }, NoNotes, TooInconsistent }
pub fn noise_floor(levels_db: &[f32]) -> f32;                       // median of levels
pub fn latency_from_onsets(clicks: &[f64], onsets: &[f64]) -> Result<f32, CalibrationResult>; // pairs each click (from 3rd) with nearest onset within ±300 ms
pub struct Calibration { .. }  // phases: Silence(2 s) → Clicks(8 @ 80 BPM) → Done(CalibrationResult); driven by update(now, level_db, mic_note_ons)
```
- Microphone card on the Devices page: input device dropdown (from `microphone_inputs`), level meter bar (from `microphone_level_db`, −60..0 dB), Enabled toggle, Sensitivity slider (−12..+12 dB), "Calibrate…" button, text "Delay 85 ms · noise −52 dB" or "Not calibrated", status "unavailable: <reason>" when `MicStatus::Unavailable`.
- Calibration scene: big instruction text per phase ("Stay quiet…", "Play C4 on every click (3/8)"), click = short synth note on a high pitch (MIDI 96) through the game's output — exclude MIDI 96 from detection during calibration; result screen with Accept / Retry. Accept saves `latency_ms` and `noise_floor_db`; Retry or Back keeps previous values. Messages: NoNotes → "No notes heard — try again"; TooInconsistent → "Timing too uneven — try again".
- [ ] **Step 1: Failing tests:** `noise_floor_median`; `latency_median_ignores_first_two` (clicks every 0.75 s, onsets at +90 ms ±10 → ≈90); `latency_rejects_few_onsets` (4 onsets → NoNotes; Review Focus 5); `latency_rejects_spread` (offsets spread 120 ms → TooInconsistent); `calibration_phases_progress` (state machine with simulated time).
- [ ] **Step 2–4:** red, implement, green; clippy ≤ 291. No display: state UI not viewed.
- [ ] **Step 5:** Commit `feat: microphone settings and calibration`.

### Task 5: Final verification

- [ ] `cargo test --workspace`; clippy counts per Global Constraints; push `claude/vigilant-sagan-a7e961`.
