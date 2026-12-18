use super::lights::{UpcomingNote, BASE_NOTE, KEY_COUNT};

const WINDOW: f32 = 4.0;
const MIN_GAP: f32 = 2.0;
const ANNOUNCE_DELAY: f32 = 1.0;

pub struct OctavePlanner {
    min: i8,
    max: i8,
    last_shift: f32,
    pending: Option<(i8, f32)>,
    sounding_until: f32,
}

impl OctavePlanner {
    pub fn new(min: i8, max: i8) -> Self {
        Self { min, max, last_shift: f32::NEG_INFINITY, pending: None, sounding_until: f32::NEG_INFINITY }
    }

    /// Forget pending shifts and the last shift time (the song clock jumped).
    pub fn reset(&mut self) {
        self.last_shift = f32::NEG_INFINITY;
        self.pending = None;
        self.sounding_until = f32::NEG_INFINITY;
    }

    pub fn plan(&mut self, now: f32, current: i8, notes: &[UpcomingNote]) -> Option<i8> {
        let in_range = |note: u8, oct: i8| {
            let lo = BASE_NOTE + 12 * oct as i32;
            (lo..lo + KEY_COUNT as i32).contains(&(note as i32))
        };

        // Track how long notes in the current range keep sounding (for `due`).
        self.sounding_until = notes
            .iter()
            .filter(|n| n.start <= now && now < n.end && in_range(n.note, current))
            .map(|n| n.end)
            .fold(f32::NEG_INFINITY, f32::max);

        if self.pending.is_some() || now - self.last_shift < MIN_GAP {
            return None;
        }

        let window: Vec<&UpcomingNote> =
            notes.iter().filter(|n| n.end > now && n.start < now + WINDOW).collect();
        let count = |oct: i8| window.iter().filter(|n| in_range(n.note, oct)).count();

        let mut best = current;
        let mut best_count = count(current);
        for oct in self.min..=self.max {
            let c = count(oct);
            if c > best_count {
                best = oct;
                best_count = c;
            }
        }
        if best == current {
            return None;
        }
        self.pending = Some((best, now + ANNOUNCE_DELAY));
        Some(best)
    }

    pub fn due(&mut self, now: f32) -> Option<i8> {
        let (target, at) = self.pending?;
        if now < at || now < self.sounding_until {
            return None;
        }
        self.pending = None;
        self.last_shift = now;
        Some(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(note: u8, start: f32, end: f32) -> UpcomingNote {
        UpcomingNote { note, start, end, colour: [255; 3] }
    }

    #[test]
    fn planner_picks_majority_octave() {
        let mut p = OctavePlanner::new(-4, 4);
        // octave 1 covers 60..84; three notes there, one in octave 0 only.
        let notes = [n(75, 1.0, 1.5), n(78, 2.0, 2.5), n(80, 3.0, 3.5), n(50, 1.0, 1.5)];
        assert_eq!(p.plan(0.0, 0, &notes), Some(1));
        assert_eq!(p.due(0.5), None);
        assert_eq!(p.due(1.0), Some(1));
        assert_eq!(p.due(1.1), None); // once
    }

    #[test]
    fn planner_reset_forgets_pending_and_last_shift() {
        let mut p = OctavePlanner::new(-4, 4);
        let notes = [n(75, 1.0, 1.5), n(78, 2.0, 2.5), n(80, 3.0, 3.5)];
        assert_eq!(p.plan(0.0, 0, &notes), Some(1));
        p.reset();
        assert_eq!(p.due(5.0), None, "pending shift dropped");
        assert_eq!(p.plan(0.0, 0, &notes), Some(1), "re-plans at an earlier time");
        assert_eq!(p.due(1.0), Some(1));
        p.reset();
        assert!(p.plan(1.1, 1, &[n(40, 1.2, 1.5), n(41, 1.3, 1.6)]).is_some(), "no 2 s block after reset");
    }

    #[test]
    fn planner_keeps_current_on_tie() {
        let mut p = OctavePlanner::new(-4, 4);
        let notes = [n(60, 1.0, 1.5)]; // covered by octaves -1,0 (and 0 is current)
        assert_eq!(p.plan(0.0, 0, &notes), None);
        // notes outside the window are ignored
        assert_eq!(p.plan(0.0, 0, &[n(90, 10.0, 11.0)]), None);
    }

    #[test]
    fn planner_no_oscillation_2s() {
        let mut p = OctavePlanner::new(-4, 4);
        let mut cur = 0i8;
        let mut shifts: Vec<f32> = vec![];
        // alternate far-high / far-low note every second
        let notes: Vec<_> = (0..60)
            .map(|i| n(if i % 2 == 0 { 96 } else { 24 }, i as f32, i as f32 + 0.5))
            .collect();
        let mut t = 0.0f32;
        while t < 50.0 {
            if let Some(o) = p.due(t) {
                cur = o;
                shifts.push(t);
            }
            p.plan(t, cur, &notes);
            t += 0.05;
        }
        assert!(shifts.len() >= 2);
        for w in shifts.windows(2) {
            assert!(w[1] - w[0] >= 2.0 - 1e-3, "shifts too close: {w:?}");
        }
    }

    #[test]
    fn planner_clamps_to_limits() {
        let mut p = OctavePlanner::new(-1, 1);
        let high = [n(120, 1.0, 2.0), n(110, 2.0, 3.0), n(75, 2.5, 3.0), n(80, 3.0, 3.5)];
        assert_eq!(p.plan(0.0, 0, &high), Some(1));
        assert_eq!(p.due(1.0), Some(1));
        let low = [n(10, 11.0, 12.0), n(12, 12.0, 13.0), n(40, 12.0, 12.5), n(50, 13.0, 13.5)];
        assert_eq!(p.plan(10.0, 1, &low), Some(-1));
        // already at the limit: no further shift
        let mut q = OctavePlanner::new(-1, 1);
        assert_eq!(q.plan(0.0, 1, &high), None);
        // notes beyond every reachable octave: stay put
        assert_eq!(q.plan(0.0, 0, &[n(120, 1.0, 2.0), n(125, 2.0, 3.0)]), None);
    }

    #[test]
    fn planner_waits_for_sounding_note() {
        let mut p = OctavePlanner::new(-4, 4);
        let notes = [n(60, 0.0, 3.0), n(100, 1.0, 1.5), n(102, 2.0, 2.5), n(104, 2.5, 3.5)];
        assert_eq!(p.plan(0.0, 0, &notes), Some(3));
        assert_eq!(p.due(1.0), None); // note 60 still sounding
        p.plan(2.0, 0, &notes);
        assert_eq!(p.due(2.9), None);
        p.plan(3.0, 0, &notes);
        assert_eq!(p.due(3.0), Some(3));
    }
}
