//! Forwards a song's ProgramChange events to the synth during playback.
//!
//! Playback time is song time in seconds (negative during the lead-in). The synth's
//! router decides what each program means (piano programs keep the chosen piano).

/// One ProgramChange of the song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProgramAt {
    pub time: f32,
    pub channel: u8,
    pub program: u8,
}

pub struct ProgramForwarder {
    /// Sorted by time.
    events: Vec<ProgramAt>,
    /// Song time up to which events were sent.
    last_time: f32,
    /// Program last sent per channel.
    sent: [Option<u8>; 16],
}

impl ProgramForwarder {
    pub fn new(mut events: Vec<ProgramAt>) -> Self {
        events.retain(|e| e.channel < 16);
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        Self { events, last_time: f32::NEG_INFINITY, sent: [None; 16] }
    }

    /// Programs to send now that playback is at `now`. Moving forward sends the events passed
    /// since the last call. A jump back (loop, restart) or `seeked` re-sends the last program
    /// in effect per channel, so the channel state matches the new position.
    pub fn advance(&mut self, now: f32, seeked: bool) -> Vec<(u8, u8)> {
        let out = if seeked || now < self.last_time {
            let mut last: [Option<u8>; 16] = [None; 16];
            for e in self.events.iter().take_while(|e| e.time <= now) {
                last[e.channel as usize] = Some(e.program);
            }
            let out = (0..16u8)
                .filter_map(|ch| {
                    let p = last[ch as usize]?;
                    (self.sent[ch as usize] != Some(p)).then_some((ch, p))
                })
                .collect();
            self.sent = last;
            out
        } else {
            let mut out = Vec::new();
            for e in self
                .events
                .iter()
                .filter(|e| e.time > self.last_time && e.time <= now)
            {
                self.sent[e.channel as usize] = Some(e.program);
                out.push((e.channel, e.program));
            }
            out
        };
        self.last_time = now;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(time: f32, channel: u8, program: u8) -> ProgramAt {
        ProgramAt { time, channel, program }
    }

    fn fwd() -> ProgramForwarder {
        ProgramForwarder::new(vec![ev(0.0, 1, 40), ev(2.0, 1, 33), ev(1.0, 2, 0)])
    }

    #[test]
    fn forwards_events_as_time_passes() {
        let mut f = fwd();
        assert_eq!(f.advance(-3.0, false), vec![]);
        assert_eq!(f.advance(0.5, false), vec![(1, 40)]);
        assert_eq!(f.advance(1.5, false), vec![(2, 0)]);
        assert_eq!(f.advance(1.6, false), vec![]);
        assert_eq!(f.advance(2.5, false), vec![(1, 33)]);
    }

    #[test]
    fn seek_resends_last_program_per_channel() {
        let mut f = fwd();
        f.advance(2.5, false);
        // Seek back before the second change: channel 1 returns to 40, channel 2 was not set yet.
        assert_eq!(f.advance(0.5, true), vec![(1, 40)]);
        // Seek forward past everything: only what differs is sent.
        assert_eq!(f.advance(5.0, true), vec![(1, 33), (2, 0)]);
        assert_eq!(f.advance(5.0, true), vec![]);
    }

    #[test]
    fn jump_back_without_seek_flag_also_resyncs() {
        let mut f = fwd();
        f.advance(2.5, false);
        assert_eq!(f.advance(1.2, false), vec![(1, 40)]);
    }
}
