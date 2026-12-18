//! Deterministic note generators for lessons.

use crate::model::{Hands, Lesson, NoteSource};
use crate::notation::{parse_notation, parse_pitch, split_note, value_beats};
use crate::smf::{Hand, LessonNote};
use std::path::PathBuf;

const VELOCITY: u8 = 80;
const MAJOR: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
const FIVE_FINGER: [i32; 5] = [0, 2, 4, 5, 7];

/// Scale degree `n` (0 = tonic, may exceed 6) above `tonic`.
fn degree_pitch(tonic: i32, n: i32) -> i32 {
    tonic + 12 * n.div_euclid(7) + MAJOR[n.rem_euclid(7) as usize]
}

/// Most notes one generated lesson may expand to; larger lessons are refused before generating.
pub const MAX_GENERATED_NOTES: usize = 4000;

fn check_count(n: usize) -> Result<(), String> {
    if n > MAX_GENERATED_NOTES {
        Err(format!("lesson would generate {n} notes; the limit is {MAX_GENERATED_NOTES}"))
    } else {
        Ok(())
    }
}

fn push(
    out: &mut Vec<LessonNote>,
    hand: Hand,
    pitch: i32,
    start: f32,
    len: f32,
) -> Result<(), String> {
    if !(0..=127).contains(&pitch) {
        return Err("generated note is out of range".into());
    }
    out.push(LessonNote {
        hand,
        pitch: pitch as u8,
        start_beats: start,
        len_beats: len,
        velocity: VELOCITY,
    });
    Ok(())
}

/// Hands to play and the pitch shift for each (left hand sits an octave below when both play).
fn hand_shifts(hands: Hands) -> Vec<(Hand, i32)> {
    match hands {
        Hands::Right => vec![(Hand::Right, 0)],
        Hands::Left => vec![(Hand::Left, 0)],
        Hands::Both => vec![(Hand::Right, 0), (Hand::Left, -12)],
    }
}

/// Major scale up and back down.
pub fn scale(tonic: &str, octaves: u8, hands: Hands, value: u8) -> Result<Vec<LessonNote>, String> {
    let tonic = parse_pitch(tonic)? as i32;
    let len = value_beats(&value.to_string())?;
    let top = 7 * octaves.max(1) as i32;
    check_count((2 * top as usize + 1) * hand_shifts(hands).len())?;
    let degrees: Vec<i32> = (0..=top).chain((0..top).rev()).collect();
    let mut out = Vec::new();
    for (hand, shift) in hand_shifts(hands) {
        for (i, d) in degrees.iter().enumerate() {
            push(&mut out, hand, degree_pitch(tonic, *d) + shift, i as f32 * len, len)?;
        }
    }
    Ok(out)
}

/// Five-finger position: `pattern` holds finger numbers 1..=5.
pub fn five_finger(
    tonic: &str,
    pattern: &[u8],
    hands: Hands,
    value: u8,
    repeats: u8,
) -> Result<Vec<LessonNote>, String> {
    let tonic = parse_pitch(tonic)? as i32;
    let len = value_beats(&value.to_string())?;
    if pattern.is_empty() {
        return Err("empty five-finger pattern".into());
    }
    check_count(
        pattern.len().saturating_mul(repeats.max(1) as usize) * hand_shifts(hands).len(),
    )?;
    let mut out = Vec::new();
    for (hand, shift) in hand_shifts(hands) {
        let mut i = 0;
        for _ in 0..repeats.max(1) {
            for finger in pattern {
                if !(1..=5).contains(finger) {
                    return Err(format!("finger {finger} is not in 1..=5"));
                }
                let p = tonic + FIVE_FINGER[*finger as usize - 1] + shift;
                push(&mut out, hand, p, i as f32 * len, len)?;
                i += 1;
            }
        }
    }
    Ok(out)
}

fn roman_degree(numeral: &str) -> Result<i32, String> {
    match numeral.to_ascii_uppercase().as_str() {
        "I" => Ok(0),
        "II" => Ok(1),
        "III" => Ok(2),
        "IV" => Ok(3),
        "V" => Ok(4),
        "VI" => Ok(5),
        "VII" => Ok(6),
        other => Err(format!("unknown chord numeral '{other}'")),
    }
}

