//! Microphone calibration: pure maths and the phase state machine (no UI, no audio).

/// Seconds of silence recorded to estimate the background level.
pub const SILENCE_SECS: f64 = 2.0;
/// Number of clicks the user plays along with.
pub const CLICK_COUNT: usize = 8;
const BPM: f64 = 80.0;
/// Seconds between clicks.
pub const CLICK_INTERVAL: f64 = 60.0 / BPM;
/// Pause between the silence phase and the first click.
const LEAD_IN_SECS: f64 = 1.0;
/// Time after the last click to wait for late onsets.
const TAIL_SECS: f64 = 1.0;
/// The first clicks only help the user find the beat.
const IGNORED_CLICKS: usize = 2;
const MATCH_WINDOW_SECS: f64 = 0.3;
const MIN_ONSETS: usize = 5;
const MAX_SPREAD_MS: f32 = 80.0;
/// MIDI note of the click sound; the detector must ignore it during calibration.
pub const CLICK_NOTE: u8 = 96;
/// The only note (C4) the calibration counts as the player's response.
pub const ONSET_NOTE: u8 = 60;

/// `true` for a NoteOn of `ONSET_NOTE`; harmonics, subharmonics and the click are ignored.
pub fn is_calibration_onset(message: &midi_file::midly::MidiMessage) -> bool {
    matches!(message,
        midi_file::midly::MidiMessage::NoteOn { key, vel }
            if vel.as_int() > 0 && key.as_int() == ONSET_NOTE)
}

#[derive(Debug, Clone, PartialEq)]
pub enum CalibrationResult {
    Ok { latency_ms: f32, noise_floor_db: f32 },
    NoNotes,
    TooInconsistent,
}

impl CalibrationResult {
    /// Message for the result screen when the calibration failed.
    pub fn failure_message(&self) -> Option<&'static str> {
        match self {
            Self::Ok { .. } => None,
            Self::NoNotes => Some("No notes heard — try again"),
            Self::TooInconsistent => Some("Timing too uneven — try again"),
        }
    }
}

fn median(values: &[f32]) -> f32 {
    let mut v = values.to_vec();
    v.sort_by(|a, b| a.total_cmp(b));
    match v.len() {
        0 => 0.0,
        n if n % 2 == 1 => v[n / 2],
        n => (v[n / 2 - 1] + v[n / 2]) / 2.0,
    }
}

/// Median of the recorded levels (dBFS).
pub fn noise_floor(levels_db: &[f32]) -> f32 {
    median(levels_db)
}

/// Median delay (ms) between clicks and the onsets they caused. Clicks and onsets are in
/// seconds. The first two clicks are ignored; each later click pairs with the nearest
/// onset within ±300 ms.
pub fn latency_from_onsets(clicks: &[f64], onsets: &[f64]) -> Result<f32, CalibrationResult> {
    let offsets: Vec<f32> = clicks
        .iter()
        .skip(IGNORED_CLICKS)
        .filter_map(|&c| {
            onsets
                .iter()
                .copied()
                .filter(|o| (o - c).abs() <= MATCH_WINDOW_SECS)
                .min_by(|a, b| (a - c).abs().total_cmp(&(b - c).abs()))
                .map(|o| ((o - c) * 1000.0) as f32)
        })
        .collect();
    if offsets.len() < MIN_ONSETS {
        return Err(CalibrationResult::NoNotes);
    }
    let min = offsets.iter().copied().fold(f32::INFINITY, f32::min);
    let max = offsets.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    if max - min > MAX_SPREAD_MS {
        return Err(CalibrationResult::TooInconsistent);
    }
    // Anticipating the click gives a negative delay; the stored latency is never negative.
    Ok(median(&offsets).max(0.0))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Silence,
    /// `fired` clicks have sounded so far.
    Clicks { fired: usize },
    Done(CalibrationResult),
}

/// Silence (2 s) → 8 clicks at 80 BPM → result.
pub struct Calibration {
    start: f64,
    phase: Phase,
    levels: Vec<f32>,
    clicks: Vec<f64>,
    onsets: Vec<f64>,
}

