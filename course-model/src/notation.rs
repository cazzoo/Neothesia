//! Melody notation: `<note>[+<note>...]/<value>[.]` tokens, `r/<value>` for rests.

use crate::smf::{Hand, LessonNote};

/// Split `C4`, `F#3`, `Bb`, `G` into (pitch class, optional octave).
pub fn split_note(s: &str) -> Result<(u8, Option<i32>), String> {
    let mut chars = s.chars();
    let letter = chars.next().ok_or("empty note")?;
    let mut pc: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return Err(format!("bad note '{s}'")),
    };
    let rest: &str = chars.as_str();
    let rest = if let Some(r) = rest.strip_prefix('#') {
        pc += 1;
        r
    } else if let Some(r) = rest.strip_prefix('b') {
        pc -= 1;
        r
    } else {
        rest
    };
    let octave = if rest.is_empty() {
        None
    } else {
        Some(
            rest.parse::<i32>()
                .map_err(|_| format!("bad octave in '{s}'"))?,
        )
    };
    // Cb / B# wrap into the neighbouring octave.
    let carry = pc.div_euclid(12);
    Ok((pc.rem_euclid(12) as u8, octave.map(|o| o + carry)))
}

/// `C4` = MIDI 60.
pub fn parse_pitch(s: &str) -> Result<u8, String> {
    let (pc, octave) = split_note(s)?;
    let octave = octave.ok_or_else(|| format!("note '{s}' needs an octave"))?;
    let midi = (octave + 1) * 12 + pc as i32;
    if (0..=127).contains(&midi) {
        Ok(midi as u8)
    } else {
        Err(format!("note '{s}' is out of range"))
    }
}

/// Note value (1/2/4/8/16, optional trailing `.`) to beats.
pub fn value_beats(s: &str) -> Result<f32, String> {
    let (digits, dotted) = match s.strip_suffix('.') {
        Some(d) => (d, true),
        None => (s, false),
    };
    let v: u32 = digits.parse().map_err(|_| format!("bad value '{s}'"))?;
    if !matches!(v, 1 | 2 | 4 | 8 | 16) {
        return Err(format!("unsupported value '{s}'"));
    }
    let beats = 4.0 / v as f32;
    Ok(if dotted { beats * 1.5 } else { beats })
}

pub fn parse_notation(s: &str, hand: Hand, velocity: u8) -> Result<Vec<LessonNote>, String> {
    let mut notes = Vec::new();
    let mut at = 0.0f32;
    for token in s.split_whitespace() {
        let (pitches, value) = token
            .split_once('/')
            .ok_or_else(|| format!("token '{token}' needs /<value>"))?;
        let len = value_beats(value).map_err(|e| format!("{e} in '{token}'"))?;
        if pitches != "r" {
            for p in pitches.split('+') {
                notes.push(LessonNote {
                    hand,
                    pitch: parse_pitch(p)?,
                    start_beats: at,
                    len_beats: len,
                    velocity,
                });
            }
        }
        at += len;
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notation_values_and_rests() {
        let n = parse_notation("C4/4 r/4 D4/2.", Hand::Right, 80).unwrap();
        assert_eq!(n.len(), 2);
        assert_eq!((n[0].pitch, n[0].start_beats, n[0].len_beats), (60, 0.0, 1.0));
        assert_eq!((n[1].pitch, n[1].start_beats, n[1].len_beats), (62, 2.0, 3.0));
    }

    #[test]
    fn notation_accidentals_and_chords() {
        let n = parse_notation("F#4+A4/4 Bb3/8", Hand::Left, 70).unwrap();
        let p: Vec<_> = n.iter().map(|x| (x.pitch, x.start_beats, x.len_beats)).collect();
        assert_eq!(p, vec![(66, 0.0, 1.0), (69, 0.0, 1.0), (58, 1.0, 0.5)]);
        assert!(n.iter().all(|x| x.hand == Hand::Left && x.velocity == 70));
    }

    #[test]
    fn notation_rejects_garbage() {
        for bad in ["H4/4", "C4/3", "C4", "C/4", "C4/", "C4/4.5", "C4+/4", "C99/4"] {
            assert!(parse_notation(bad, Hand::Right, 80).is_err(), "{bad}");
        }
        assert_eq!(parse_pitch("B#3"), Ok(60));
        assert_eq!(parse_pitch("Cb4"), Ok(59));
    }
}
