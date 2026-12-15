# Devices Layer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Use every connected keyboard at once, with per-device Enabled / Game sound settings on a new Devices settings page, and keep incoming SysEx for the LUMI work in step 2b.

**Architecture:** New workspace crate `devices` (no macroquad, no neothesia-core dependency) holds device types, the `DeviceManager` state machine and a `PortBackend` trait; a midir backend is production, a fake backend drives all tests. The `neothesia` app adapts it in `midi_input_macroquad.rs` (keeps pressure tracking), routes events to scenes and the synth, and stores per-device settings in the existing RON config.

**Tech Stack:** Rust 2024, midir 0.10 (via workspace), midly (via `midi-file`), serde/ron config, macroquad-ply UI.

**Spec:** `docs/superpowers/specs/2026-12-15-devices-layer-design.md`

## Global Constraints

- `devices` crate must not depend on macroquad, ply-engine or neothesia-core.
- Classification: port name contains "lumi" (case-insensitive) → `DeviceKind::Lumi` with `Capabilities { lights: true, pressure: true }`; otherwise `DeviceKind::Midi` with both false.
- Defaults for a newly seen device: `enabled = true`, `game_sound = true`; except name contains "Through" (case-sensitive substring, Linux loopback) → `enabled = false`.
- Migration: if legacy `DevicesConfigV1.input` is `Some(name)`, the device with that name starts `enabled = true` even if other rules say off; legacy field is no longer read after that.
- Hot-plug polling interval: 1 s.
- NoteOn with velocity 0 is delivered as NoteOff (as today).
- `cargo build`, `cargo test` pass; `cargo clippy -p neothesia 2>&1 | grep -c warning` ≤ 307; `cargo clippy -p devices` adds no warnings.
- Commit messages end with the session attribution lines given by the harness.

## Review Focus

1. Keyboard unplugged (or disabled) while keys are held → stuck notes. Expected: the manager emits NoteOff for that device's held notes before `Disconnected`. Test in Task 1.
2. Two identical keyboards (same port name) → must be two devices, not one. Expected: ids `"<name>"` and `"<name> #2"`. Test in Task 1.
3. A port that fails to open (busy on Windows) → no crash, no `Connected`, retried only when the port list changes. Test in Task 1.
4. Old config file with no device list → loads with defaults, and legacy `input` migrates. Test in Task 2.
5. Notes from a device with Game sound off must still score but never reach the synth. Test in Task 3.

---

### Task 1: `devices` crate — types, manager, backends

**Files:**
- Create: `devices/Cargo.toml`, `devices/src/lib.rs`, `devices/src/types.rs`, `devices/src/manager.rs`, `devices/src/backend.rs` (trait + `MidirBackend`), `devices/src/fake.rs` (`#[cfg(test)]` or `pub` behind a `test-util` feature)
- Modify: root `Cargo.toml` (members + `[workspace.dependencies] devices = { path = "./devices" }`)

**Interfaces (Produces):**
```rust
pub struct DeviceId(pub String);               // Clone, Eq, Hash, Debug, Display
pub enum DeviceKind { Midi, Lumi }
pub struct Capabilities { pub lights: bool, pub pressure: bool }
pub struct DeviceInfo { pub id: DeviceId, pub name: String, pub kind: DeviceKind, pub capabilities: Capabilities }
pub struct DeviceSettings { pub enabled: bool, pub game_sound: bool }   // Clone, Copy, PartialEq, Debug
pub enum DeviceEvent {
    Connected(DeviceInfo),
    Disconnected(DeviceId),
    Midi { device: DeviceId, channel: u8, message: midly::MidiMessage },
    SysEx { device: DeviceId, bytes: Vec<u8> },   // full message incl. F0..F7
}
pub fn classify(name: &str) -> (DeviceKind, Capabilities);
pub fn default_settings(name: &str, legacy_input: Option<&str>) -> DeviceSettings;

pub trait PortBackend {
    fn list_inputs(&mut self) -> Vec<String>;
    /// Opens `port_name`; raw MIDI byte messages go to `sink` tagged with `id`.
    fn open(&mut self, port_name: &str, id: DeviceId, sink: std::sync::mpsc::Sender<(DeviceId, Vec<u8>)>)
        -> Result<Box<dyn PortHandle>, String>;
}
pub trait PortHandle: Send {}                  // dropping it closes the port
pub struct MidirBackend;                       // impl PortBackend via midi_io / midir

pub struct DeviceManager<B: PortBackend> { .. }
impl<B: PortBackend> DeviceManager<B> {
    pub fn new(backend: B, settings: HashMap<DeviceId, DeviceSettings>, legacy_input: Option<String>) -> Self;
    /// Rescans ports if ≥1 s since last scan (or first call), opens/closes per settings,
    /// drains raw messages, returns events in arrival order.
    pub fn poll(&mut self, now: std::time::Instant) -> Vec<DeviceEvent>;
    pub fn devices(&self) -> Vec<(DeviceInfo, DeviceSettings, bool /*connected*/)>; // includes remembered-absent ones
    pub fn settings(&self) -> &HashMap<DeviceId, DeviceSettings>;           // for persisting
    pub fn set_settings(&mut self, id: &DeviceId, s: DeviceSettings);        // applies on next poll
}
```
- Device ids: port name; the k-th duplicate (k ≥ 2) of the same name in one listing gets `"<name> #k"`.
- Raw → event parsing uses `midly::live::LiveEvent::parse`; channel messages → `Midi`, SysEx → `SysEx` (re-add `F0`/`F7` if midly strips them), anything else dropped.
- `devices` depends on `midi-io`, `midi-file` (for midly), `log`.