/// Root-position triads on the major scale of `key` (`"C"`, `"G"`, `"Bb"`, or with an octave).
/// The key's octave (default 4) is the right hand's; the left hand sits one octave below.
pub fn chords(
    key: &str,
    progression: &[String],
    hand: Hands,
    value: u8,
    repeats: u8,
) -> Result<Vec<LessonNote>, String> {
    let (pc, octave) = split_note(key)?;
    let base = (octave.unwrap_or(4) + 1) * 12 + pc as i32;
    let len = value_beats(&value.to_string())?;
    check_count(
        progression.len().saturating_mul(3 * repeats.max(1) as usize) * hand_shifts(hand).len(),
    )?;
    let mut out = Vec::new();
    for (h, shift) in hand_shifts(hand) {
        // A left-hand-only lesson sits an octave low too (Both already does).
        let shift = if h == Hand::Left { -12 } else { shift };
        let mut i = 0;
        for _ in 0..repeats.max(1) {
            for numeral in progression {
                let d = roman_degree(numeral)?;
                for step in [0, 2, 4] {
                    push(&mut out, h, degree_pitch(base, d + step) + shift, i as f32 * len, len)?;
                }
                i += 1;
            }
        }
    }
    Ok(out)
}

/// Repeat a rhythm pattern (`"4 4 2 r4 4"`) on one pitch.
pub fn rhythm(pitch: &str, pattern: &str, repeats: u8, hand: Hand) -> Result<Vec<LessonNote>, String> {
    parse_pitch(pitch)?;
    let mut tokens = Vec::new();
    for t in pattern.split_whitespace() {
        let (rest, is_rest) = match t.strip_prefix('r') {
            Some(r) => (r.strip_prefix('/').unwrap_or(r), true),
            None => (t, false),
        };
        let p = if is_rest { "r" } else { pitch };
        tokens.push(format!("{p}/{rest}"));
    }
    if tokens.is_empty() {
        return Err("empty rhythm pattern".into());
    }
    check_count(tokens.len().saturating_mul(repeats.max(1) as usize))?;
    let one = tokens.join(" ");
    let all = vec![one; repeats.max(1) as usize].join(" ");
    parse_notation(&all, hand, VELOCITY)
}

/// Notes of bars `start_bar..=end_bar` of a MIDI file, shifted so the first bar starts at 0
/// and expressed in beats at `bpm` (the tempo of the first bar), hands split by `hand_for`.
fn song_file_notes(
    path: &std::path::Path,
    start_bar: u32,
    end_bar: u32,
    bpm: f32,
) -> Result<Vec<LessonNote>, String> {
    let file = midi_file::MidiFile::new(path)?;
    let bars = crate::bars::BarMap::from_file(&file);
    let (t0, t1) = bars.bar_range_secs(start_bar, end_bar);
    let map = crate::smf::two_part_map(&file.tracks);
    let mut out: Vec<LessonNote> = file
        .tracks
        .iter()
        .flat_map(|t| t.notes.iter())
        .filter(|n| {
            let s = n.start.as_secs_f32();
            s >= t0 - 1e-4 && s < t1 - 1e-4
        })
        .map(|n| {
            LessonNote {
                hand: crate::smf::hand_for(n, map),
                pitch: n.note,
                start_beats: ((n.start.as_secs_f32() - t0).max(0.0)) * bpm / 60.0,
                len_beats: (n.duration.as_secs_f32() * bpm / 60.0).max(0.05),
                velocity: n.velocity.clamp(1, 127),
            }
        })
        .collect();
    if out.is_empty() {
        return Err("no notes in that bar range".into());
    }
    out.sort_by(|a, b| a.start_beats.total_cmp(&b.start_beats).then(a.pitch.cmp(&b.pitch)));
    Ok(out)
}

/// Render a lesson's note source.
pub fn lesson_notes(lesson: &Lesson) -> Result<Vec<LessonNote>, String> {
    lesson_notes_with(lesson, &|_| None)
}

