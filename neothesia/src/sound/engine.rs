//! Pure helpers for the synth engine: the bank-swap release sequence and the
//! preview phrase schedule.

use super::router::PREVIEW_CHANNEL;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SynthCmd {
    ReleaseKey { channel: u8, key: u8 },
    ReleaseAll(u8),
    Mute(u8),
}

/// Commands that must run before a bank swap: release every held note, then
/// silence every channel.
pub fn swap_sequence(held: &[(u8, u8)]) -> Vec<SynthCmd> {
    let mut cmds: Vec<SynthCmd> = held
        .iter()
        .map(|&(channel, key)| SynthCmd::ReleaseKey { channel, key })
        .collect();
    for channel in 0..16u8 {
        cmds.push(SynthCmd::ReleaseAll(channel));
        cmds.push(SynthCmd::Mute(channel));
    }
    cmds
}

/// How a preview reaches the bank the user highlighted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewTarget {
    /// The highlighted bank is the one already playing: only select the preset on channel 15.
    Active((u16, u16)),
    /// Load the bank first and add it to the synth for the preview only.
    Load(std::path::PathBuf, (u16, u16)),
}

/// `active` is the path of the bank that currently sounds (the chosen one, else the bundled one).
pub fn preview_target(
    highlighted: &std::path::Path,
    preset: (u16, u16),
    active: Option<&std::path::Path>,
) -> PreviewTarget {
    if active == Some(highlighted) {
        PreviewTarget::Active(preset)
    } else {
        PreviewTarget::Load(highlighted.to_path_buf(), preset)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PreviewEvent {
    pub at_secs: f64,
    pub channel: u8,
    pub key: u8,
    /// 0 means note off.
    pub vel: u8,
}

const PREVIEW_VEL: u8 = 80;
const ARPEGGIO: [u8; 4] = [60, 64, 67, 72];
const STEP_SECS: f64 = 0.25;
const CHORD_SECS: f64 = 1.5;

/// C4 E4 G4 C5 arpeggio (0.25 s each), then the same four notes as a 1.5 s chord.
pub fn preview_schedule() -> Vec<PreviewEvent> {
    let mut events = Vec::new();
    for (i, &key) in ARPEGGIO.iter().enumerate() {
        let on = i as f64 * STEP_SECS;
        events.push(PreviewEvent { at_secs: on, channel: PREVIEW_CHANNEL, key, vel: PREVIEW_VEL });
        events.push(PreviewEvent { at_secs: on + STEP_SECS, channel: PREVIEW_CHANNEL, key, vel: 0 });
    }
    let chord_on = ARPEGGIO.len() as f64 * STEP_SECS;
    for &key in &ARPEGGIO {
        events.push(PreviewEvent { at_secs: chord_on, channel: PREVIEW_CHANNEL, key, vel: PREVIEW_VEL });
    }
    for &key in &ARPEGGIO {
        events.push(PreviewEvent {
            at_secs: chord_on + CHORD_SECS,
            channel: PREVIEW_CHANNEL,
            key,
            vel: 0,
        });
    }
    events.sort_by(|a, b| a.at_secs.total_cmp(&b.at_secs));
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_sequence_releases_held_first() {
        let cmds = swap_sequence(&[(0, 60), (3, 64)]);
        assert_eq!(cmds[0], SynthCmd::ReleaseKey { channel: 0, key: 60 });
        assert_eq!(cmds[1], SynthCmd::ReleaseKey { channel: 3, key: 64 });
        assert!(cmds[2..].iter().all(|c| !matches!(c, SynthCmd::ReleaseKey { .. })));
        for ch in 0..16u8 {
            assert!(cmds.contains(&SynthCmd::ReleaseAll(ch)));
            assert!(cmds.contains(&SynthCmd::Mute(ch)));
        }
    }

    #[test]
    fn swap_sequence_without_held_still_silences() {
        assert_eq!(swap_sequence(&[]).len(), 32);
    }

    #[test]
    fn preview_target_decision() {
        use std::path::Path;
        let a = Path::new("/banks/a.sf2");
        let b = Path::new("/banks/b.sf2");
        assert_eq!(preview_target(a, (0, 1), Some(a)), PreviewTarget::Active((0, 1)));
        assert_eq!(
            preview_target(b, (8, 2), Some(a)),
            PreviewTarget::Load(b.to_path_buf(), (8, 2))
        );
        assert_eq!(
            preview_target(a, (0, 0), None),
            PreviewTarget::Load(a.to_path_buf(), (0, 0))
        );
    }

    #[test]
    fn preview_schedule_notes() {
        let s = preview_schedule();
        assert_eq!(s.len(), 16);
        assert!(s.iter().all(|e| e.channel == 15));
        let ons: Vec<_> = s.iter().filter(|e| e.vel == 80).collect();
        assert_eq!(ons.len(), 8);
        let arp: Vec<_> = ons.iter().take(4).map(|e| (e.at_secs, e.key)).collect();
        assert_eq!(arp, vec![(0.0, 60), (0.25, 64), (0.5, 67), (0.75, 72)]);
        let chord: Vec<_> = ons.iter().skip(4).collect();
        assert!(chord.iter().all(|e| (e.at_secs - 1.0).abs() < 1e-9));
        let last = s.last().unwrap();
        assert_eq!(last.vel, 0);
        assert!((last.at_secs - 2.5).abs() < 1e-9);
        assert_eq!(s.iter().filter(|e| e.vel == 0).count(), 8);
    }
}
