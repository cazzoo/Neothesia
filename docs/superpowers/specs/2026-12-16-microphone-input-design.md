# Step 2c — Microphone input (design)

## Intent
Learners whose keyboard has no MIDI/Bluetooth connection (acoustic piano, basic digital keyboard) can still play along: the game listens through the microphone and turns what it hears into notes, so scoring, wait mode and LUMI-style feedback work as with any keyboard. Later the editor's "record from microphone" (step 7) reuses the same listener.

## Decisions taken with the user
- **Single notes first.** One note at a time is detected; in a chord only the strongest note registers. Chords (an on-device model such as Spotify's Basic Pitch, Apache-2.0) are a later addition; the design keeps a seam for it.
- The microphone is one more device on the Devices page (step 2a layer); its notes travel the same path as a MIDI keyboard's.
- A short calibration measures delay and noise; scoring subtracts the measured delay.
- Feedback guard: while the microphone is active the game recommends headphones and ignores detections that match notes the game itself is sounding.

## Goals
1. **Listener** (in the `devices` crate, new module `mic/`, no UI dependency):
   - Audio capture with `cpal` (workspace already uses cpal 0.17 for output; use the same version) from a chosen input device, mono, the device's default sample rate.
   - Analysis in ~2048-sample windows with 50 % hop (≈23 ms at 44.1 kHz): RMS energy + McLeod pitch detection (`pitch-detection` crate, MIT/Apache-2.0).
   - Note logic: NoteOn when a stable pitch (same MIDI note for 2 consecutive windows) appears with energy above the noise threshold, or an energy onset (rise ≥ 6 dB) re-strikes the same note; NoteOff when energy falls below threshold or the pitch changes. Range A0–C8 (MIDI 21–108). Velocity mapped from onset energy (calibrated range → 1–127).
   - Output: the same `DeviceEvent::Midi` NoteOn/NoteOff events as MIDI devices, from a `DeviceKind::Microphone` device whose `DeviceInfo` carries `capabilities { lights: false, pressure: false }`. Detection runs on its own thread; events reach the manager through the existing channel.
   - Seam for chords: the analyser is behind a `trait NoteDetector { fn process(&mut self, frame: &[f32]) -> Vec<DetectedNote>; }`; 2c ships `MonophonicDetector`.
2. **Devices page:** a "Microphone" entry (off by default) with: input device picker, live level meter, Enabled toggle, "Calibrate…" button, last calibration result (delay ms, noise level). Microphone settings persist with the other per-device settings (input device name, latency_ms, noise_floor_db, sensitivity).
3. **Calibration (≈20 s, its own small screen):**
   - Step 1 "Stay quiet" — 2 s of silence → noise floor; threshold = floor + 12 dB (sensitivity slider adjusts ±12 dB).
   - Step 2 "Play C4 on every click" — 8 metronome clicks at 80 BPM through the game's audio; median offset between click and detected onset (first 2 ignored) = latency. Reject and retry if fewer than 5 onsets are detected or spread > 80 ms.
   - Result shown; saved on accept.
4. **Scoring and timing:** for microphone events the game subtracts `latency_ms` before timing evaluation (hits judged as if played that much earlier). Scoring windows are unchanged.
5. **Feedback guard:** when the microphone is enabled, a one-time notice recommends headphones. While the game's synth is sounding a note (from the backing track or other devices with Game sound on), detections of that same MIDI note within its sounding time + 150 ms are dropped. The microphone device's own Game sound defaults to **off** (the real instrument is heard already).

## Non-goals
Chords/polyphony (later, via `NoteDetector`); recording/editor (step 7); sustain-pedal detection; per-instrument tuning other than A4 = 440 Hz (an "A4 reference" setting is a later addition); Android.

## Approaches
- Chosen: monophonic McLeod detector with energy onsets, calibrated latency (fast, light, reliable for beginner material).
- Rejected for now: on-device polyphonic model (150–300 ms delay, CPU-heavy) — kept as a later `NoteDetector`; offering both per device now (double the work).

## Done when
`cargo test --workspace` passes, including: detector tests on synthetic signals (sine and harmonic-rich tones at several pitches → correct MIDI note; silence/noise below threshold → no notes; repeated strikes of the same note → two NoteOns; pitch change → NoteOff then NoteOn; A0 and C8 edges), calibration maths (median, outlier rejection), latency subtraction, feedback-guard filtering, and settings persistence. Real-instrument behaviour is checked by the user.

## Left to the builder
Exact window/hop per sample rate (keep ~20–25 ms hop), the level-meter look (existing widgets), click sound (short synth note or generated tick), thread/channel details.
