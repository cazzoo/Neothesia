//! Render lesson notes to an in-memory two-hand Standard MIDI File.

use midly::{
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::{u4, u7, u15, u24, u28},
};

use midi_file::{MidiNote, MidiTrack};

const TICKS_PER_QUARTER: u16 = 480;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    Right,
    Left,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LessonNote {
    pub hand: Hand,
    pub pitch: u8,
    pub start_beats: f32,
    pub len_beats: f32,
    pub velocity: u8,
}

fn beats_to_ticks(beats: f32) -> u32 {
    (beats.max(0.0) * TICKS_PER_QUARTER as f32).round() as u32
}

/// Build one hand's track: note on/off events sorted by time, as delta times.
fn hand_track<'a>(notes: &[LessonNote], hand: Hand, channel: u8) -> Vec<TrackEvent<'a>> {
    // (tick, is_on, pitch, velocity); offs sort before ons at the same tick.
    let mut abs: Vec<(u32, bool, u8, u8)> = Vec::new();
    for n in notes.iter().filter(|n| n.hand == hand) {
        let on = beats_to_ticks(n.start_beats);
        let off = on + beats_to_ticks(n.len_beats).max(1);
        abs.push((on, true, n.pitch, n.velocity));
        abs.push((off, false, n.pitch, 0));
    }
    abs.sort_by_key(|&(tick, is_on, pitch, _)| (tick, is_on, pitch));

    let mut events = Vec::with_capacity(abs.len() + 2);
    let name: &'static [u8] = match hand {
        Hand::Right => b"Right hand",
        Hand::Left => b"Left hand",
    };
    events.push(TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::TrackName(name)),
    });
    let mut last = 0;
    for (tick, is_on, pitch, vel) in abs {
        let message = if is_on {
            MidiMessage::NoteOn {
                key: u7::new(pitch & 0x7f),
                vel: u7::new(vel.clamp(1, 127)),
            }
        } else {
            MidiMessage::NoteOff {
                key: u7::new(pitch & 0x7f),
                vel: u7::new(0),
            }
        };
        events.push(TrackEvent {
            delta: u28::new(tick - last),
            kind: TrackEventKind::Midi {
                channel: u4::new(channel),
                message,
            },
        });
        last = tick;
    }
    events.push(TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
    });
    events
}

/// Format 1 file: tempo track, right hand (channel 0), left hand (channel 1); 480 ticks per quarter.
pub fn render_smf(notes: &[LessonNote], bpm: f32, beats_per_bar: u8) -> Vec<u8> {
    let bpm = if bpm.is_finite() && bpm > 0.0 { bpm } else { 60.0 };
    let micros_per_quarter = (60_000_000.0 / bpm).round() as u32;

    let tempo = vec![
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::Tempo(u24::new(
                micros_per_quarter.min(0xff_ffff),
            ))),
        },
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::TimeSignature(
                beats_per_bar.max(1),
                2,
                24,
                8,
            )),
        },
        TrackEvent {
            delta: u28::new(0),
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
        },
    ];

    let smf = Smf {
        header: Header::new(
            Format::Parallel,
            Timing::Metrical(u15::new(TICKS_PER_QUARTER)),
        ),
        tracks: vec![
            tempo,
            hand_track(notes, Hand::Right, 0),
            hand_track(notes, Hand::Left, 1),
        ],
    };

    let mut out = Vec::new();
    smf.write_std(&mut out)
        .expect("writing an SMF to a Vec cannot fail");
    out
}

/// Track ids (right, left) when the song has exactly two parts with notes; the part with the
/// higher average pitch is the right hand.
pub fn two_part_map(tracks: &[MidiTrack]) -> Option<(usize, usize)> {
    let parts: Vec<(usize, f32)> = tracks
        .iter()
        .filter(|t| !t.notes.is_empty())
        .map(|t| {
            let sum: f32 = t.notes.iter().map(|n| n.note as f32).sum();
            (t.notes[0].track_id, sum / t.notes.len() as f32)
        })
        .collect();
    match parts.as_slice() {
        [a, b] if a.1 >= b.1 => Some((a.0, b.0)),
        [a, b] => Some((b.0, a.0)),
        _ => None,
    }
}

/// Which hand plays `note`: by track when the song has two parts, else split at middle C.
pub fn hand_for(note: &MidiNote, two_part_map: Option<(usize, usize)>) -> Hand {
    match two_part_map {
        Some((rh, _)) if note.track_id == rh => Hand::Right,
        Some((_, lh)) if note.track_id == lh => Hand::Left,
        _ if note.note >= 60 => Hand::Right,
        _ => Hand::Left,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn from_bytes_matches_new() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../test.mid");
        let data = std::fs::read(&path).unwrap();
        let a = midi_file::MidiFile::new(&path).unwrap();
        let b = midi_file::MidiFile::from_bytes("test.mid", &data).unwrap();
        let count = |f: &midi_file::MidiFile| f.tracks.iter().map(|t| t.notes.len()).sum::<usize>();
        assert!(count(&a) > 0);
        assert_eq!(count(&a), count(&b));
        assert_eq!(a.name, b.name);
    }
}
