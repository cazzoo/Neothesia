//! Monophonic note detection on raw audio. Pure: no audio device, no clock.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedNote {
    pub note: u8,
    pub on: bool,
    pub velocity: u8,
    /// Sample index, relative to the start of the frame passed to `process`, at which the
    /// analysis window that produced this event ended (0 if it ended in an earlier frame).
    pub offset_samples: usize,
}

pub trait NoteDetector: Send {
    fn process(&mut self, frame: &[f32]) -> Vec<DetectedNote>;
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectorConfig {
    pub sample_rate: u32,
    pub threshold_db: f32,
}

use pitch_detection::detector::{PitchDetector, mcleod::McLeodDetector};

/// Reference window length at 44.1 kHz (about 46 ms); scaled with the sample rate.
const WINDOW_44K: usize = 2048;
const REF_RATE: u32 = 44_100;
/// Minimum McLeod clarity for a pitch to count.
const CLARITY: f32 = 0.8;
/// Clarity needed from the long window: fewer periods fit, so clarity peaks lower.
const CLARITY_LONG: f32 = 0.55;
/// Hysteresis below the threshold before a held note is released.
const RELEASE_DB: f32 = 3.0;
/// Level rise that counts as a new strike of the held note.
const RESTRIKE_DB: f32 = 6.0;
/// Windows after an onset during which a restrike is not considered.
const RESTRIKE_REFRACTORY: u32 = 2;
/// Consecutive windows a note must be stable before it starts.
const STABLE_WINDOWS: u32 = 2;

/// `McLeodDetector` keeps its scratch buffers in `Rc`s, which makes it `!Send`.
struct SendMcLeod(McLeodDetector<f32>);

// SAFETY: the `Rc`s inside are created by, and only ever reachable through, this one value
// (`McLeodDetector` never hands them out). Moving the whole value to another thread moves
// every reference count with it, so no two threads can touch the same `Rc`.
unsafe impl Send for SendMcLeod {}

pub struct MonophonicDetector {
    cfg: DetectorConfig,
    window: usize,
    hop: usize,
    pitch: SendMcLeod,
    /// Twice the window, only consulted when the short one hears no pitch (lowest notes).
    pitch_long: SendMcLeod,
    buf: Vec<f32>,
    /// Absolute index of the next sample.
    total: u64,
    /// Samples since the last analysed window ended.
    since_hop: usize,
    /// Note currently sounding.
    active: Option<Active>,
    /// Candidate note and how many consecutive windows it was heard.
    pending: Option<(u8, u32)>,
}

struct Active {
    note: u8,
    /// Lowest level since the last onset; a rise above it signals a re-strike.
    floor_db: f32,
    windows: u32,
}

impl MonophonicDetector {
    pub fn new(cfg: DetectorConfig) -> Self {
        // The FFT behind the pitch detector wants a power of two: the nearest one to the
        // ~46 ms reference window (2048 at both 44.1 and 48 kHz).
        let ideal = WINDOW_44K as f64 * cfg.sample_rate.max(1) as f64 / REF_RATE as f64;
        let window = 2usize.pow(ideal.log2().round().max(6.0) as u32);
        let hop = window / 2;
        Self {
            cfg,
            window,
            hop,
            pitch: SendMcLeod(McLeodDetector::new(window, window / 2)),
            pitch_long: SendMcLeod(McLeodDetector::new(window * 2, window)),
            buf: Vec::with_capacity(window * 2),
            total: 0,
            since_hop: 0,
            active: None,
            pending: None,
        }
    }

    pub fn set_threshold_db(&mut self, db: f32) {
        self.cfg.threshold_db = db;
    }

    fn velocity(&self, level_db: f32) -> u8 {
        let t = (level_db - self.cfg.threshold_db) / 40.0;
        (1.0 + t.clamp(0.0, 1.0) * 126.0).round() as u8
    }

