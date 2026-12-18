//! What the score screen shows beyond the hit counts: time played, average timing,
//! accuracy over the song, the session settings and the comparison with the best run.

use crate::coach::recorder::{NoteOutcome, RunRecord};

/// Bars in the score screen's accuracy timeline.
pub const TIMELINE_BUCKETS: usize = 12;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RunSummary {
    /// Seconds the player was actually playing (pauses excluded).
    pub played_secs: f32,
    /// Length of the song in song seconds.
    pub song_secs: f32,
    /// Mean signed timing of the hit notes in ms (negative: early). `None` without hits.
    pub avg_offset_ms: Option<f32>,
    /// Hit fraction per slice of the song, start to end; `None` for a slice without notes.
    pub timeline: Vec<Option<f32>>,
    /// "Practice · Medium · 100 % speed"
    pub settings: String,
}

impl RunSummary {
    pub fn from_run(run: &RunRecord, song_secs: f32, played_secs: f32, settings: String) -> Self {
        let hits: Vec<f32> = run
            .notes
            .iter()
            .filter_map(|n| match n.outcome {
                NoteOutcome::Hit { timing_ms } => Some(timing_ms),
                NoteOutcome::Miss => None,
            })
            .collect();
        let avg_offset_ms = (!hits.is_empty()).then(|| hits.iter().sum::<f32>() / hits.len() as f32);
        Self {
            played_secs,
            song_secs,
            avg_offset_ms,
            timeline: timeline(run, song_secs, TIMELINE_BUCKETS),
            settings,
        }
    }
}

/// Hit fraction of the notes in each of `buckets` equal slices of the song.
pub fn timeline(run: &RunRecord, song_secs: f32, buckets: usize) -> Vec<Option<f32>> {
    let mut hit = vec![0u32; buckets];
    let mut all = vec![0u32; buckets];
    let span = song_secs.max(1e-3);
    for n in &run.notes {
        let i = ((n.time_s / span * buckets as f32) as usize).min(buckets.saturating_sub(1));
        all[i] += 1;
        if matches!(n.outcome, NoteOutcome::Hit { .. }) {
            hit[i] += 1;
        }
    }
    all.iter()
        .zip(&hit)
        .map(|(&a, &h)| (a > 0).then(|| h as f32 / a as f32))
        .collect()
}

/// "m:ss"
pub fn mmss(secs: f32) -> String {
    let s = secs.max(0.0).round() as u32;
    format!("{}:{:02}", s / 60, s % 60)
}

/// "+12 ms late", "8 ms early", "on time", or "–" without hits.
pub fn offset_text(ms: Option<f32>) -> String {
    match ms {
        None => "\u{2013}".to_string(),
        Some(ms) if ms.abs() < 1.0 => "on time".to_string(),
        Some(ms) if ms < 0.0 => format!("{:.0} ms early", -ms),
        Some(ms) => format!("{ms:.0} ms late"),
    }
}

/// Comparison with the best earlier score of the song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VsBest {
    /// No earlier score.
    FirstRun,
    /// Points above (positive) or below the earlier best.
    Delta(i64),
}

impl VsBest {
    pub fn new(score: u64, previous_best: Option<u64>) -> Self {
        match previous_best {
            None => VsBest::FirstRun,
            Some(best) => VsBest::Delta(score as i64 - best as i64),
        }
    }

    /// A new best: beats the earlier best, or a first run that scored.
    pub fn is_new_best(&self, score: u64) -> bool {
        match self {
            VsBest::FirstRun => score > 0,
            VsBest::Delta(d) => *d > 0,
        }
    }

    pub fn text(&self) -> String {
        match self {
            VsBest::FirstRun => "First run".to_string(),
            VsBest::Delta(0) => "Equal to your best".to_string(),
            VsBest::Delta(d) if *d > 0 => format!("+{} pts", group_thousands(*d as u64)),
            VsBest::Delta(d) => format!("\u{2212}{} pts", group_thousands(d.unsigned_abs())),
        }
    }
}

/// 15000 -> "15,000"
pub fn group_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Song title from a file name: "Moonlight Sonata.mid" -> "Moonlight Sonata".
pub fn song_title(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    for ext in [".midi", ".mid", ".kar"] {
        if lower.ends_with(ext) {
            return &name[..name.len() - ext.len()];
        }
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::recorder::NoteRecord;
    use crate::course::smf::Hand;

    fn note(time_s: f32, outcome: NoteOutcome) -> NoteRecord {
        NoteRecord { time_s, pitch: 60, hand: Hand::Right, outcome, wrong_near: 0 }
    }

    fn run(notes: Vec<NoteRecord>) -> RunRecord {
        RunRecord { song_key: "k".into(), started_at: 0, speed: 1.0, timed: true, notes }
    }

    #[test]
    fn offset_and_timeline_from_the_run() {
        let r = run(vec![
            note(0.5, NoteOutcome::Hit { timing_ms: -20.0 }),
            note(1.0, NoteOutcome::Hit { timing_ms: 40.0 }),
            note(9.5, NoteOutcome::Miss),
        ]);
        let s = RunSummary::from_run(&r, 10.0, 12.0, "Play".into());
        assert_eq!(s.avg_offset_ms, Some(10.0));
        assert_eq!(s.timeline.len(), TIMELINE_BUCKETS);
        assert_eq!(s.timeline[0], Some(1.0));
        assert_eq!(s.timeline[TIMELINE_BUCKETS - 1], Some(0.0));
        assert_eq!(s.timeline[5], None, "no notes in the middle");
    }

    #[test]
    fn no_hits_means_no_offset() {
        let s = RunSummary::from_run(&run(vec![note(1.0, NoteOutcome::Miss)]), 2.0, 2.0, String::new());
        assert_eq!(s.avg_offset_ms, None);
        assert_eq!(offset_text(None), "\u{2013}");
    }

    #[test]
    fn note_at_the_very_end_lands_in_the_last_slice() {
        let t = timeline(&run(vec![note(10.0, NoteOutcome::Miss)]), 10.0, 4);
        assert_eq!(t, vec![None, None, None, Some(0.0)]);
    }

    #[test]
    fn texts() {
        assert_eq!(mmss(272.4), "4:32");
        assert_eq!(mmss(5.0), "0:05");
        assert_eq!(offset_text(Some(12.4)), "12 ms late");
        assert_eq!(offset_text(Some(-8.0)), "8 ms early");
        assert_eq!(offset_text(Some(0.3)), "on time");
        assert_eq!(group_thousands(15000), "15,000");
        assert_eq!(group_thousands(999), "999");
        assert_eq!(group_thousands(1234567), "1,234,567");
        assert_eq!(song_title("Etude 000.mid"), "Etude 000");
        assert_eq!(song_title("Song.MIDI"), "Song");
        assert_eq!(song_title("Lesson"), "Lesson");
    }

    #[test]
    fn personal_best() {
        assert_eq!(VsBest::new(500, None), VsBest::FirstRun);
        assert!(VsBest::new(500, None).is_new_best(500));
        assert!(!VsBest::new(0, None).is_new_best(0));
        let up = VsBest::new(16000, Some(1000));
        assert_eq!(up.text(), "+15,000 pts");
        assert!(up.is_new_best(16000));
        let down = VsBest::new(1000, Some(1500));
        assert_eq!(down.text(), "\u{2212}500 pts");
        assert!(!down.is_new_best(1000));
        assert_eq!(VsBest::new(7, Some(7)).text(), "Equal to your best");
    }
}
