//! Microphone helpers: latency compensation and the feedback guard that keeps the
//! microphone from "hearing" notes the game itself is sounding.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use devices::DeviceKind;
use midi_file::midly::MidiMessage;

/// How long after a game note ends the microphone may still hear it.
const GUARD_TAIL_SECS: f64 = 0.150;

#[derive(Debug, Clone, Copy)]
enum NoteState {
    Sounding,
    ReleasedAt(f64),
}

/// Notes the game's synth is sounding (or sounded a moment ago).
#[derive(Debug, Default)]
pub struct SoundingNotes {
    notes: HashMap<u8, NoteState>,
}

impl SoundingNotes {
    pub fn note_on(&mut self, note: u8, _now: f64) {
        self.notes.insert(note, NoteState::Sounding);
    }

    pub fn note_off(&mut self, note: u8, now: f64) {
        if let Some(state) = self.notes.get_mut(&note) {
            *state = NoteState::ReleasedAt(now);
        }
    }

    /// Sounding now, or released less than 150 ms ago.
    pub fn is_guarded(&self, note: u8, now: f64) -> bool {
        match self.notes.get(&note) {
            Some(NoteState::Sounding) => true,
            Some(NoteState::ReleasedAt(t)) => now - t < GUARD_TAIL_SECS,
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

/// Drops guarded microphone NoteOns and the matching NoteOffs.
#[derive(Debug, Default)]
pub struct MicGuard {
    dropped: HashSet<u8>,
}

impl MicGuard {
    /// `true` when the microphone message should be passed on.
    pub fn keep(&mut self, sounding: &SoundingNotes, message: &MidiMessage, now: f64) -> bool {
        match message {
            MidiMessage::NoteOn { key, .. } => {
                let note = key.as_int();
                if sounding.is_guarded(note, now) {
                    self.dropped.insert(note);
                    false
                } else {
                    true
                }
            }
            MidiMessage::NoteOff { key, .. } => !self.dropped.remove(&key.as_int()),
            _ => true,
        }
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

    #[test]
    fn guard_drops_game_sounded_note() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        assert!(s.is_guarded(60, 1.5));
        let mut g = MicGuard::default();
        assert!(!g.keep(&s, &on(60), 1.5));
        assert!(!g.keep(&s, &off(60), 1.6), "matching off is dropped too");
        assert!(g.keep(&s, &off(60), 1.7), "stray off passes once");
    }

    #[test]
    fn guard_expires_after_150ms() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        s.note_off(60, 2.0);
        assert!(s.is_guarded(60, 2.10));
        assert!(!s.is_guarded(60, 2.16));
        assert!(MicGuard::default().keep(&s, &on(60), 2.16));
    }

    #[test]
    fn guard_ignores_other_notes() {
        let mut s = SoundingNotes::default();
        s.note_on(60, 1.0);
        assert!(!s.is_guarded(61, 1.0));
        assert!(MicGuard::default().keep(&s, &on(61), 1.0));
    }

    #[test]
    fn observe_tracks_messages() {
        let mut s = SoundingNotes::default();
        s.observe(&on(64), 0.0);
        assert!(s.is_guarded(64, 5.0));
        s.observe(&off(64), 5.0);
        assert!(!s.is_guarded(64, 6.0));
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
