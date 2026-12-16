//! Render lesson notes to an in-memory two-hand Standard MIDI File.

use midly::{
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
    num::{u4, u7, u15, u24, u28},
};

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

pub fn lesson_song(
    name: &str,
    notes: &[LessonNote],
    bpm: f32,
    beats_per_bar: u8,
) -> Result<crate::Song, String> {
    let data = render_smf(notes, bpm, beats_per_bar);
    let file = midi_file::MidiFile::from_bytes(name, &data)?;
    Ok(crate::Song::new(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(hand: Hand, pitch: u8, start: f32, len: f32) -> LessonNote {
        LessonNote {
            hand,
            pitch,
            start_beats: start,
            len_beats: len,
            velocity: 80,
        }
    }

    fn sample() -> Vec<LessonNote> {
        vec![
            n(Hand::Right, 60, 0.0, 1.0),
            n(Hand::Right, 62, 1.0, 1.0),
            n(Hand::Right, 64, 2.0, 2.0),
            n(Hand::Left, 48, 0.0, 2.0),
            n(Hand::Left, 55, 2.0, 2.0),
        ]
    }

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

    #[test]
    fn render_roundtrip() {
        let song = lesson_song("t", &sample(), 60.0, 4).unwrap();
        let tracks = &song.file.tracks;
        let rh = tracks.iter().find(|t| t.notes.iter().any(|x| x.channel == 0)).unwrap();
        let lh = tracks.iter().find(|t| t.notes.iter().any(|x| x.channel == 1)).unwrap();
        assert_eq!(rh.notes.len(), 3);
        assert_eq!(lh.notes.len(), 2);
        assert!(rh.notes.iter().all(|x| x.channel == 0));
        assert!(lh.notes.iter().all(|x| x.channel == 1));
        assert_eq!(rh.notes[0].start.as_secs_f32(), 0.0);
        assert!((rh.notes[0].duration.as_secs_f32() - 1.0).abs() < 1e-3);
        assert!((rh.notes[2].start.as_secs_f32() - 2.0).abs() < 1e-3);
    }

    #[test]
    fn render_bpm_120_halves_times() {
        let song = lesson_song("t", &sample(), 120.0, 4).unwrap();
        let rh = song
            .file
            .tracks
            .iter()
            .find(|t| t.notes.iter().any(|x| x.channel == 0))
            .unwrap();
        assert!((rh.notes[0].duration.as_secs_f32() - 0.5).abs() < 1e-3);
        assert!((rh.notes[1].start.as_secs_f32() - 0.5).abs() < 1e-3);
    }
}