- [ ] **Step 1: Write failing tests** in `manager.rs` using a fake backend whose port list, open failures and injected raw messages are controllable:
  - `classify_lumi_case_insensitive`: `classify("LUMI Keys BLOCK")` and `classify("lumi keys")` → `Lumi`, lights+pressure; `classify("Yamaha P-125")` → `Midi`, both false.
  - `default_settings_rules`: `"Midi Through Port-0"` → enabled false; `"Yamaha"` → enabled true, game_sound true; `default_settings("Midi Through Port-0", Some("Midi Through Port-0"))` → enabled true.
  - `connects_all_enabled_ports`: ports `["A","B"]` → first poll emits `Connected` for both; raw `[0x90,60,100]` on B → `Midi{device:"B",channel:0,NoteOn 60 vel 100}`.
  - `velocity_zero_is_note_off`: `[0x90,60,0]` → `NoteOff`.
  - `sysex_passthrough`: `[0xF0,0x00,0x21,0x10,0x77,0x01,0xF7]` → `SysEx` with those exact bytes.
  - `duplicate_names_get_suffix`: ports `["USB MIDI","USB MIDI"]` → ids `"USB MIDI"` and `"USB MIDI #2"`.
  - `hotplug_connect_disconnect`: poll at t0 with `["A"]`; port list becomes `["A","C"]`; poll at t0+0.5 s → no new events; poll at t0+1.1 s → `Connected(C)`; remove A, poll +1 s later → `Disconnected(A)`.
  - `held_notes_released_on_disconnect`: NoteOn 60 and 64 on A, A unplugged → events contain `NoteOff 60`, `NoteOff 64` (device A) before `Disconnected(A)`.
  - `disable_closes_device`: `set_settings(A, enabled false)` → next poll emits `Disconnected(A)` (after NoteOffs for held notes); `devices()` still lists A with `connected == false`.
  - `open_failure_is_not_fatal`: backend fails to open "Busy" → no `Connected("Busy")`, no panic; the open is not retried on the next poll unless the port list changed.
- [ ] **Step 2:** `cargo test -p devices` → fails to compile.
- [ ] **Step 3:** Implement the interfaces above, plus `MidirBackend` (compile-checked only; no hardware here).
- [ ] **Step 4:** `cargo test -p devices` passes; `cargo build` passes; `cargo clippy -p devices` clean.
- [ ] **Step 5:** Commit `feat(devices): add multi-device manager crate with fake-backend tests`.

---

### Task 2: Persist per-device settings in the config

**Files:**
- Modify: `neothesia-core/src/config/model.rs` (`DevicesConfigV1`), `neothesia-core/src/config/mod.rs` (accessors + tests)

**Interfaces (Produces):**
- `DevicesConfigV1.known_devices: Vec<KnownDeviceV1>` with `#[serde(default)]`; `pub struct KnownDeviceV1 { pub id: String, pub enabled: bool, pub game_sound: bool }`.
- `Config::known_devices(&self) -> &[KnownDeviceV1]`, `Config::set_known_devices(&mut self, v: Vec<KnownDeviceV1>)`, `Config::legacy_input(&self) -> Option<&str>` (reads the old `input` field; keep `input()`/`set_input()` only if still referenced after Task 3, otherwise delete them there).
- neothesia-core stays independent of `devices`; conversion happens in the app (Task 3).

- [ ] **Step 1: Write failing tests** in `config/mod.rs` tests:
  - `old_config_without_known_devices_loads`: deserialize a RON `DevicesConfig::V1` string with only `output`, `input: Some("Piano")`, `separate_channels` → `known_devices` empty, `legacy_input() == Some("Piano")`.
  - `known_devices_roundtrip`: set two entries, serialize → deserialize → equal.
- [ ] **Step 2:** Run `cargo test -p neothesia-core` → fail.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Tests pass; `cargo build` passes.
- [ ] **Step 5:** Commit `feat(config): store per-device settings`.

---

### Task 3: Wire the devices layer into the game

**Files:**
- Modify: `neothesia/Cargo.toml` (dep `devices`), `neothesia/src/midi_input_macroquad.rs` (becomes an adapter around `DeviceManager<MidirBackend>`; keeps `pressure_history`, `active_note_pressure`), `neothesia/src/context_macroquad.rs` (startup), `neothesia/src/main_macroquad.rs` (event routing), and every caller of the removed single-port API (`connect_input`, `inputs`, `poll_hotplug`; ~5 call sites incl. `settings/pages/midi.rs`)
- Create: `neothesia/src/device_routing.rs` (pure routing logic, unit-tested)

