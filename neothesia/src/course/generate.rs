//! Deterministic note generators for lessons.

use super::model::{Hands, Lesson, NoteSource};
use super::notation::{parse_notation, parse_pitch, split_note, value_beats};
use super::smf::{Hand, LessonNote};

const VELOCITY: u8 = 80;
const MAJOR: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
const FIVE_FINGER: [i32; 5] = [0, 2, 4, 5, 7];

/// Scale degree `n` (0 = tonic, may exceed 6) above `tonic`.
fn degree_pitch(tonic: i32, n: i32) -> i32 {
    tonic + 12 * n.div_euclid(7) + MAJOR[n.rem_euclid(7) as usize]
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
    let one = tokens.join(" ");
    let all = vec![one; repeats.max(1) as usize].join(" ");
    parse_notation(&all, hand, VELOCITY)
}

/// Render a lesson's note source. `SongFile` is handled by the drill code, not here.
pub fn lesson_notes(lesson: &Lesson) -> Result<Vec<LessonNote>, String> {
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
        NoteSource::SongFile { .. } => Err("song source".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pitches(n: &[LessonNote]) -> Vec<u8> {
        n.iter().map(|x| x.pitch).collect()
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