impl Calibration {
    pub fn new(now: f64) -> Self {
        Self {
            start: now,
            phase: Phase::Silence,
            levels: Vec::new(),
            clicks: Vec::new(),
            onsets: Vec::new(),
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    fn first_click_at(&self) -> f64 {
        self.start + SILENCE_SECS + LEAD_IN_SECS
    }

    fn end_at(&self) -> f64 {
        self.first_click_at() + (CLICK_COUNT - 1) as f64 * CLICK_INTERVAL + TAIL_SECS
    }

    /// Advance with the current time, microphone level and the times of microphone
    /// note-ons since the last call. Returns `true` when a click must sound now.
    pub fn update(&mut self, now: f64, level_db: f32, note_ons: &[f64]) -> bool {
        let mut click = false;
        if matches!(self.phase, Phase::Silence) {
            self.levels.push(level_db);
            if now >= self.start + SILENCE_SECS {
                self.phase = Phase::Clicks { fired: 0 };
            }
        }
        if let Phase::Clicks { fired } = self.phase {
            self.onsets.extend_from_slice(note_ons);
            let due = self.first_click_at() + fired as f64 * CLICK_INTERVAL;
            if fired < CLICK_COUNT && now >= due {
                self.clicks.push(now);
                self.phase = Phase::Clicks { fired: fired + 1 };
                click = true;
            }
            if now >= self.end_at() {
                self.phase = Phase::Done(self.finish());
            }
        }
        click
    }

    fn finish(&self) -> CalibrationResult {
        match latency_from_onsets(&self.clicks, &self.onsets) {
            Ok(latency_ms) => CalibrationResult::Ok {
                latency_ms,
                noise_floor_db: noise_floor(&self.levels),
            },
            Err(e) => e,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks() -> Vec<f64> {
        (0..8).map(|i| 10.0 + i as f64 * 0.75).collect()
    }

    #[test]
    fn noise_floor_median() {
        assert_eq!(noise_floor(&[-50.0, -60.0, -40.0]), -50.0);
        assert_eq!(noise_floor(&[-60.0, -40.0]), -50.0);
        assert_eq!(noise_floor(&[-52.0, -52.0, -30.0, -52.0, -52.0]), -52.0);
    }

    #[test]
    fn latency_median_ignores_first_two() {
        let c = clicks();
        let jitter = [0.0, 0.0, 0.01, -0.01, 0.0, 0.01, -0.01, 0.0];
        // The first two onsets are wildly off but ignored.
        let mut onsets: Vec<f64> = c.iter().zip(jitter).map(|(c, j)| c + 0.09 + j).collect();
        onsets[0] = c[0] + 0.25;
        onsets[1] = c[1] + 0.25;
        let ms = latency_from_onsets(&c, &onsets).unwrap();
        assert!((ms - 90.0).abs() < 6.0, "{ms}");
    }

    #[test]
    fn negative_median_latency_is_clamped_to_zero() {
        let c = clicks();
        let onsets: Vec<f64> = c.iter().map(|c| c - 0.03).collect();
        assert_eq!(latency_from_onsets(&c, &onsets), Ok(0.0));
    }

    #[test]
    fn only_middle_c_counts_as_onset() {
        use midi_file::midly::{MidiMessage, num::u7};
        let on = |n| MidiMessage::NoteOn { key: u7::new(n), vel: u7::new(90) };
        assert!(is_calibration_onset(&on(60)));
        for n in [CLICK_NOTE, 48, 72, 84, 59, 61] {
            assert!(!is_calibration_onset(&on(n)), "{n}");
        }
        assert!(!is_calibration_onset(&MidiMessage::NoteOn { key: u7::new(60), vel: u7::new(0) }));
        assert!(!is_calibration_onset(&MidiMessage::NoteOff { key: u7::new(60), vel: u7::new(0) }));
    }

    #[test]
    fn latency_rejects_few_onsets() {
        let c = clicks();
        let onsets: Vec<f64> = c[2..6].iter().map(|c| c + 0.09).collect();
        assert_eq!(latency_from_onsets(&c, &onsets), Err(CalibrationResult::NoNotes));
        assert_eq!(latency_from_onsets(&c, &[]), Err(CalibrationResult::NoNotes));
    }

    #[test]
    fn latency_rejects_spread() {
        let c = clicks();
        let delays = [0.1, 0.1, 0.02, 0.14, 0.08, 0.14, 0.02, 0.1];
        let onsets: Vec<f64> = c.iter().zip(delays).map(|(c, d)| c + d).collect();
        assert_eq!(
            latency_from_onsets(&c, &onsets),
            Err(CalibrationResult::TooInconsistent)
        );
    }

    /// Runs the machine in 10 ms steps; the "player" answers each click after `delay`.
    fn run(delay: Option<f64>) -> (Calibration, Vec<bool>) {
        let mut cal = Calibration::new(0.0);
        let mut pending: Vec<f64> = Vec::new();
        let mut fired = Vec::new();
        for step in 0..1500 {
            let now = step as f64 * 0.01;
            let ons: Vec<f64> = pending.iter().copied().filter(|t| *t <= now).collect();
            pending.retain(|t| *t > now);
            if cal.update(now, -50.0, &ons) {
                fired.push(true);
                if let Some(d) = delay {
                    pending.push(now + d);
                }
            }
        }
        (cal, fired)
    }

    #[test]
    fn calibration_phases_progress() {
        let mut cal = Calibration::new(0.0);
        assert_eq!(cal.phase(), &Phase::Silence);
        cal.update(1.0, -50.0, &[]);
        assert_eq!(cal.phase(), &Phase::Silence);
        cal.update(2.0, -50.0, &[]);
        assert_eq!(cal.phase(), &Phase::Clicks { fired: 0 });

        let (cal, fired) = run(Some(0.09));
        assert_eq!(fired.len(), 8);
        match cal.phase() {
            Phase::Done(CalibrationResult::Ok { latency_ms, noise_floor_db }) => {
                assert!((latency_ms - 90.0).abs() < 15.0, "{latency_ms}");
                assert_eq!(*noise_floor_db, -50.0);
            }
            p => panic!("unexpected {p:?}"),
        }
    }

    #[test]
    fn calibration_without_notes_reports_no_notes() {
        let (cal, _) = run(None);
        assert_eq!(cal.phase(), &Phase::Done(CalibrationResult::NoNotes));
        assert_eq!(
            CalibrationResult::NoNotes.failure_message(),
            Some("No notes heard — try again")
        );
    }
}