    fn note_of(&mut self, window: &[f32]) -> Option<u8> {
        let rate = self.cfg.sample_rate as usize;
        let mut found = self.pitch.0.get_pitch(window, rate, 0.0, CLARITY);
        if found.is_none() && self.buf.len() >= self.window * 2 {
            // Periods longer than half a window (below ~45 Hz) need a longer look.
            let long = &self.buf[self.buf.len() - self.window * 2..];
            found = self.pitch_long.0.get_pitch(long, rate, 0.0, CLARITY_LONG);
        }
        freq_to_midi(found?.frequency)
    }

    /// Analyses the window currently at the end of `buf`.
    fn analyse(&mut self, offset: usize, out: &mut Vec<DetectedNote>) {
        let window = self.buf[self.buf.len() - self.window..].to_vec();
        let level = rms_db(&window);
        let threshold = self.cfg.threshold_db;
        let ev = |note, on, velocity| DetectedNote {
            note,
            on,
            velocity,
            offset_samples: offset,
        };

        if let Some(active) = &mut self.active {
            if level < threshold - RELEASE_DB {
                out.push(ev(active.note, false, 0));
                self.active = None;
                self.pending = None;
                return;
            }
            let note = active.note;
            active.windows += 1;
            let rise = level - active.floor_db;
            let refractory = active.windows <= RESTRIKE_REFRACTORY;
            active.floor_db = active.floor_db.min(level);
            let heard = self.note_of(&window);
            match heard {
                Some(n) if n != note => {
                    // Different pitch: it must hold for STABLE_WINDOWS before we switch.
                    let count = match self.pending {
                        Some((p, c)) if p == n => c + 1,
                        _ => 1,
                    };
                    if count >= STABLE_WINDOWS {
                        out.push(ev(note, false, 0));
                        out.push(ev(n, true, self.velocity(level)));
                        self.active = Some(Active {
                            note: n,
                            floor_db: level,
                            windows: 0,
                        });
                        self.pending = None;
                    } else {
                        self.pending = Some((n, count));
                    }
                }
                other => {
                    self.pending = None;
                    if other == Some(note) && !refractory && rise >= RESTRIKE_DB {
                        out.push(ev(note, false, 0));
                        out.push(ev(note, true, self.velocity(level)));
                        self.active = Some(Active {
                            note,
                            floor_db: level,
                            windows: 0,
                        });
                    }
                }
            }
            return;
        }

        if level < threshold {
            self.pending = None;
            return;
        }
        match self.note_of(&window) {
            Some(n) => {
                let count = match self.pending {
                    Some((p, c)) if p == n => c + 1,
                    _ => 1,
                };
                if count >= STABLE_WINDOWS {
                    out.push(ev(n, true, self.velocity(level)));
                    self.active = Some(Active {
                        note: n,
                        floor_db: level,
                        windows: 0,
                    });
                    self.pending = None;
                } else {
                    self.pending = Some((n, count));
                }
            }
            None => self.pending = None,
        }
    }
}

impl NoteDetector for MonophonicDetector {
    fn process(&mut self, frame: &[f32]) -> Vec<DetectedNote> {
        let mut out = Vec::new();
        let frame_start = self.total;
        for (i, &s) in frame.iter().enumerate() {
            self.buf.push(s);
            self.since_hop += 1;
            if self.buf.len() >= self.window && self.since_hop >= self.hop {
                self.since_hop = 0;
                let window_end = self.total + i as u64 + 1;
                let offset = window_end.saturating_sub(frame_start) as usize;
                self.analyse(offset.min(frame.len()), &mut out);
                // Keep only what the next window needs.
                let keep = self.window * 2 - self.hop;
                if self.buf.len() > keep {
                    self.buf.drain(..self.buf.len() - keep);
                }
            }
        }
        self.total += frame.len() as u64;
        out
    }
}

/// Level of `frame` in dBFS (RMS); silence maps to -120.
pub fn rms_db(frame: &[f32]) -> f32 {
    if frame.is_empty() {
        return -120.0;
    }
    let mean = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
    if mean <= 1e-12 {
        -120.0
    } else {
        10.0 * mean.log10()
    }
}

/// Nearest MIDI note of `hz` (A4 = 440 Hz), restricted to the piano range 21..=108.
pub fn freq_to_midi(hz: f32) -> Option<u8> {
    if !hz.is_finite() || hz <= 0.0 {
        return None;
    }
    let n = (69.0 + 12.0 * (hz / 440.0).log2()).round();
    (21.0..=108.0).contains(&n).then_some(n as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn hz(note: u8) -> f32 {
        440.0 * 2f32.powf((note as f32 - 69.0) / 12.0)
    }

    fn db_to_amp(db: f32) -> f32 {
        10f32.powf(db / 20.0)
    }

    /// Sine at `amp_db` dBFS peak.
    fn sine(f: f32, secs: f32, rate: u32, amp_db: f32) -> Vec<f32> {
        let n = (secs * rate as f32) as usize;
        let a = db_to_amp(amp_db);
        (0..n)
            .map(|i| a * (TAU * f * i as f32 / rate as f32).sin())
            .collect()
    }

    /// Fundamental + harmonics 2..=6, exponential decay (tau seconds), peak ~`amp_db`.
    fn piano(note: u8, secs: f32, rate: u32, amp_db: f32, tau: f32) -> Vec<f32> {
        const H: [f32; 6] = [1.0, 0.6, 0.4, 0.25, 0.15, 0.1];
        let norm: f32 = H.iter().sum();
        let n = (secs * rate as f32) as usize;
        let a = db_to_amp(amp_db) / norm;
        let f0 = hz(note);
        (0..n)
            .map(|i| {
                let t = i as f32 / rate as f32;
                let s: f32 = H
                    .iter()
                    .enumerate()
                    .map(|(k, h)| h * (TAU * f0 * (k + 1) as f32 * t).sin())
                    .sum();
                a * s * (-t / tau).exp()
            })
            .collect()
    }

    fn silence(secs: f32, rate: u32) -> Vec<f32> {
        vec![0.0; (secs * rate as f32) as usize]
    }

    fn noise(secs: f32, rate: u32, amp_db: f32) -> Vec<f32> {
        let mut x: u32 = 12345;
        let a = db_to_amp(amp_db);
        (0..(secs * rate as f32) as usize)
            .map(|_| {
                x = x.wrapping_mul(1664525).wrapping_add(1013904223);
                a * ((x >> 8) as f32 / (1u32 << 23) as f32 - 1.0)
            })
            .collect()
    }

    /// Feeds in odd-sized chunks to exercise internal buffering.
    fn run(signal: &[f32], rate: u32, threshold_db: f32) -> Vec<DetectedNote> {
        let mut d = MonophonicDetector::new(DetectorConfig {
            sample_rate: rate,
            threshold_db,
        });
        signal.chunks(733).flat_map(|c| d.process(c)).collect()
    }

    fn ons(ev: &[DetectedNote]) -> Vec<u8> {
        ev.iter().filter(|e| e.on).map(|e| e.note).collect()
    }

    fn offs(ev: &[DetectedNote]) -> Vec<u8> {
        ev.iter().filter(|e| !e.on).map(|e| e.note).collect()
    }

    #[test]
    fn freq_to_midi_basics() {
        assert_eq!(freq_to_midi(440.0), Some(69));
        assert_eq!(freq_to_midi(27.5), Some(21));
        assert_eq!(freq_to_midi(4186.0), Some(108));
        assert_eq!(freq_to_midi(20.0), None);
        assert_eq!(freq_to_midi(5000.0), None);
        assert_eq!(freq_to_midi(f32::NAN), None);
        assert_eq!(freq_to_midi(-5.0), None);
    }

    #[test]
    fn rms_db_levels() {
        assert_eq!(rms_db(&[]), -120.0);
        assert_eq!(rms_db(&[0.0; 64]), -120.0);
        // Full-scale square wave is 0 dBFS RMS.
        assert!(rms_db(&[1.0, -1.0, 1.0, -1.0]).abs() < 1e-3);
        // Sine at -20 dBFS peak is about -23 dBFS RMS.
        let s = sine(440.0, 0.5, 44100, -20.0);
        assert!((rms_db(&s) + 23.0).abs() < 0.1);
    }

    #[test]
    fn sine_notes_detected() {
        for note in [57u8, 60, 69, 84] {
            let mut sig = silence(0.1, 44100);
            sig.extend(sine(hz(note), 0.5, 44100, -20.0));
            sig.extend(silence(0.3, 44100));
            let ev = run(&sig, 44100, -50.0);
            assert_eq!(ons(&ev), vec![note], "note {note}: {ev:?}");
            assert_eq!(offs(&ev), vec![note], "note {note}: {ev:?}");
            assert!(ev[0].velocity >= 1);
        }
    }

    #[test]
    fn harmonic_rich_a2_not_octave_up() {
        let mut sig = piano(45, 0.8, 44100, -20.0, 1.5);
        sig.extend(silence(0.3, 44100));
        let ev = run(&sig, 44100, -50.0);
        assert_eq!(ons(&ev), vec![45], "{ev:?}");
    }

    #[test]
    fn rates_44k_and_48k_agree() {
        let notes = [48u8, 60, 72];
        let go = |rate: u32| {
            let mut sig = Vec::new();
            for n in notes {
                sig.extend(silence(0.15, rate));
                sig.extend(piano(n, 0.5, rate, -20.0, 1.5));
            }
            sig.extend(silence(0.3, rate));
            ons(&run(&sig, rate, -50.0))
        };
        assert_eq!(go(44100), notes.to_vec());
        assert_eq!(go(48000), notes.to_vec());
    }

    #[test]
    fn silence_and_noise_below_threshold_no_notes() {
        assert!(run(&silence(1.0, 44100), 44100, -50.0).is_empty());
        assert!(run(&noise(2.0, 44100, -60.0), 44100, -50.0).is_empty());
    }

    #[test]
    fn sustained_decay_single_on_off() {
        // Peak -12 dBFS, tau 1.5 s: crosses -50 dB threshold slowly within 3 s.
        let sig = piano(60, 3.0, 44100, -12.0, 0.5);
        let ev = run(&sig, 44100, -50.0);
        assert_eq!(ons(&ev), vec![60], "{ev:?}");
        assert_eq!(offs(&ev), vec![60], "{ev:?}");
        assert!(ev[0].on && !ev[1].on);
    }

    #[test]
    fn restrike_same_note_two_ons() {
        let mut sig = piano(60, 0.4, 44100, -20.0, 0.25);
        sig.extend(piano(60, 0.6, 44100, -20.0, 0.25));
        sig.extend(silence(0.3, 44100));
        let ev = run(&sig, 44100, -60.0);
        assert_eq!(ons(&ev), vec![60, 60], "{ev:?}");
    }

    #[test]
    fn pitch_change_off_then_on() {
        let mut sig = sine(hz(60), 0.4, 44100, -20.0);
        sig.extend(sine(hz(64), 0.4, 44100, -20.0));
        let ev = run(&sig, 44100, -50.0);
        let pairs: Vec<_> = ev.iter().map(|e| (e.note, e.on)).collect();
        assert_eq!(pairs, vec![(60, true), (60, false), (64, true)], "{ev:?}");
    }

    #[test]
    fn edges_a0_c8() {
        for note in [21u8, 108] {
            let sig = sine(hz(note), 0.8, 44100, -20.0);
            let ev = run(&sig, 44100, -50.0);
            assert_eq!(ons(&ev), vec![note], "note {note}: {ev:?}");
        }
    }

    #[test]
    fn louder_gives_higher_velocity() {
        let soft = run(&sine(hz(60), 0.4, 44100, -40.0), 44100, -60.0);
        let loud = run(&sine(hz(60), 0.4, 44100, -10.0), 44100, -60.0);
        assert!(soft[0].velocity < loud[0].velocity);
    }
}
