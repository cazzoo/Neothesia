#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum OctaveModel {
    #[default]
    NotesIncludeShift,
    NotesFixed,
}

/// Lowest MIDI note of the keyboard at octave 0.
pub const BASE_NOTE: i32 = 48;
pub const KEY_COUNT: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UpcomingNote {
    pub note: u8,
    pub start: f32,
    pub end: f32,
    pub colour: [u8; 3],
}

pub struct LightInputs<'a> {
    pub now: f32,
    pub lead: f32,
    pub brightness: f32,
    pub notes: &'a [UpcomingNote],
    pub waiting_for: &'a [u8],
    pub flashes: &'a [(u8, bool, f32)],
}

pub fn key_for_note(note: u8, octave: i8, model: OctaveModel) -> Option<usize> {
    let shift = match model {
        OctaveModel::NotesIncludeShift => 12 * octave as i32,
        OctaveModel::NotesFixed => 0,
    };
    let k = note as i32 - (BASE_NOTE + shift);
    (0..KEY_COUNT as i32).contains(&k).then_some(k as usize)
}

/// Scale a colour by `permille`/1000 and `factor_permille`/1000, rounding to nearest.
fn scale(c: [u8; 3], permille: u32, factor_permille: u32) -> [u8; 3] {
    let f = |v: u8| ((v as u32 * permille * factor_permille + 500_000) / 1_000_000) as u8;
    [f(c[0]), f(c[1]), f(c[2])]
}

pub fn light_frame(i: &LightInputs, octave: i8, model: OctaveModel) -> [[u8; 3]; 24] {
    let b = (i.brightness.clamp(0.0, 1.0) * 1000.0).round() as u32;
    let mut out = [[0u8; 3]; KEY_COUNT];
    let mut full = [false; KEY_COUNT];

    for n in i.notes {
        let Some(k) = key_for_note(n.note, octave, model) else { continue };
        if n.start <= i.now && i.now < n.end {
            out[k] = scale(n.colour, b, 1000);
            full[k] = true;
        } else if n.start > i.now && n.start <= i.now + i.lead && !full[k] {
            out[k] = scale(n.colour, b, 250);
        }
    }
    for &w in i.waiting_for {
        if let Some(k) = key_for_note(w, octave, model) {
            // Colour of the matching note if any, otherwise white.
            let colour = i
                .notes
                .iter()
                .find(|n| n.note == w)
                .map_or([255, 255, 255], |n| n.colour);
            if !full[k] {
                out[k] = scale(colour, b, 1000);
                full[k] = true;
            }
        }
    }
    for &(note, correct, until) in i.flashes {
        if until <= i.now {
            continue;
        }
        if let Some(k) = key_for_note(note, octave, model) {
            let c = if correct { [0, 255, 0] } else { [255, 0, 0] };
            out[k] = scale(c, b, 1000);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use OctaveModel::*;

    fn n(note: u8, start: f32, end: f32) -> UpcomingNote {
        UpcomingNote { note, start, end, colour: [200, 100, 50] }
    }
    fn inp<'a>(
        now: f32,
        brightness: f32,
        notes: &'a [UpcomingNote],
        waiting_for: &'a [u8],
        flashes: &'a [(u8, bool, f32)],
    ) -> LightInputs<'a> {
        LightInputs { now, lead: 2.0, brightness, notes, waiting_for, flashes }
    }

    #[test]
    fn key_mapping_both_models() {
        assert_eq!(key_for_note(60, 0, NotesIncludeShift), Some(12));
        assert_eq!(key_for_note(60, 0, NotesFixed), Some(12));
        assert_eq!(key_for_note(72, 1, NotesIncludeShift), Some(12));
        assert_eq!(key_for_note(59, 1, NotesIncludeShift), None);
        assert_eq!(key_for_note(60, 1, NotesFixed), Some(12));
        assert_eq!(key_for_note(47, 0, NotesFixed), None);
        assert_eq!(key_for_note(72, 0, NotesFixed), None);
        assert_eq!(key_for_note(71, 0, NotesFixed), Some(23));
    }

    #[test]
    fn dim_then_full_then_off() {
        let notes = [n(60, 1.0, 2.0)];
        let f = |now| light_frame(&inp(now, 1.0, &notes, &[], &[]), 0, NotesIncludeShift)[12];
        assert_eq!(f(0.0), [50, 25, 13]); // 200/4, 100/4, 50/4=12.5 -> 13
        assert_eq!(f(1.0), [200, 100, 50]);
        assert_eq!(f(2.0), [0, 0, 0]);
        let far = [n(60, 5.0, 6.0)];
        assert_eq!(light_frame(&inp(0.0, 1.0, &far, &[], &[]), 0, NotesIncludeShift)[12], [0, 0, 0]);
    }

    #[test]
    fn flash_overrides() {
        let notes = [n(60, 0.0, 2.0)];
        let fl = [(60u8, true, 1.0f32)];
        let fr = light_frame(&inp(0.5, 1.0, &notes, &[], &fl), 0, NotesIncludeShift);
        assert_eq!(fr[12], [0, 255, 0]);
        let fl = [(60u8, false, 1.0f32)];
        let fr = light_frame(&inp(0.5, 1.0, &notes, &[], &fl), 0, NotesIncludeShift);
        assert_eq!(fr[12], [255, 0, 0]);
        let fr = light_frame(&inp(1.5, 1.0, &notes, &[], &fl), 0, NotesIncludeShift);
        assert_eq!(fr[12], [200, 100, 50]); // flash expired
    }

    #[test]
    fn brightness_scales() {
        let notes = [n(60, 0.0, 2.0)];
        let fr = light_frame(&inp(0.5, 0.5, &notes, &[], &[]), 0, NotesIncludeShift);
        assert_eq!(fr[12], [100, 50, 25]);
        let fr = light_frame(&inp(0.5, 0.0, &notes, &[], &[]), 0, NotesIncludeShift);
        assert_eq!(fr[12], [0, 0, 0]);
    }

    #[test]
    fn waiting_notes_full() {
        let notes = [n(60, 0.0, 0.1)];
        let fr = light_frame(&inp(5.0, 1.0, &notes, &[60], &[]), 0, NotesIncludeShift);
        assert_eq!(fr[12], [200, 100, 50]);
        let fr = light_frame(&inp(5.0, 1.0, &[], &[61], &[]), 0, NotesIncludeShift);
        assert_eq!(fr[13], [255, 255, 255]);
    }
}