/// Render a lesson's note source; `resolve` maps a community song id to its local file.
pub fn lesson_notes_with(
    lesson: &Lesson,
    resolve: &dyn Fn(&str) -> Option<PathBuf>,
) -> Result<Vec<LessonNote>, String> {
    match &lesson.source {
        NoteSource::Melody { right, left } => {
            let mut notes = parse_notation(right, Hand::Right, VELOCITY)?;
            if let Some(left) = left {
                notes.extend(parse_notation(left, Hand::Left, VELOCITY)?);
            }
            Ok(notes)
        }
        NoteSource::Scale { tonic, octaves, hands, value } => scale(tonic, *octaves, *hands, *value),
        NoteSource::FiveFinger { tonic, pattern, hands, value, repeats } => {
            five_finger(tonic, pattern, *hands, *value, *repeats)
        }
        NoteSource::Chords { key, progression, hand, value, repeats } => {
            chords(key, progression, *hand, *value, *repeats)
        }
        NoteSource::Rhythm { pitch, pattern, repeats } => {
            let hand = if lesson.hands == Hands::Left { Hand::Left } else { Hand::Right };
            rhythm(pitch, pattern, *repeats, hand)
        }
        NoteSource::SongFile { path, start_bar, end_bar } => {
            song_file_notes(path, *start_bar, *end_bar, lesson.bpm)
        }
        NoteSource::CommunitySong { id, start_bar, end_bar } => {
            let path = resolve(id).ok_or_else(|| format!("song {id} is not downloaded"))?;
            song_file_notes(&path, *start_bar, *end_bar, lesson.bpm)
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn oversized_lessons_are_refused_before_generating() {
        let big = vec![1u8; 20_000];
        assert!(five_finger("C4", &big, Hands::Both, 8, 255).is_err());
        let prog = vec!["I".to_string(); 5_000];
        assert!(chords("C", &prog, Hands::Both, 4, 255).is_err());
        assert!(rhythm("C4", &"4 ".repeat(20_000), 255, Hand::Right).is_err());
        assert!(scale("C3", 255, Hands::Both, 8).is_err());
        assert!(five_finger("C4", &[1, 2, 3], Hands::Both, 8, 4).is_ok());
    }

    use super::*;

    fn pitches(n: &[LessonNote]) -> Vec<u8> {
        n.iter().map(|x| x.pitch).collect()
    }

    /// Two bars of RH at 90 BPM (3 s per... 4 beats = 2.67 s) plus one LH note in bar 3.
    fn write_song(dir: &std::path::Path) -> std::path::PathBuf {
        let n = |hand, pitch, start| LessonNote { hand, pitch, start_beats: start, len_beats: 1.0, velocity: 80 };
        let notes = [
            n(Hand::Right, 72, 0.0),
            n(Hand::Right, 74, 4.0),
            n(Hand::Right, 76, 5.0),
            n(Hand::Left, 48, 8.0),
            n(Hand::Right, 77, 8.0),
        ];
        let path = dir.join("test.mid");
        std::fs::write(&path, crate::smf::render_smf(&notes, 90.0, 4)).unwrap();
        path
    }

    fn base_lesson(source: NoteSource) -> Lesson {
        Lesson {
            id: "l".into(),
            title: "t".into(),
            instruction: "i".into(),
            source,
            hands: Hands::Both,
            tags: vec![],
            bpm: 90.0,
            beats_per_bar: 4,
            goal: 0.8,
        }
    }

    #[test]
    fn song_source_extracts_bar_notes() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_song(dir.path());
        let mut lesson = base_lesson(NoteSource::SongFile { path: path.clone(), start_bar: 2, end_bar: 2 });
        let n = lesson_notes(&lesson).unwrap();
        assert_eq!(pitches(&n), vec![74, 76]);
        assert_eq!(n[0].start_beats, 0.0);
        assert!((n[1].start_beats - 1.0).abs() < 1e-3);
        lesson.source = NoteSource::SongFile { path: path.clone(), start_bar: 1, end_bar: 2 };
        let n = lesson_notes(&lesson).unwrap();
        assert_eq!(pitches(&n), vec![72, 74, 76]);
        assert_eq!(n[0].start_beats, 0.0);
        assert!((n[1].start_beats - 4.0).abs() < 1e-3);
        lesson.source = NoteSource::SongFile { path, start_bar: 3, end_bar: 3 };
        let n = lesson_notes(&lesson).unwrap();
        assert!(n.iter().any(|x| x.pitch == 48 && x.hand == Hand::Left));
        assert!(n.iter().any(|x| x.pitch == 77 && x.hand == Hand::Right));
        lesson.source = NoteSource::SongFile { path: dir.path().join("nope.mid"), start_bar: 1, end_bar: 1 };
        assert!(lesson_notes(&lesson).is_err());
    }

    #[test]
    fn community_song_resolves_through_resolver() {
        let dir = tempfile::tempdir().unwrap();
        let path = write_song(dir.path());
        let song = base_lesson(NoteSource::SongFile { path: path.clone(), start_bar: 1, end_bar: 2 });
        let community = base_lesson(NoteSource::CommunitySong { id: "abc".into(), start_bar: 1, end_bar: 2 });
        let resolve = |id: &str| (id == "abc").then(|| path.clone());
        let a = lesson_notes(&song).unwrap();
        let b = lesson_notes_with(&community, &resolve).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn community_song_unresolved_is_error() {
        let community = base_lesson(NoteSource::CommunitySong { id: "abc".into(), start_bar: 1, end_bar: 2 });
        assert_eq!(lesson_notes(&community).unwrap_err(), "song abc is not downloaded");
    }

    #[test]
    fn scale_c_major_one_octave() {
        let n = scale("C4", 1, Hands::Right, 4).unwrap();
        assert_eq!(
            pitches(&n),
            vec![60, 62, 64, 65, 67, 69, 71, 72, 71, 69, 67, 65, 64, 62, 60]
        );
        assert!(n.iter().all(|x| x.hand == Hand::Right));
        assert_eq!(n[14].start_beats, 14.0);
    }

    #[test]
    fn scale_both_hands_octave_apart() {
        let n = scale("C4", 1, Hands::Both, 4).unwrap();
        assert_eq!(n.len(), 30);
        let lh: Vec<_> = n.iter().filter(|x| x.hand == Hand::Left).collect();
        assert_eq!(lh[0].pitch, 48);
    }

    #[test]
    fn five_finger_pattern() {
        let n = five_finger("G3", &[1, 2, 3, 4, 5], Hands::Right, 4, 1).unwrap();
        assert_eq!(pitches(&n), vec![55, 57, 59, 60, 62]);
        assert!(five_finger("G3", &[6], Hands::Right, 4, 1).is_err());
        let rep = five_finger("C4", &[1, 3, 5], Hands::Right, 2, 2).unwrap();
        assert_eq!(rep.len(), 6);
        assert_eq!(rep[3].start_beats, 6.0);
    }

    #[test]
    fn chords_left_hand_octave_below() {
        let prog: Vec<String> = ["I", "IV"].iter().map(|s| s.to_string()).collect();
        let rh = chords("C", &prog, Hands::Right, 1, 1).unwrap();
        let lh = chords("C", &prog, Hands::Left, 1, 1).unwrap();
        assert_eq!(rh.len(), lh.len());
        for (r, l) in rh.iter().zip(&lh) {
            assert_eq!(l.hand, Hand::Left);
            assert_eq!(l.pitch + 12, r.pitch);
        }
        // Roots sit below middle C (upper chord tones may reach just past it).
        assert!(lh.chunks(3).all(|c| c[0].pitch < 60));
        let both = chords("C", &prog, Hands::Both, 1, 1).unwrap();
        let both_lh: Vec<_> = both.iter().filter(|n| n.hand == Hand::Left).map(|n| n.pitch).collect();
        assert_eq!(both_lh, lh.iter().map(|n| n.pitch).collect::<Vec<_>>());
    }

    #[test]
    fn chords_i_iv_v_in_c() {
        let prog: Vec<String> = ["I", "IV", "V"].iter().map(|s| s.to_string()).collect();
        let n = chords("C", &prog, Hands::Right, 1, 1).unwrap();
        assert_eq!(pitches(&n), vec![60, 64, 67, 65, 69, 72, 67, 71, 74]);
        assert_eq!(n[3].start_beats, 4.0);
        let bad = vec!["IX".to_string()];
        assert!(chords("C", &bad, Hands::Right, 1, 1).is_err());
    }

    #[test]
    fn rhythm_pattern_repeats_with_rests() {
        let n = rhythm("C4", "4 4 2 r4 4", 2, Hand::Right).unwrap();
        assert_eq!(n.len(), 8);
        assert_eq!(n[3].start_beats, 5.0); // after 1+1+2 and a rest beat
        assert_eq!(n[4].start_beats, 6.0);
    }
}
