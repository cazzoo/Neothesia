//! Bar numbering from the MIDI tempo and time-signature maps (4/4 at 120 BPM when absent).

use midi_file::MidiFile;

const DEFAULT_TEMPO: u32 = 500_000;

/// Tempo segment: from `pulse` (at `secs`) the tempo is `us_per_quarter`.
#[derive(Debug, Clone, Copy)]
struct TempoSeg {
    pulse: u64,
    secs: f64,
    us_per_quarter: u32,
}

/// Signature segment: from bar `bar` (1-based, starting at `pulse`) bars are `pulses_per_bar` long.
#[derive(Debug, Clone, Copy)]
struct SigSeg {
    pulse: u64,
    bar: u32,
    pulses_per_bar: u64,
}

#[derive(Debug, Clone)]
pub struct BarMap {
    ppq: f64,
    tempos: Vec<TempoSeg>,
    sigs: Vec<SigSeg>,
}

impl BarMap {
    /// `tempos`: (pulse, microseconds per quarter); `sigs`: (pulse, numerator, denominator).
    pub fn new(ppq: u16, tempos: &[(u64, u32)], sigs: &[(u64, u8, u8)]) -> Self {
        let ppq = if ppq == 0 { 480 } else { ppq } as f64;

        let mut t: Vec<(u64, u32)> = tempos.iter().copied().filter(|(_, us)| *us > 0).collect();
        t.sort_by_key(|(p, _)| *p);
        if t.first().is_none_or(|(p, _)| *p > 0) {
            t.insert(0, (0, DEFAULT_TEMPO));
        }
        let mut segs: Vec<TempoSeg> = Vec::with_capacity(t.len());
        for (pulse, us) in t {
            let secs = match segs.last() {
                Some(prev) => {
                    prev.secs + (pulse - prev.pulse) as f64 / ppq * prev.us_per_quarter as f64 / 1e6
                }
                None => 0.0,
            };
            segs.push(TempoSeg { pulse, secs, us_per_quarter: us });
        }

        let mut s: Vec<(u64, u8, u8)> = sigs
            .iter()
            .copied()
            .filter(|(_, n, d)| *n > 0 && *d > 0)
            .collect();
        s.sort_by_key(|(p, _, _)| *p);
        if s.first().is_none_or(|(p, _, _)| *p > 0) {
            s.insert(0, (0, 4, 4));
        }
        let mut sig_segs: Vec<SigSeg> = Vec::with_capacity(s.len());
        for (pulse, n, d) in s {
            let pulses_per_bar = ((n as f64 * ppq * 4.0 / d as f64).round() as u64).max(1);
            let bar = match sig_segs.last() {
                Some(prev) => {
                    prev.bar + ((pulse - prev.pulse).div_ceil(prev.pulses_per_bar)) as u32
                }
                None => 1,
            };
            sig_segs.push(SigSeg { pulse, bar, pulses_per_bar });
        }

        Self { ppq, tempos: segs, sigs: sig_segs }
    }

    pub fn from_file(file: &MidiFile) -> Self {
        let tempos: Vec<(u64, u32)> = file
            .tempo_track
            .events()
            .iter()
            .map(|e| (e.absolute_pulses, e.tempo))
            .collect();
        let sigs: Vec<(u64, u8, u8)> = file
            .time_signatures
            .iter()
            .map(|e| (e.absolute_pulses, e.numerator, e.denominator))
            .collect();
        Self::new(file.tempo_track.pulses_per_quarter_note(), &tempos, &sigs)
    }

    /// Segment before partition index `n` (segments are sorted; the first one is the fallback).
    fn tempo_seg(&self, n: usize) -> &TempoSeg {
        &self.tempos[n.saturating_sub(1)]
    }

    fn sig_seg(&self, n: usize) -> &SigSeg {
        &self.sigs[n.saturating_sub(1)]
    }

    fn pulses_to_secs(&self, pulse: f64) -> f64 {
        let seg = self.tempo_seg(self.tempos.partition_point(|s| s.pulse as f64 <= pulse));
        seg.secs + (pulse - seg.pulse as f64) / self.ppq * seg.us_per_quarter as f64 / 1e6
    }

    fn secs_to_pulses(&self, secs: f64) -> f64 {
        let seg = self.tempo_seg(self.tempos.partition_point(|s| s.secs <= secs));
        seg.pulse as f64 + (secs - seg.secs) * 1e6 / seg.us_per_quarter as f64 * self.ppq
    }

    fn bar_start_pulse(&self, bar: u32) -> f64 {
        let bar = bar.max(1);
        let seg = self.sig_seg(self.sigs.partition_point(|s| s.bar <= bar));
        seg.pulse as f64 + (bar - seg.bar) as f64 * seg.pulses_per_bar as f64
    }

    /// 1-based bar containing song time `t` (seconds); times before the start are bar 1.
    pub fn bar_at(&self, t: f32) -> u32 {
        if !t.is_finite() || t <= 0.0 {
            return 1;
        }
        let pulse = self.secs_to_pulses(t as f64);
        let seg = self.sig_seg(self.sigs.partition_point(|s| s.pulse as f64 <= pulse));
        let bars = ((pulse - seg.pulse as f64) / seg.pulses_per_bar as f64).floor().max(0.0);
        seg.bar + bars as u32
    }

