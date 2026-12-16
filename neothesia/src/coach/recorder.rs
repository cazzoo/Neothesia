//! Per-note run recording. The scene only pushes key presses while playing; the run is
//! built (expectations matched to presses) once, when the song ends.

use crate::course::smf::Hand;
use midi_file::{MidiNote, MidiTrack};
use rusqlite::params;

use crate::song_library::database::{Result, SqliteSongRepository};

/// The "Okay" timing window: a hit later or earlier than this counts as an error.
pub const OKAY_WINDOW_MS: f32 = 200.0;
/// Window (song seconds) inside which a press hits an expected note at `speed`: constant in
/// real time, so a slow run is no more forgiving than full speed. Used by live scoring,
/// lesson rungs and the run recorder alike. Exactly 0.2 s at 1.0x.
pub fn hit_window_song_secs(speed: f32) -> f32 {
    let speed = if speed.is_finite() && speed > 0.0 { speed } else { 1.0 };
    OKAY_WINDOW_MS / 1000.0 * speed
}

/// Run key of a passage drill on the song at `song_path`.
pub fn drill_key(song_path: &str) -> String {
    format!("{DRILL_PREFIX}{song_path}")
}

pub const DRILL_PREFIX: &str = "drill:";
pub const LESSON_PREFIX: &str = "lesson:";

/// Is `key` a plain song (not a lesson or drill)? Only these feed a song's section analysis.
pub fn is_song_key(key: &str) -> bool {
    !key.starts_with(DRILL_PREFIX) && !key.starts_with(LESSON_PREFIX)
}

/// A run counts as timed only when it was played straight through: not in wait mode, and
/// without seeking, looping or a speed change (`disturbed`).
pub fn run_timed(wait_mode: bool, disturbed: bool) -> bool {
    !wait_mode && !disturbed
}

