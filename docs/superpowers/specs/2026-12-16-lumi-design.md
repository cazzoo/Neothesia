# Step 2b — ROLI LUMI support (design)

## Intent
LUMI Keys owners should learn with guidance built into the keyboard: the keys to play light up. The game must drive the LUMI by itself on Linux, macOS and Windows, over USB and Bluetooth, without ROLI Dashboard (ROLI is in administration; Dashboard may vanish). The game also replaces Dashboard for the keyboard settings a learner needs.

## Decisions taken with the user
- Per-key lights come from a light program the game uploads itself (pre-assembled once with blocksd's tooling, shipped as `lumi_led_program.bin`). No ROLI software, no Rust assembler.
- Bluetooth pairing is left to the OS (macOS/Windows native BLE-MIDI, Linux BlueZ). No own BLE stack in 2b.
- 24-key range: by default the game shifts the LUMI's octave automatically for each passage; a setting switches to manual shifting. The game screen always shows which range the LUMI covers and warns before an automatic shift.
- The user tests on their own LUMI, over USB and Bluetooth; the game ships a `--lumi-probe` diagnostic whose text output they send back.

## Reference material (in repo)
`docs/hardware/lumi/`: `PROTOCOL.md` (byte-level spec derived from blocksd 0.8.0), `golden.txt` (reference SysEx vectors from blocksd's own encoders), `lumi_led_program.bin` (144 B renderer), `gen.py`, `BLOCKSD-LICENSE` (ISC — keep the notice next to the shipped blob). Key facts:
- Frame `F0 00 21 10 77 <idx> <7-bit LSB-first bitstream> <cksum> F7`; device→host idx has bit 6 set and messages start with a 32-bit timestamp.
- Handshake: topology request → endAPIMode once → beginAPIMode every 200 ms until ACK; ping every 400 ms (USB master); device drops API mode after 5 s without ping; treat as lost after 6 s without ACK.
- Upload: whole 7200 B heap (program + zeros) via sharedDataChange, 16-bit packet index (first 0, then last_ack+1 mod 1024), ≤200 B in flight, retransmit after 250 ms.
- After upload: challenge programEvent `(0x424C4544, 2, nonce)` until echoed. Then pixel heap at offset 144: key k at 144+2k, RGB565 little-endian.
- Restore factory behaviour: endAPIMode (or stop pinging; power cycle). Upload is RAM-only; never send saveProgramAsDefault.
- Firmware note output (and its octave handling) stays active while our lights run.
- Octave = config item 4, readable/settable via configMessage. Whether emitted notes include the octave shift is **unverified** → the probe tests it.
- blocksd verified USB, firmware 1.3.9 (needs ≥ 1.3.0). Bluetooth unverified anywhere.

## Goals
1. **`lumi` crate** (no UI dependency): codec (framing, checksum, bitstream, all messages in PROTOCOL.md §2–3), and a `LumiSession` state machine driven by `poll(now, incoming) -> outgoing` (clock injected, no threads), covering handshake, keepalive, upload with ACK/retransmit, challenge, pixel writes (only changed keys; at most 30 frames/s), config get/set (octave and the factory settings below), and loss/recovery (re-handshake when the device comes back). Golden vectors from `golden.txt` are unit tests. Replaces `neothesia/src/lumi_controller.rs` (wrong per-key code); its correct factory-SysEx parts (colour mode, brightness) move here with tests.
2. **Devices layer additions** (`devices` crate): send SysEx to a device (pair the input with the output port of the same normalised name); reassemble SysEx split across callbacks (2a minor 5).
3. **Session lifecycle in the game:** the LUMI runs its factory program in menus (so its colour mode setting applies). Entering a song: handshake + upload + challenge, keys go dark. Leaving the song (score screen, menu, quit, crash-safe on exit): endAPIMode, factory lighting returns. If upload or challenge fails (e.g. over Bluetooth), the song continues without key lights and a toast says "LUMI lights unavailable — notes still work"; the probe explains why.
4. **Key lights during a song** (24 keys in the LUMI's current range):
   - upcoming note within the lead time (default 1.5 s at current speed): dim colour of its hand/track (theme colours);
   - note due now (and in wait mode, notes being waited for): full colour;
   - correct hit: green flash 150 ms; wrong key: red flash 150 ms;
   - everything else off. Brightness setting scales all colours (renderer forces hardware brightness to 100).
5. **Octave handling:**
   - Auto (default): look ahead over the next passage (4 s window at current speed), pick the octave whose 24 keys cover most upcoming notes (ties: keep current); shift only between notes, at least 2 s apart; show an on-screen warning ~1 s before ("LUMI ↑ octave") and then set config item 4. Notes outside the range light nothing and are **not** counted as misses for LUMI-only players.
   - Manual: the game reads the LUMI's octave (config item 4, polled 1×/s and when its config change arrives) and lights only in-range notes; an on-screen arrow shows which way the next out-of-range notes are.
   - On-screen indicator in both modes: the LUMI's current 24-key range is outlined on the game's virtual keyboard.
   - How note numbers map to keys depends on the unverified octave behaviour; the mapping is one function, fixed after the probe result.
6. **LUMI settings** (shown in the Devices page under each LUMI): Octave mode (Auto / Manual), Light brightness, Hint lead time (0.5–3 s), Colour mode for menus (Rainbow / Single / Piano / Night), Strike sensitivity, Pressure sensitivity, Fixed velocity (on/off). Values persist per device in the config and are pushed to the LUMI on connect and on change.
7. **`--lumi-probe` diagnostic** (`neothesia --lumi-probe`, no window): prints OS, found LUMI input/output ports, then each stage with PASS/FAIL and timing — topology/serial, firmware version if reported, API mode + 5 s of pings, upload (packets, retransmits), challenge, light sweep (asks the user to confirm visually by pressing a key), octave test (asks to press the lowest key, sets octave +1, asks again, reports whether the note number changed), endAPIMode. Ends with a block of text to copy back.

## Non-goals
Two LUMIs joined by DNA (48 keys) — untested anywhere, follow-up after single-LUMI works; own BLE stack; lighting the octave buttons; scale/root settings (factory feature for free play, later); Android; microphone (2c); recording/editor features.

## Constraints
- `lumi` crate depends only on std (+ `log`); no midir/macroquad. Transport is the `devices` crate.
- Ship `BLOCKSD-LICENSE` next to the program blob.
- Never send saveProgramAsDefault; never leave the LUMI in API mode when the game exits normally.
- Clippy count of `neothesia` must not rise; `lumi` and `devices` clippy-clean.

## Approaches (decided)
- Pre-assembled program + Rust host protocol (chosen) vs. Rust port of blocksd's assembler (weeks more, flexibility not needed) vs. factory colour modes only (no per-key hints; defeats the purpose).
- Session as a pure state machine with injected clock (chosen) vs. a background thread per LUMI: the state machine is fully testable against golden vectors and simulated device replies; the app calls `poll` every frame.

## Done when
`cargo test --workspace` passes, including: golden-vector codec tests; session tests against a simulated device (happy path, lost ACK → retransmit, unmatched ACK, ping timeout → re-handshake, challenge retry, Bluetooth-like slow ACKs); auto-octave choice tests; light-frame computation tests (dim/full/flash/out-of-range); settings persistence. The probe runs headless and exits cleanly when no LUMI is present ("no LUMI found").
Hardware behaviour is verified by the user with `--lumi-probe` and a song, over USB and Bluetooth.

## Builder-check answers (designer's calls unless marked)
1. **Probe first.** The plan's first milestone is the codec + session + `--lumi-probe`, delivered to the user before the in-song features, so hardware facts arrive early. In-song work does not wait for it: the note↔key mapping is one function with an `OctaveModel` switch (`NotesIncludeShift` = default, `NotesFixed`), both variants tested; the probe result picks the default.
2. **Range.** At octave 0 the 24 keys are MIDI 48–71 (C3–B4, as the old code assumed). Octave unit = 12 semitones. Limits: the range the device reports for the octave item; fallback −4..+4 if none is reported. The probe prints what it sees.
3. **Settings transport.** Colour mode, brightness (menus), strike sensitivity, pressure sensitivity, fixed velocity and octave use the **factory SysEx** documented at https://github.com/benob/LUMI-lights/blob/master/SYSEX.txt (the old `lumi_controller.rs` colour-mode/brightness encoding follows it). BLOCKS config messages (item 4) are only used to *read* the octave in manual mode. Each factory command gets a byte-exact unit test written from that document.
4. **Existing pieces (answered by the project).** Devices page: `neothesia/src/settings/pages/devices.rs` (step 2a); per-device config: `KnownDeviceV1` in `neothesia-core/src/config/model.rs` (extend with an optional `lumi` settings struct, `#[serde(default)]`); hand/track colours: the existing theme colours used by the waterfall and keyboard; wait mode exists in `PlyPlayingScene`.
5. **Firmware.** If the device reports a version below 1.3.0: no upload, toast "LUMI lights need firmware 1.3 or newer", probe reports it. If no version is reported (e.g. Bluetooth): proceed; the challenge step is the real check.
6. **"LUMI-only player"** = every enabled device is a LUMI. Only then are out-of-range notes excused. **Several LUMIs on separate ports:** 2b drives the first connected LUMI (Devices-page order); others stay in factory mode. Sustain needs no special handling (lights follow note timing).
7. **Exit safety.** Normal exits send endAPIMode; a panic hook sends it best-effort; otherwise the device leaves API mode by itself 5 s after the last ping. No signal handler.
8. **Golden vectors** cover encoders, config set/request and the ACK decode; topology/serial decoding is hand-written from PROTOCOL.md §3 with hand-made vectors.

## Left to the builder
Module layout inside `lumi`; exact colours for flashes beyond "green"/"red"; how the warning banner looks (small, uses the existing design tokens); retry counts beyond the timings above.