    /// Tempo in beats per minute (quarter notes) at song time `secs`.
    pub fn bpm_at(&self, secs: f32) -> f32 {
        let seg = self.tempo_seg(self.tempos.partition_point(|s| s.secs <= secs as f64));
        (60_000_000.0 / seg.us_per_quarter as f64) as f32
    }

    /// Start of bar `first` and end of bar `last` in seconds.
    pub fn bar_range_secs(&self, first: u32, last: u32) -> (f32, f32) {
        let last = last.max(first);
        let start = self.pulses_to_secs(self.bar_start_pulse(first));
        let end = self.pulses_to_secs(self.bar_start_pulse(last + 1));
        (start as f32, end as f32)
    }

    /// Is `t` within `tol_s` of an 8th-note subdivision of the beat grid?
    pub fn is_on_eighth_grid(&self, t: f32, tol_s: f32) -> bool {
        let pulse = self.secs_to_pulses(t.max(0.0) as f64);
        let eighth = self.ppq / 2.0;
        let nearest = (pulse / eighth).round() * eighth;
        (self.pulses_to_secs(nearest) - t as f64).abs() <= tol_s as f64
    }
}

/// The bar map of a lesson: constant `bpm` and `beats_per_bar` quarter-note beats.
pub fn lesson_bar_map(bpm: f32, beats_per_bar: u8) -> BarMap {
    let us = if bpm.is_finite() && bpm > 0.0 { (60_000_000.0 / bpm as f64) as u32 } else { DEFAULT_TEMPO };
    BarMap::new(480, &[(0, us)], &[(0, beats_per_bar.max(1), 4)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lesson_map_uses_own_tempo_and_meter() {
        let b = lesson_bar_map(60.0, 3);
        assert_eq!(b.bar_at(2.9), 1);
        assert_eq!(b.bar_at(3.0), 2);
        // 60 BPM: an eighth is 0.5 s, so 0.5 is on the grid but not at the 120 BPM map.
        assert!(b.is_on_eighth_grid(0.5, 0.04));
        assert!(!BarMap::new(480, &[], &[]).is_on_eighth_grid(0.6, 0.04));
        assert!(!b.is_on_eighth_grid(0.6, 0.04));
    }

    #[test]
    fn bars_default_4_4_120() {
        let b = BarMap::new(480, &[], &[]);
        assert_eq!(b.bar_at(0.0), 1);
        assert_eq!(b.bar_at(1.99), 1);
        assert_eq!(b.bar_at(2.0), 2);
        assert_eq!(b.bar_at(-1.0), 1);
        assert_eq!(b.bar_range_secs(2, 3), (2.0, 6.0));
    }

    #[test]
    fn bars_tempo_change() {
        // 120 BPM, then 60 BPM at the start of bar 3 (pulse 2 * 1920).
        let b = BarMap::new(480, &[(0, 500_000), (3840, 1_000_000)], &[]);
        assert_eq!(b.bar_range_secs(3, 3), (4.0, 8.0));
        assert!((b.bar_range_secs(4, 4).0 - 8.0).abs() < 1e-4);
        assert_eq!(b.bar_at(7.9), 3);
        assert_eq!(b.bar_at(8.0), 4);
    }

    #[test]
    fn bars_tempo_change_mid_bar() {
        // 60 BPM from the middle of bar 1: bar 1 = 1 s + 2 s.
        let b = BarMap::new(480, &[(960, 1_000_000)], &[]);
        assert!((b.bar_range_secs(2, 2).0 - 3.0).abs() < 1e-4);
        assert_eq!(b.bar_at(2.9), 1);
        assert_eq!(b.bar_at(3.1), 2);
    }

    #[test]
    fn bars_3_4() {
        let b = BarMap::new(480, &[], &[(0, 3, 4)]);
        assert_eq!(b.bar_at(1.4), 1);
        assert_eq!(b.bar_at(1.5), 2);
        assert_eq!(b.bar_range_secs(2, 2), (1.5, 3.0));
        // 4/4 then 3/4 from bar 3.
        let b = BarMap::new(480, &[], &[(0, 4, 4), (3840, 3, 4)]);
        assert_eq!(b.bar_at(4.0), 3);
        assert_eq!(b.bar_at(5.5), 4);
        assert_eq!(b.bar_range_secs(4, 4), (5.5, 7.0));
    }

    #[test]
    fn from_file_reads_tempo_and_signature() {
        use crate::course::smf::{render_smf, Hand, LessonNote};
        let notes = [LessonNote { hand: Hand::Right, pitch: 60, start_beats: 0.0, len_beats: 1.0, velocity: 80 }];
        let file = midi_file::MidiFile::from_bytes("t", &render_smf(&notes, 120.0, 3)).unwrap();
        let b = BarMap::from_file(&file);
        assert_eq!(b.bar_at(1.4), 1);
        assert_eq!(b.bar_at(1.5), 2);
    }

    #[test]
    fn bpm_follows_tempo_changes() {
        let b = BarMap::new(480, &[(0, 500_000), (3840, 1_000_000)], &[]);
        assert!((b.bpm_at(0.0) - 120.0).abs() < 1e-3);
        assert!((b.bpm_at(4.5) - 60.0).abs() < 1e-3);
    }

    #[test]
    fn eighth_grid() {
        let b = BarMap::new(480, &[], &[]);
        assert!(b.is_on_eighth_grid(0.25, 0.01));
        assert!(b.is_on_eighth_grid(1.0, 0.01));
        assert!(!b.is_on_eighth_grid(0.125, 0.01));
    }
}
