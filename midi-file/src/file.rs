use crate::{MidiTrack, program_track::ProgramTrack, tempo_track::TempoTrack};
use midly::{Format, Smf, Timing};
use std::{fs, path::Path, sync::Arc};

#[derive(Debug, Clone)]
pub struct MidiFile {
    pub name: String,
    pub format: Format,
    pub tracks: Arc<[MidiTrack]>,
    pub program_track: ProgramTrack,
    pub tempo_track: TempoTrack,
    pub measures: Arc<[std::time::Duration]>,
    /// Time signature changes in pulse order; empty means 4/4 throughout.
    pub time_signatures: Arc<[TimeSignatureEvent]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeSignatureEvent {
    pub absolute_pulses: u64,
    pub numerator: u8,
    /// Denominator as a note value (4 = quarter note).
    pub denominator: u8,
}

fn parse_time_signatures(tracks: &[Vec<midly::TrackEvent>]) -> Vec<TimeSignatureEvent> {
    let mut found: std::collections::BTreeMap<u64, TimeSignatureEvent> = Default::default();
    for events in tracks {
        let mut pulses = 0u64;
        for e in events {
            pulses += e.delta.as_int() as u64;
            if let midly::TrackEventKind::Meta(midly::MetaMessage::TimeSignature(n, d, _, _)) =
                &e.kind
            {
                if *n > 0 && *d < 8 {
                    found.insert(
                        pulses,
                        TimeSignatureEvent {
                            absolute_pulses: pulses,
                            numerator: *n,
                            denominator: 1u8 << *d,
                        },
                    );
                }
            }
        }
    }
    found.into_values().collect()
}

impl MidiFile {
    pub fn new<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let name = path
            .as_ref()
            .file_name()
            .ok_or(String::from("File not found"))?
            .to_string_lossy()
            .to_string();

        let data = match fs::read(path) {
            Ok(buff) => buff,
            Err(_) => return Err(String::from("Could Not Open File")),
        };

        Self::from_bytes(&name, &data)
    }

    /// Parse a MIDI file already held in memory.
    pub fn from_bytes(name: &str, data: &[u8]) -> Result<Self, String> {
        let name = name.to_string();

        let smf = match Smf::parse(data) {
            Ok(smf) => smf,
            Err(_) => return Err(String::from("Midi Parsing Error (midly lib)")),
        };

        let u_per_quarter_note: u16 = match smf.header.timing {
            Timing::Metrical(t) => t.as_int(),
            Timing::Timecode(_fps, _u) => {
                return Err(String::from("Midi With Timecode Timing, Not Supported!"));
            }
        };

        if smf.tracks.is_empty() {
            return Err(String::from("Midi File Has No Tracks"));
        }

        let tempo_track = TempoTrack::build(&smf.tracks, u_per_quarter_note);

        let mut track_color_id = 0;
        let tracks: Vec<MidiTrack> = smf
            .tracks
            .iter()
            .enumerate()
            .map(|(id, events)| {
                let track = MidiTrack::new(id, track_color_id, &tempo_track, events);

                if !track.notes.is_empty() {
                    track_color_id += 1;
                }

                track
            })
            .collect();

        let measures = {
            let last_note_end = tracks
                .iter()
                .fold(std::time::Duration::ZERO, |last, track| {
                    if let Some(note) = track.notes.last() {
                        last.max(note.start + note.duration)
                    } else {
                        last
                    }
                });

            let mut masures = Vec::new();
            let mut time = std::time::Duration::ZERO;
            let mut id = 0;
            while time <= last_note_end {
                time = tempo_track.pulses_to_duration(id * u_per_quarter_note as u64 * 4);
                masures.push(time);
                id += 1;
            }

            masures
        };

        let program_track = ProgramTrack::new(&tracks);
        let time_signatures = parse_time_signatures(&smf.tracks);

        Ok(Self {
            name,
            format: smf.header.format,
            tracks: tracks.into(),
            program_track,
            tempo_track,
            measures: measures.into(),
            time_signatures: time_signatures.into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_signatures_parsed() {
        // Format 0, 1 track, 480 ppq: 3/4 at 0, then 6/8 at one beat, then end.
        let mut data = b"MThd\x00\x00\x00\x06\x00\x00\x00\x01\x01\xe0".to_vec();
        let track: Vec<u8> = vec![
            0x00, 0xff, 0x58, 0x04, 3, 2, 24, 8, //
            0x83, 0x60, 0xff, 0x58, 0x04, 6, 3, 24, 8, // delta 480
            0x00, 0xff, 0x2f, 0x00,
        ];
        data.extend_from_slice(b"MTrk");
        data.extend_from_slice(&(track.len() as u32).to_be_bytes());
        data.extend_from_slice(&track);
        let f = MidiFile::from_bytes("x", &data).unwrap();
        assert_eq!(
            f.time_signatures.as_ref(),
            &[
                TimeSignatureEvent { absolute_pulses: 0, numerator: 3, denominator: 4 },
                TimeSignatureEvent { absolute_pulses: 480, numerator: 6, denominator: 8 },
            ]
        );
    }

    #[test]
    fn from_bytes_rejects_garbage() {
        assert!(MidiFile::from_bytes("x", b"not midi").is_err());
    }
}
