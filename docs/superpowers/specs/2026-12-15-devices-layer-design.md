# Step 2a — Devices layer (design)

## Intent
Any learner should be able to use whatever keyboard they own, and owners of a ROLI LUMI should get guidance built into the keys. Step 2 (hardware) is split into 2a devices layer → 2b LUMI → 2c microphone input. 2a is the foundation the other two plug into: several keyboards at once, a Devices screen, and incoming keyboard messages (SysEx) no longer thrown away.

## Decisions already made (step 2 as a whole)
- LUMI per-key lights: the game uploads its own light program (pre-assembled once with blocksd's tooling, shipped as a file); no dependency on ROLI Dashboard. In-game settings replace Dashboard (brightness, colour mode, scale, sensitivity…). → step 2b.
- Bluetooth: rely on OS BLE-MIDI (macOS/Windows native, Linux via BlueZ); own BLE stack only if that proves unreliable.
- Android: out of scope (midir has no Android backend).
- Hardware testing is done by the user on their machine; 2b ships a `--lumi-probe` diagnostic.

## Goals (2a)
1. **New crate `devices`** (workspace member, no macroquad/UI dependency) owning keyboard discovery and input:
   - `DeviceInfo { id: DeviceId, name: String, kind: DeviceKind, capabilities: Capabilities }`; `DeviceKind::{Midi, Lumi}` (`Microphone` added in 2c); `Capabilities { lights: bool, pressure: bool }`.
   - Classification by port name: contains "lumi" (case-insensitive) → `Lumi` with `lights: true, pressure: true`; otherwise `Midi`.
   - `DeviceManager` opens **every enabled** MIDI input port at once (replaces the single-port `midi_input_macroquad.rs`), polls hot-plug about once a second, and emits `DeviceEvent`s through a channel:
     `Connected(DeviceInfo)`, `Disconnected(DeviceId)`, `Midi { device, channel, message }` (channel messages, NoteOn vel 0 → NoteOff as today), `SysEx { device, bytes }`.
   - Port access goes through a small backend trait so all logic is unit-tested without hardware (fake backend in tests; midir backend in production).
2. **Per-device settings**, persisted in the existing config (RON):
   - `enabled` — default **on** for newly seen keyboards, except ports whose name contains "Through" (Linux loopback), default off.
   - `game_sound` — whether notes from this keyboard are played by the game's synth. Default on; the user turns it off for digital pianos that make their own sound (avoids double sound).
   - Migration: if the old single `input` setting is set, that device starts enabled; the old field is then no longer used.
3. **Game wiring:** every enabled device feeds the same path scenes use today (`handle_midi_event(channel, message)`), so scoring and wait mode count notes from any enabled keyboard. Synth playback respects `game_sound`. `SysEx` events are not sent to scenes; they are available to the LUMI code in 2b. Connect/disconnect keep the existing toasts.
4. **Devices settings page** (new page in the existing settings scene; the input-port dropdown leaves the MIDI page, the MIDI page keeps pressure sensitivity etc.):

   ```
   DEVICES
   ┌───────────────────────────────────────────────┐
   │ ● LUMI Keys BLOCK          lights · pressure  │
   │   Enabled [on]   Game sound [on]              │
   ├───────────────────────────────────────────────┤
   │ ● Yamaha P-125                                │
   │   Enabled [on]   Game sound [off]             │
   ├───────────────────────────────────────────────┤
   │ ○ Midi Through (not connected)                │
   │   Enabled [off]                               │
   └───────────────────────────────────────────────┘
   ```
   Connected devices show ●, remembered-but-absent ones ○. Styled with the existing settings widgets (toggle switch, section header, setting card).

## Non-goals
LUMI protocol, lights and LUMI settings (2b); microphone (2c); MIDI *output* device selection changes; Android; own Bluetooth stack; visual redesign of other pages.

## Approaches
- **Chosen:** separate `devices` crate with a backend trait. Keeps hardware logic testable and independent of macroquad (a UI-framework change stays possible).
- Rejected: extending `midi_input_macroquad.rs` in place — keeps hardware code tangled with the UI crate and untestable without ports.
- Rejected: one generic "input source" abstraction covering mic now — premature until 2c; 2c adds `Microphone` as a new kind feeding the same event stream.

## Done when
`cargo build`, `cargo test` pass; clippy count not above 307; unit tests cover classification, default-enabled rules (incl. "Through"), migration from the old `input` setting, multi-device event merging, hot-plug connect/disconnect, SysEx passthrough, and `game_sound` filtering — all on the fake backend.

## Left to the builder
Exact module layout inside `devices`; how `DeviceId` is derived (stable across restarts, e.g. port name); hot-plug interval within ~0.5–2 s; how the settings page lists remembered devices.
