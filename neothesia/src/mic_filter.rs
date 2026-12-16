//! Microphone helpers: latency compensation and the feedback guard that keeps the
//! microphone from "hearing" notes the game itself is sounding.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use devices::DeviceKind;
use midi_file::midly::MidiMessage;

/// Base time after a game note ends during which the microphone may still hear it.
const GUARD_TAIL_SECS: f64 = 0.150;
/// Detector delay (>= 2 analysis windows plus channel/poll delay) added to the tail.
const DETECTOR_DELAY_SECS: f64 = 0.060;
/// A note sounding longer than this stops guarding (its NoteOff was probably lost).
const MAX_GUARD_SECS: f64 = 30.0;

/// How long after a game note ends the microphone may still report it: the base tail plus
/// the calibrated round-trip latency plus the detector delay.
pub fn guard_tail_secs(latency_ms: f32) -> f64 {
    GUARD_TAIL_SECS + (latency_ms.max(0.0) as f64) / 1000.0 + DETECTOR_DELAY_SECS
}

#[derive(Debug, Clone, Copy)]
enum NoteState {
    SoundingSince(f64),
    ReleasedAt(f64),
}

/// Notes the game's synth is sounding (or sounded a moment ago).
#[derive(Debug, Default)]
pub struct SoundingNotes {
    notes: HashMap<u8, NoteState>,
}

impl SoundingNotes {
    pub fn note_on(&mut self, note: u8, now: f64) {
        self.notes.insert(note, NoteState::SoundingSince(now));
    }

    pub fn note_off(&mut self, note: u8, now: f64) {
        if let Some(state) = self.notes.get_mut(&note) {
            *state = NoteState::ReleasedAt(now);
        }
    }

    /// Forget everything (stop-all, All Notes Off).
    pub fn clear(&mut self) {
        self.notes.clear();
    }

    /// Sounding now (for at most 30 s), or released less than `tail_secs` ago.
    pub fn is_guarded(&self, note: u8, now: f64, tail_secs: f64) -> bool {
        match self.notes.get(&note) {
            Some(NoteState::SoundingSince(t)) => now - t < MAX_GUARD_SECS,
            Some(NoteState::ReleasedAt(t)) => now - t < tail_secs,
            None => false,
        }
    }

    /// Track a message sent to the synth.
    pub fn observe(&mut self, message: &MidiMessage, now: f64) {
        match message {
            MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                self.note_on(key.as_int(), now)
            }
            MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                self.note_off(key.as_int(), now)
            }
            // All Sound Off (120) / All Notes Off (123).
            MidiMessage::Controller { controller, .. }
                if matches!(controller.as_int(), 120 | 123) =>
            {
                self.clear()
            }
            _ => {}
        }
    }
}

/// Seconds added to a hit's timestamp: the microphone hears notes late by its latency.
pub fn timing_offset_secs(device_kind: DeviceKind, mic_latency_ms: f32) -> f64 {
    match device_kind {
        DeviceKind::Microphone => -(mic_latency_ms as f64) / 1000.0,
        _ => 0.0,
    }
}

/// Drops guarded microphone NoteOns; a NoteOff is forwarded iff its NoteOn was.
#[derive(Debug, Default)]
pub struct MicGuard {
    forwarded: HashSet<u8>,
}

impl MicGuard {
    /// `true` when the microphone message should be passed on.
    pub fn keep(
        &mut self,
        sounding: &SoundingNotes,
        message: &MidiMessage,
        now: f64,
        latency_ms: f32,
    ) -> bool {
        match message {
            MidiMessage::NoteOn { key, .. } => {
                let note = key.as_int();
                if sounding.is_guarded(note, now, guard_tail_secs(latency_ms)) {
                    false
                } else {
                    self.forwarded.insert(note);
                    true
                }
            }
            MidiMessage::NoteOff { key, .. } => self.forwarded.remove(&key.as_int()),
            _ => true,
        }
    }

    /// Forget forwarded notes (the microphone stopped).
    pub fn reset(&mut self) {
        self.forwarded.clear();
    }
}

static SOUNDING: Mutex<Option<SoundingNotes>> = Mutex::new(None);

/// Seconds on a process-wide monotonic clock.
pub fn now_secs() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// Record a message that is being sent to the game's output.
pub fn record_output(message: &MidiMessage) {
    let now = now_secs();
    if let Ok(mut g) = SOUNDING.lock() {
        g.get_or_insert_with(SoundingNotes::default).observe(message, now);
    }
}

/// Forget all notes the game is sounding (stop-all).
pub fn clear_output() {
    if let Ok(mut g) = SOUNDING.lock() {
        g.get_or_insert_with(SoundingNotes::default).clear();
    }
}

/// Run `f` against the shared tracker of notes the game is sounding.
pub fn with_sounding<R>(f: impl FnOnce(&SoundingNotes) -> R) -> R {
    let mut g = SOUNDING.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(SoundingNotes::default))
}