/// Notes the player is meant to play in a normal run: interactive channels (never the
/// drum channel 9) inside the keyboard `range`, accepted by `scored`; same-pitch notes
/// starting within 10 ms (doubled parts) count once. Times get `offset` added; sorted by time.
pub fn expected_notes(
    tracks: &[MidiTrack],
    config: &crate::song::SongConfig,
    range: &std::ops::RangeInclusive<u8>,
    scored: impl Fn(&MidiNote) -> bool,
    map: Option<(usize, usize)>,
    offset: f32,
) -> Vec<(f32, u8, Hand)> {
    let interactive = |n: &MidiNote| {
        n.channel != 9
            && config
                .tracks
                .iter()
                .find(|t| t.track_id == n.track_id)
                .and_then(|t| t.channels.iter().find(|c| c.channel == n.channel))
                .is_none_or(|c| c.interactive)
    };
    let mut all: Vec<(f32, u8, Hand)> = tracks
        .iter()
        .flat_map(|t| t.notes.iter())
        .filter(|n| interactive(n) && range.contains(&n.note) && scored(n))
        .map(|n| (n.start.as_secs_f32(), n.note, hand_for(n, map)))
        .collect();
    all.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.total_cmp(&b.0)));
    let mut out: Vec<(f32, u8, Hand)> = Vec::with_capacity(all.len());
    for n in all {
        match out.last() {
            Some(prev) if prev.1 == n.1 && n.0 - prev.0 <= DOUBLED_NOTE_SECS => {}
            _ => out.push(n),
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    for n in &mut out {
        n.0 += offset;
    }
    out
}

/// Same-pitch notes starting this close together are one expectation.
const DOUBLED_NOTE_SECS: f32 = 0.010;
/// A wrong key within this many seconds of an expected note counts against it.
const WRONG_NEAR_SECS: f32 = 0.3;
/// Runs kept per song key.
pub const KEEP_RUNS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NoteOutcome {
    Hit { timing_ms: f32 },
    Miss,
}

impl NoteOutcome {
    /// Error = miss or outside the Okay window.
    pub fn is_error(&self) -> bool {
        match self {
            NoteOutcome::Miss => true,
            NoteOutcome::Hit { timing_ms } => timing_ms.abs() > OKAY_WINDOW_MS,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct NoteRecord {
    pub time_s: f32,
    pub pitch: u8,
    pub hand: Hand,
    pub outcome: NoteOutcome,
    pub wrong_near: u8,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunRecord {
    /// Song path, "lesson:<course>/<lesson>", or "drill:<song path>".
    pub song_key: String,
    pub started_at: i64,
    pub speed: f32,
    /// False for Learn/wait-mode runs (no timing information).
    pub timed: bool,
    pub notes: Vec<NoteRecord>,
}

pub struct RunRecorder {
    run: RunRecord,
}

impl RunRecorder {
    pub fn new(song_key: impl Into<String>, speed: f32, timed: bool) -> Self {
        Self {
            run: RunRecord {
                song_key: song_key.into(),
                started_at: chrono::Utc::now().timestamp(),
                speed,
                timed,
                notes: Vec::new(),
            },
        }
    }

    /// An expected note; counts as a miss until `hit` is called for it.
    pub fn expect(&mut self, time_s: f32, pitch: u8, hand: Hand) {
        self.run.notes.push(NoteRecord {
            time_s,
            pitch,
            hand,
            outcome: NoteOutcome::Miss,
            wrong_near: 0,
        });
    }

    /// Mark the still-missed expected note of `pitch` nearest to `time_s` as hit.
    pub fn hit(&mut self, pitch: u8, time_s: f32, timing_ms: f32) {
        let best = self
            .run
            .notes
            .iter_mut()
            .filter(|n| n.pitch == pitch && n.outcome == NoteOutcome::Miss)
            .min_by(|a, b| (a.time_s - time_s).abs().total_cmp(&(b.time_s - time_s).abs()));
        if let Some(n) = best {
            n.outcome = NoteOutcome::Hit { timing_ms };
        }
    }

    /// A wrong key at `time_s`: counted on the nearest expected note within 300 ms.
    pub fn wrong(&mut self, pitch: u8, time_s: f32) {
        let best = self
            .run
            .notes
            .iter_mut()
            .filter(|n| n.pitch != pitch && (n.time_s - time_s).abs() <= WRONG_NEAR_SECS)
            .min_by(|a, b| (a.time_s - time_s).abs().total_cmp(&(b.time_s - time_s).abs()));
        if let Some(n) = best {
            n.wrong_near = n.wrong_near.saturating_add(1);
        }
    }

    pub fn finish(mut self) -> RunRecord {
        self.run.notes.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
        self.run
    }
}

/// Match key presses (pitch, song time) to expected notes (time, pitch, hand) and build the
/// run. `speed` converts song seconds into real time for the hit window and timing error.
pub fn build_run(
    song_key: &str,
    speed: f32,
    timed: bool,
    expected: &[(f32, u8, Hand)],
    presses: &[(u8, f32)],
) -> RunRecord {
    let speed = if speed.is_finite() && speed > 0.0 { speed } else { 1.0 };
    let window = hit_window_song_secs(speed);
    let mut rec = RunRecorder::new(song_key, speed, timed);
    let mut order: Vec<usize> = (0..expected.len()).collect();
    order.sort_by(|a, b| expected[*a].0.total_cmp(&expected[*b].0));
    let mut used = vec![false; presses.len()];
    for &i in &order {
        let (t, pitch, hand) = expected[i];
        rec.expect(t, pitch, hand);
        let best = presses
            .iter()
            .enumerate()
            .filter(|(j, (p, pt))| !used[*j] && *p == pitch && (pt - t).abs() <= window)
            .min_by(|(_, (_, a)), (_, (_, b))| (a - t).abs().total_cmp(&(b - t).abs()))
            .map(|(j, (_, pt))| (j, *pt));
        if let Some((j, pt)) = best {
            used[j] = true;
            rec.hit(pitch, t, (pt - t) / speed * 1000.0);
        }
    }
    for (j, (p, pt)) in presses.iter().enumerate() {
        if !used[j] {
            rec.wrong(*p, *pt);
        }
    }
    rec.finish()
}

/// Track ids (right, left) when the song has exactly two parts with notes; the part with the
/// higher average pitch is the right hand.
pub fn two_part_map(tracks: &[MidiTrack]) -> Option<(usize, usize)> {
    let parts: Vec<(usize, f32)> = tracks
        .iter()
        .filter(|t| !t.notes.is_empty())
        .map(|t| {
            let sum: f32 = t.notes.iter().map(|n| n.note as f32).sum();
            (t.notes[0].track_id, sum / t.notes.len() as f32)
        })
        .collect();
    match parts.as_slice() {
        [a, b] if a.1 >= b.1 => Some((a.0, b.0)),
        [a, b] => Some((b.0, a.0)),
        _ => None,
    }
}

/// Which hand plays `note`: by track when the song has two parts, else split at middle C.
pub fn hand_for(note: &MidiNote, two_part_map: Option<(usize, usize)>) -> Hand {
    match two_part_map {
        Some((rh, _)) if note.track_id == rh => Hand::Right,
        Some((_, lh)) if note.track_id == lh => Hand::Left,
        _ if note.note >= 60 => Hand::Right,
        _ => Hand::Left,
    }
}

fn hand_to_i(h: Hand) -> i64 {
    match h {
        Hand::Right => 0,
        Hand::Left => 1,
    }
}

fn hand_from_i(i: i64) -> Hand {
    if i == 1 { Hand::Left } else { Hand::Right }
}

impl SqliteSongRepository {
    /// Save a run and prune that song key to its newest `KEEP_RUNS` runs.
    pub fn save_run(&self, r: &RunRecord) -> Result<()> {
        let mut conn = self.connection()?;
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO runs (song_key, started_at, speed, timed) VALUES (?1, ?2, ?3, ?4)",
            params![r.song_key, r.started_at, r.speed as f64, r.timed as i64],
        )?;
        let run_id = tx.last_insert_rowid();
        {
            let mut stmt = tx.prepare(
                "INSERT INTO run_notes (run_id, idx, time_s, pitch, hand, hit, timing_ms, wrong_near)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for (i, n) in r.notes.iter().enumerate() {
                let (hit, timing) = match n.outcome {
                    NoteOutcome::Hit { timing_ms } => (1i64, timing_ms as f64),
                    NoteOutcome::Miss => (0, 0.0),
                };
                stmt.execute(params![
                    run_id,
                    i as i64,
                    n.time_s as f64,
                    n.pitch as i64,
                    hand_to_i(n.hand),
                    hit,
                    timing,
                    n.wrong_near as i64
                ])?;
            }
        }
        let old = "SELECT id FROM runs WHERE song_key = ?1
                   ORDER BY started_at DESC, id DESC LIMIT -1 OFFSET ?2";
        tx.execute(
            &format!("DELETE FROM run_notes WHERE run_id IN ({old})"),
            params![r.song_key, KEEP_RUNS as i64],
        )?;
        tx.execute(
            &format!("DELETE FROM runs WHERE id IN ({old})"),
            params![r.song_key, KEEP_RUNS as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The newest `n` runs of a song key, newest first.
    pub fn recent_runs(&self, song_key: &str, n: usize) -> Result<Vec<RunRecord>> {
        self.load_runs(
            "SELECT id, song_key, started_at, speed, timed FROM runs WHERE song_key = ?1
             ORDER BY started_at DESC, id DESC LIMIT ?2",
            params![song_key, n as i64],
        )
    }

    /// The newest `n` timed runs over all songs and lessons (drills excluded), newest first.
    pub fn recent_timed_runs_all(&self, n: usize) -> Result<Vec<RunRecord>> {
        self.load_runs(
            "SELECT id, song_key, started_at, speed, timed FROM runs WHERE timed = 1
             AND song_key NOT LIKE 'drill:%' ORDER BY started_at DESC, id DESC LIMIT ?1",
            params![n as i64],
        )
    }

    fn load_runs(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<RunRecord>> {
        let conn = self.connection()?;
        let heads: Vec<(i64, RunRecord)> = conn
            .prepare(sql)?
            .query_map(p, |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    RunRecord {
                        song_key: row.get(1)?,
                        started_at: row.get(2)?,
                        speed: row.get::<_, f64>(3)? as f32,
                        timed: row.get::<_, i64>(4)? != 0,
                        notes: Vec::new(),
                    },
                ))
            })?
            .collect::<std::result::Result<_, _>>()?;
        let mut stmt = conn.prepare(
            "SELECT time_s, pitch, hand, hit, timing_ms, wrong_near FROM run_notes
             WHERE run_id = ?1 ORDER BY idx",
        )?;
        let mut out = Vec::with_capacity(heads.len());
        for (id, mut run) in heads {
            run.notes = stmt
                .query_map([id], |row| {
                    let hit = row.get::<_, i64>(3)? != 0;
                    let timing_ms = row.get::<_, f64>(4)? as f32;
                    Ok(NoteRecord {
                        time_s: row.get::<_, f64>(0)? as f32,
                        pitch: row.get::<_, i64>(1)?.clamp(0, 127) as u8,
                        hand: hand_from_i(row.get(2)?),
                        outcome: if hit { NoteOutcome::Hit { timing_ms } } else { NoteOutcome::Miss },
                        wrong_near: row.get::<_, i64>(5)?.clamp(0, 255) as u8,
                    })
                })?
                .collect::<std::result::Result<_, _>>()?;
            out.push(run);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn note(pitch: u8, track_id: usize) -> MidiNote {
        MidiNote {
            start: Duration::ZERO,
            end: Duration::from_secs(1),
            duration: Duration::from_secs(1),
            note: pitch,
            velocity: 80,
            channel: 0,
            track_id,
            track_color_id: 0,
        }
    }

    fn mnote(pitch: u8, track: usize, channel: u8, start_ms: u64) -> MidiNote {
        MidiNote {
            start: Duration::from_millis(start_ms),
            channel,
            ..note(pitch, track)
        }
    }

    fn song_config(tracks: &[MidiTrack]) -> crate::song::SongConfig {
        crate::song::SongConfig {
            tracks: tracks
                .iter()
                .map(|t| crate::song::TrackConfig {
                    track_id: t.track_id,
                    channels: [0u8, 1, 9]
                        .iter()
                        .map(|&channel| crate::song::ChannelConfig {
                            channel,
                            mode: crate::song::ChannelMode::Listen,
                            active: true,
                            interactive: channel != 9 && !(t.track_id == 2 && channel == 1),
                        })
                        .collect(),
                    visible: true,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn track(id: usize, notes: Vec<MidiNote>) -> MidiTrack {
        MidiTrack {
            notes: notes.into(),
            events: Vec::new().into(),
            track_id: id,
            track_color_id: 0,
            programs: Vec::new().into(),
            has_drums: false,
            has_other_than_drums: true,
        }
    }

    #[test]
    fn expected_notes_only_what_the_player_plays() {
        let tracks = vec![
            track(
                0,
                vec![
                    mnote(60, 0, 0, 0),
                    mnote(36, 0, 9, 0),     // drum channel
                    mnote(100, 0, 0, 500),  // outside the range
                    mnote(62, 0, 0, 1000),
                ],
            ),
            // Doubles the melody 4 ms late: one expectation.
            track(1, vec![mnote(60, 1, 0, 4), mnote(64, 1, 0, 2000)]),
            // Channel 1 of track 2 is not interactive.
            track(2, vec![mnote(65, 2, 1, 3000)]),
        ];
        let cfg = song_config(&tracks);
        let got = expected_notes(&tracks, &cfg, &(48..=84), |_| true, None, 0.0);
        let pitches: Vec<u8> = got.iter().map(|n| n.1).collect();
        assert_eq!(pitches, vec![60, 62, 64]);
        // Same pitch further apart than 10 ms stays two notes; offset shifts times.
        let tracks = vec![track(0, vec![mnote(60, 0, 0, 0), mnote(60, 0, 0, 100)])];
        let cfg = song_config(&tracks);
        let got = expected_notes(&tracks, &cfg, &(48..=84), |_| true, None, 1.0);
        assert_eq!(got.len(), 2);
        assert!((got[0].0 - 1.0).abs() < 1e-6);
    }

    #[test]
    fn expected_notes_respects_scored_filter() {
        let tracks = vec![track(0, vec![mnote(60, 0, 0, 0)]), track(1, vec![mnote(48, 1, 0, 0)])];
        let cfg = song_config(&tracks);
        let got = expected_notes(&tracks, &cfg, &(21..=108), |n| n.track_id == 1, None, 0.0);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1, 48);
    }

    #[test]
    fn disturbed_runs_are_not_timed() {
        assert!(run_timed(false, false));
        assert!(!run_timed(true, false));
        assert!(!run_timed(false, true));
    }

    #[test]
    fn song_keys_exclude_drills_and_lessons() {
        assert!(is_song_key("/songs/a.mid"));
        assert!(!is_song_key(&drill_key("/songs/a.mid")));
        assert!(!is_song_key("lesson:c/l"));
    }

    #[test]
    fn recorded_window_matches_live_window_at_speed() {
        let window = hit_window_song_secs(0.5);
        assert!((window - 0.1).abs() < 1e-6);
        let hit = build_run("s", 0.5, true, &[(1.0, 60, Hand::Right)], &[(60, 1.0 + window - 0.005)]);
        assert!(!hit.notes[0].outcome.is_error());
        let late = build_run("s", 0.5, true, &[(1.0, 60, Hand::Right)], &[(60, 1.0 + window + 0.005)]);
        assert!(late.notes[0].outcome.is_error());
    }

    #[test]
    fn recorder_hits_and_misses() {
        let mut r = RunRecorder::new("s", 1.0, true);
        r.expect(1.0, 60, Hand::Right);
        r.expect(2.0, 62, Hand::Right);
        r.expect(3.0, 64, Hand::Right);
        r.hit(60, 1.0, 10.0);
        r.hit(64, 3.0, -30.0);
        let run = r.finish();
        let hits = run.notes.iter().filter(|n| matches!(n.outcome, NoteOutcome::Hit { .. })).count();
        let misses = run.notes.iter().filter(|n| n.outcome == NoteOutcome::Miss).count();
        assert_eq!((hits, misses), (2, 1));
        assert!(run.timed);
    }

    #[test]
    fn wrong_note_counted_near_expected() {
        let mut r = RunRecorder::new("s", 1.0, true);
        r.expect(1.0, 60, Hand::Right);
        r.expect(5.0, 62, Hand::Right);
        r.wrong(61, 1.2);
        r.wrong(61, 3.0); // too far from any note
        let run = r.finish();
        assert_eq!(run.notes[0].wrong_near, 1);
        assert_eq!(run.notes[1].wrong_near, 0);
    }

    #[test]
    fn learn_mode_run_not_timed() {
        let run = RunRecorder::new("s", 1.0, false).finish();
        assert!(!run.timed);
    }

    #[test]
    fn build_run_matches_presses() {
        let expected = [(1.0, 60, Hand::Right), (2.0, 62, Hand::Left), (3.0, 64, Hand::Right)];
        let presses = [(60, 1.05), (61, 2.1), (64, 3.5)];
        let run = build_run("s", 1.0, true, &expected, &presses);
        assert!(matches!(run.notes[0].outcome, NoteOutcome::Hit { timing_ms } if (timing_ms - 50.0).abs() < 1.0));
        assert_eq!(run.notes[1].outcome, NoteOutcome::Miss);
        assert_eq!(run.notes[1].wrong_near, 1);
        assert_eq!(run.notes[2].outcome, NoteOutcome::Miss);
        assert!(!NoteOutcome::Hit { timing_ms: 150.0 }.is_error());
        assert!(NoteOutcome::Hit { timing_ms: -250.0 }.is_error());
    }

    #[test]
    fn prune_keeps_20() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("t.db")).unwrap();
        for i in 0..25 {
            let mut r = RunRecorder::new("song", 1.0, true);
            r.expect(i as f32, 60, Hand::Right);
            let mut run = r.finish();
            run.started_at = 1000 + i;
            repo.save_run(&run).unwrap();
        }
        let mut other = RunRecorder::new("other", 1.0, false);
        other.expect(0.0, 60, Hand::Left);
        repo.save_run(&other.finish()).unwrap();

        let runs = repo.recent_runs("song", 100).unwrap();
        assert_eq!(runs.len(), 20);
        assert_eq!(runs[0].started_at, 1024);
        assert_eq!(runs[19].started_at, 1005);
        assert_eq!(runs[0].notes.len(), 1);
        assert_eq!(repo.recent_runs("other", 5).unwrap().len(), 1);
        assert_eq!(repo.recent_timed_runs_all(50).unwrap().len(), 20);
        let conn = repo.connection().unwrap();
        let notes: i64 = conn.query_row("SELECT COUNT(*) FROM run_notes", [], |r| r.get(0)).unwrap();
        assert_eq!(notes, 21);
    }

    #[test]
    fn drill_runs_have_their_own_history() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("t.db")).unwrap();
        let save = |key: &str, i: i64| {
            let mut r = RunRecorder::new(key, 1.0, true);
            r.expect(0.0, 60, Hand::Right);
            let mut run = r.finish();
            run.started_at = 1000 + i;
            repo.save_run(&run).unwrap();
        };
        for i in 0..3 {
            save("/s/a.mid", i);
        }
        for i in 0..25 {
            save(&drill_key("/s/a.mid"), 10 + i);
        }
        assert_eq!(repo.recent_runs("/s/a.mid", 100).unwrap().len(), 3);
        assert_eq!(repo.recent_runs(&drill_key("/s/a.mid"), 100).unwrap().len(), KEEP_RUNS);
        // Drills stay out of the cross-song timed history used for weak techniques.
        assert_eq!(repo.recent_timed_runs_all(100).unwrap().len(), 3);
    }

    #[test]
    fn hand_split_by_track_or_middle_c() {
        assert_eq!(hand_for(&note(40, 1), Some((1, 2))), Hand::Right);
        assert_eq!(hand_for(&note(80, 2), Some((1, 2))), Hand::Left);
        assert_eq!(hand_for(&note(60, 0), None), Hand::Right);
        assert_eq!(hand_for(&note(59, 0), None), Hand::Left);
    }
}