**Interfaces:**
- Consumes: Task 1 `DeviceManager`, `DeviceEvent`, `DeviceSettings`; Task 2 `Config::{known_devices, set_known_devices, legacy_input}`.
- Produces:
  - `pub struct Routed { pub to_scene: Option<(u8, MidiMessage)>, pub to_synth: Option<(u8, MidiMessage)>, pub toast: Option<String> }`
  - `pub fn route(event: &DeviceEvent, settings: &HashMap<DeviceId, DeviceSettings>) -> Routed` in `device_routing.rs`:
    `Midi` → `to_scene` always; `to_synth` only if that device's `game_sound`. `Connected(info)` → toast `"🎹 Connected: {name}"`. `Disconnected(id)` → toast `"🎹 Disconnected: {id}"`. `SysEx` → nothing (log at debug; consumed in 2b).
  - Adapter methods used by the app and the settings page (Task 4): `poll(&mut self) -> Vec<DeviceEvent>`, `devices(&self) -> Vec<(DeviceInfo, DeviceSettings, bool)>`, `set_device_settings(&mut self, id: &DeviceId, s: DeviceSettings, config: &mut Config)` (applies + persists via `set_known_devices` + `config.save()`).
  - Startup builds settings from `config.known_devices()` and `config.legacy_input()`; whenever a new device appears, its default settings are persisted too.
  - The old "configured port wins on hot-plug" logic is removed: all enabled devices stay connected.

- [ ] **Step 1: Write failing tests** in `device_routing.rs`:
  - `game_sound_off_scores_but_silent`: device "P" with `game_sound: false`, NoteOn → `to_scene` is Some, `to_synth` is None.
  - `game_sound_on_plays`: same with true → both Some.
  - `sysex_goes_nowhere`: `SysEx` → all None.
  - `connect_toast`: `Connected` for "LUMI Keys" → toast `"🎹 Connected: LUMI Keys"`.
- [ ] **Step 2:** Run → fail.
- [ ] **Step 3:** Implement routing, the adapter, startup, main-loop use (`handle_midi_event` for `to_scene`, `output_manager.connection().midi_event` for `to_synth`, `toast.show` for `toast`), and remove the single-port API and its callers (the MIDI page dropdown for input goes away here; the Devices page replaces it in Task 4).
- [ ] **Step 4:** `cargo test` passes; `cargo build`; clippy count ≤ 307.
- [ ] **Step 5:** Commit `feat: use all enabled keyboards at once`.

---

### Task 4: Devices settings page

**Files:**
- Create: `neothesia/src/settings/pages/devices.rs` (`DevicesPage`)
- Modify: `neothesia/src/settings/pages/mod.rs`, `neothesia/src/settings/navigation.rs` (`SettingsTab::Devices`, label `"Devices"`, placed right after General), `neothesia/src/scene/ply_settings.rs` (render, input, scroll — follow how `MidiPage` is wired)

**Interfaces:**
- Consumes: Task 3 adapter `devices()` and `set_device_settings(..)`; widgets from `ui/components/settings_ui.rs` (`SectionHeader`, `SettingCard`, `ToggleSwitch`).
- Produces: `DevicesPage::new() -> Self` and the same method set the other pages expose to `ply_settings.rs` (render/update/handle_scroll, matching `MidiPage`'s signatures).
- Layout per spec sketch: section header "DEVICES"; one card per device: `●`/`○` connected marker + name; capability text `"lights · pressure"` when any capability is true; toggles "Enabled" and "Game sound" (Game sound hidden when Enabled is off); absent devices show `"(not connected)"` after the name.
- Keep the page's state-to-view mapping in a pure function so it is testable: `fn device_rows(devices: &[(DeviceInfo, DeviceSettings, bool)]) -> Vec<DeviceRow>` with `DeviceRow { id, title: String, subtitle: Option<String>, enabled: bool, game_sound: Option<bool> }`.

- [ ] **Step 1: Write failing tests** for `device_rows`:
  - connected LUMI, enabled → title `"● LUMI Keys BLOCK"`, subtitle `Some("lights · pressure")`, `game_sound: Some(true)`.
  - absent "Midi Through", disabled → title `"○ Midi Through (not connected)"`, subtitle None, `game_sound: None`.
  - Ordering: connected devices first, then absent, each alphabetical.
- [ ] **Step 2:** Run → fail.
- [ ] **Step 3:** Implement page + tab + wiring.
- [ ] **Step 4:** `cargo test`, `cargo build`, clippy ≤ 307. No display: state that the page was not viewed.
- [ ] **Step 5:** Commit `feat: devices settings page`.

---

### Task 5: Final verification

- [ ] `cargo build`, `cargo test` (workspace), clippy counts as in Global Constraints; `grep -rn "connect_input\|poll_hotplug" neothesia/src` → no hits.
- [ ] Push `claude/vigilant-sagan-a7e961`.