#[cfg(test)]
mod tests {
    use super::*;
    use midi_file::midly::num::u7;

    fn on(n: u8) -> MidiMessage {
        MidiMessage::NoteOn { key: u7::new(n), vel: u7::new(90) }
    }
    fn off(n: u8) -> MidiMessage {
        MidiMessage::NoteOff { key: u7::new(n), vel: u7::new(0) }
    }

    fn cc(c: u8) -> MidiMessage {
        MidiMessage::Controller { controller: u7::new(c), value: u7::new(0) }
    }
    const T: f64 = 0.210; // tail with zero latency: 150 + 60 ms

    #[test]
    fn guard_drops_game_sounded_note() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        assert!(s.is_guarded(60, 1.5, T));
        let mut g = MicGuard::default();
        assert!(!g.keep(&s, &on(60), 1.5, 0.0));
        assert!(!g.keep(&s, &off(60), 1.6, 0.0), "off of a dropped on is dropped");
        assert!(!g.keep(&s, &off(60), 1.7, 0.0), "stray off is dropped too");
    }

    #[test]
    fn guard_tail_includes_latency_and_detector_delay() {
        assert!((guard_tail_secs(0.0) - 0.210).abs() < 1e-9);
        assert!((guard_tail_secs(100.0) - 0.310).abs() < 1e-9);
        assert!((guard_tail_secs(-50.0) - 0.210).abs() < 1e-9, "negative latency clamped");
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        s.note_off(60, 2.0);
        let tail = guard_tail_secs(100.0);
        assert!(s.is_guarded(60, 2.30, tail));
        assert!(!s.is_guarded(60, 2.32, tail));
    }

    #[test]
    fn guard_expires_after_tail() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        s.note_off(60, 2.0);
        assert!(s.is_guarded(60, 2.20, T));
        assert!(!s.is_guarded(60, 2.22, T));
        assert!(MicGuard::default().keep(&s, &on(60), 2.22, 0.0));
    }

    #[test]
    fn guard_ignores_other_notes() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        assert!(!s.is_guarded(61, 1.0, T));
        assert!(MicGuard::default().keep(&s, &on(61), 1.0, 0.0));
    }

    #[test]
    fn observe_tracks_messages() {
        let mut s = SoundingNotes::default();
        s.observe(&on(64), 0.0);
        assert!(s.is_guarded(64, 5.0, T));
        s.observe(&off(64), 5.0);
        assert!(!s.is_guarded(64, 6.0, T));
    }

    #[test]
    fn all_notes_off_and_clear_release_guard() {
        for msg in [cc(123), cc(120)] {
            let mut s = SoundingNotes::default();
            s.observe(&on(64), 0.0);
            s.observe(&msg, 1.0);
            assert!(!s.is_guarded(64, 1.0, T));
        }
        let mut s = SoundingNotes::default();
        s.observe(&on(64), 0.0);
        s.observe(&cc(7), 1.0);
        assert!(s.is_guarded(64, 1.0, T), "other controllers do not clear");
        s.clear();
        assert!(!s.is_guarded(64, 1.0, T));
    }

    #[test]
    fn sounding_note_stops_guarding_after_30s() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 0.0);
        assert!(s.is_guarded(60, 29.0, T));
        assert!(!s.is_guarded(60, 31.0, T));
    }

    #[test]
    fn restrike_straddling_guard_expiry_is_balanced() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        s.note_off(60, 2.0);
        let mut g = MicGuard::default();
        // First hit lands inside the tail: dropped together with its off.
        assert!(!g.keep(&s, &on(60), 2.10, 0.0));
        assert!(!g.keep(&s, &off(60), 2.15, 0.0));
        // Restrike after the tail expired: forwarded, and so is its off.
        assert!(g.keep(&s, &on(60), 2.25, 0.0));
        assert!(g.keep(&s, &off(60), 2.40, 0.0));
        assert!(!g.keep(&s, &off(60), 2.50, 0.0), "no further off");
    }

    #[test]
    fn reset_forgets_forwarded_notes() {
        let s = SoundingNotes::default();
        let mut g = MicGuard::default();
        assert!(g.keep(&s, &on(60), 1.0, 0.0));
        g.reset();
        assert!(!g.keep(&s, &off(60), 1.1, 0.0));
    }

    #[test]
    fn mic_offset_negative_latency() {
        assert!((timing_offset_secs(DeviceKind::Microphone, 85.0) + 0.085).abs() < 1e-9);
    }

    #[test]
    fn midi_offset_zero() {
        assert_eq!(timing_offset_secs(DeviceKind::Midi, 85.0), 0.0);
        assert_eq!(timing_offset_secs(DeviceKind::Lumi, 85.0), 0.0);
    }
}
