//! Pure play-screen logic: no drawing, no `Context`. Everything here is unit tested.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use crate::gfx::KeyCode;

pub const SPEED_MIN: f32 = 0.25;
pub const SPEED_MAX: f32 = 2.0;
pub const GAIN_MAX: f32 = 2.0;
/// Seconds without pointer movement before the HUD starts to dim.
pub const FADE_IDLE_SECS: f32 = 3.0;
/// Opacity the dimmed HUD settles at.
pub const FADE_FLOOR: f32 = 0.30;
pub const FADE_OUT_SECS: f32 = 0.6;
pub const FADE_IN_SECS: f32 = 0.25;
/// How long a hit label lives.
pub const LABEL_LIFE_SECS: f32 = 0.9;

/// Whole steps (5 % each) in one unit. Working in whole steps
/// keeps repeated +/- exact: 17 steps is 0.85, never 0.8500001.
const STEPS_PER_UNIT: f32 = 20.0;

fn steps_of(value: f32) -> i32 {
    let v = if value.is_nan() { 1.0 } else { value };
    (v * STEPS_PER_UNIT).round().clamp(-1000.0, 1000.0) as i32
}

/// A speed on the 5 % grid inside 25–200 %; NaN becomes 100 %.
pub fn clamp_speed(speed: f32) -> f32 {
    step_speed(speed, 0)
}

/// `steps` presses of + (positive) or - (negative) from `current`.
pub fn step_speed(current: f32, steps: i32) -> f32 {
    let lo = (SPEED_MIN * STEPS_PER_UNIT).round() as i32;
    let hi = (SPEED_MAX * STEPS_PER_UNIT).round() as i32;
    (steps_of(current) + steps).clamp(lo, hi) as f32 / STEPS_PER_UNIT
}

/// `steps` presses of + or - on the volume, from 0 % to [`GAIN_MAX`].
pub fn step_gain(current: f32, steps: i32) -> f32 {
    let hi = (GAIN_MAX * STEPS_PER_UNIT).round() as i32;
    (steps_of(current) + steps).clamp(0, hi) as f32 / STEPS_PER_UNIT
}

fn secs(m: &Duration) -> f32 {
    m.as_secs_f32()
}

/// The bar line (start of a bar) nearest to `t`; `t` itself when the song has no bar data.
pub fn snap_to_bar(measures: &[Duration], t: f32) -> f32 {
    measures
        .iter()
        .map(secs)
        .min_by(|a, b| (a - t).abs().total_cmp(&(b - t).abs()))
        .unwrap_or(t)
}

/// Length of the bar that contains `at`, when the song has bar data.
fn bar_len(measures: &[Duration], at: f32) -> Option<f32> {
    let i = measures.partition_point(|m| secs(m) <= at).saturating_sub(1);
    let len = match (measures.get(i), measures.get(i + 1)) {
        (Some(a), Some(b)) => secs(b) - secs(a),
        (Some(a), None) if i > 0 => secs(a) - secs(&measures[i - 1]),
        _ => return None,
    };
    (len > 0.0).then_some(len)
}

/// The region Loop starts with: the bar containing `now` plus the next three, snapped to bar
/// lines and clamped to the song. Without bar data: `now` and four seconds. At least one
/// second (or the whole song when it is shorter).
pub fn default_loop(measures: &[Duration], now: f32, song_len: f32) -> (f32, f32) {
    let song_len = song_len.max(0.0);
    let (mut start, mut end) = if measures.is_empty() {
        let s = now.clamp(0.0, song_len);
        (s, (s + 4.0).min(song_len))
    } else {
        let i = measures.partition_point(|m| secs(m) <= now).saturating_sub(1);
        let s = measures.get(i).map_or(0.0, secs).clamp(0.0, song_len);
        let e = measures.get(i + 4).map_or(song_len, secs).min(song_len);
        (s, e)
    };
    let min_span = 1.0f32.min(song_len);
    if end - start < min_span {
        start = (end - min_span).max(0.0);
        end = end.max(start + min_span).min(song_len);
    }
    (start, end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopHandle {
    Start,
    End,
}

/// Move one loop handle to the bar line nearest `t`, keeping the region at least one bar
/// (one second without bar data) wide and inside the song.
pub fn drag_loop_handle(
    measures: &[Duration],
    handle: LoopHandle,
    t: f32,
    region: (f32, f32),
    song_len: f32,
) -> (f32, f32) {
    let snapped = snap_to_bar(measures, t).clamp(0.0, song_len.max(0.0));
    let (start, end) = region;
    let min_span = bar_len(measures, start).unwrap_or(1.0).min(song_len.max(0.0));
    match handle {
        LoopHandle::Start => ((snapped.min(end - min_span)).max(0.0), end),
        LoopHandle::End => (start, (snapped.max(start + min_span)).min(song_len.max(0.0))),
    }
}

/// Where ←/→ go: `bars` bar lines from the bar that contains `now`, clamped to the song
/// (past the last bar is the end). Without bar data a bar counts as two seconds.
pub fn seek_target(measures: &[Duration], now: f32, bars: i32, song_len: f32) -> f32 {
    let song_len = song_len.max(0.0);
    if measures.is_empty() {
        return (now + bars as f32 * 2.0).clamp(0.0, song_len);
    }
    let i = measures.partition_point(|m| secs(m) <= now).saturating_sub(1) as i32;
    let target = i + bars;
    if target < 0 {
        0.0
    } else {
        measures.get(target as usize).map_or(song_len, secs).min(song_len)
    }
}

/// The 3-2-1 shown during the lead-in (`playback_time` runs from `-lead_in` to 0).
pub fn countdown_digit(playback_time: f32, lead_in: f32) -> Option<u8> {
    if playback_time >= 0.0 || lead_in <= 0.0 {
        return None;
    }
    let digit = (-playback_time / lead_in * 3.0).ceil();
    Some(digit.clamp(1.0, 3.0) as u8)
}

/// The dim-when-idle opacity of the title, controls, close button and timeline.
#[derive(Clone, Debug)]
pub struct HudFade {
    alpha: f32,
    idle: f32,
}

impl Default for HudFade {
    fn default() -> Self {
        Self::new()
    }
}

impl HudFade {
    pub fn new() -> Self {
        Self { alpha: 1.0, idle: 0.0 }
    }

    /// `awake`: the pointer moved, a button is down or something is being dragged.
    /// `force_full`: paused, counting down or a popover is open.
    pub fn update(&mut self, dt: f32, awake: bool, force_full: bool) {
        let range = 1.0 - FADE_FLOOR;
        if force_full {
            self.idle = 0.0;
            self.alpha = 1.0;
        } else if awake {
            self.idle = 0.0;
            self.alpha = (self.alpha + dt * range / FADE_IN_SECS).min(1.0);
        } else {
            self.idle += dt;
            if self.idle > FADE_IDLE_SECS {
                self.alpha = (self.alpha - dt * range / FADE_OUT_SECS).max(FADE_FLOOR);
            }
        }
    }

    pub fn alpha(&self) -> f32 {
        self.alpha
    }
}

/// What is on screen on top of the song.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Modal {
    #[default]
    None,
    Pause,
    Volume,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    TogglePause,
    /// Close the open popover or resume from the pause card; otherwise open the pause card.
    Escape,
    SeekBars(i32),
    SpeedSteps(i32),
    ToggleLoop,
    ToggleWait,
    ToggleMute,
}

/// The shortcut a key triggers. In a lesson (`locked`) only pause, Esc and mute work; while a
/// popover is open only Esc and mute do.
pub fn shortcut_for(key: KeyCode, modal: Modal, locked: bool) -> Option<Shortcut> {
    use Shortcut::*;
    match key {
        KeyCode::Escape => Some(Escape),
        KeyCode::M => Some(ToggleMute),
        _ if matches!(modal, Modal::Volume | Modal::Settings) => None,
        KeyCode::Space => Some(TogglePause),
        _ if locked => None,
        KeyCode::Left => Some(SeekBars(-1)),
        KeyCode::Right => Some(SeekBars(1)),
        KeyCode::Up => Some(SpeedSteps(1)),
        KeyCode::Down => Some(SpeedSteps(-1)),
        KeyCode::L => Some(ToggleLoop),
        KeyCode::W => Some(ToggleWait),
        _ => None,
    }
}

/// Empty the set of notes the game is playing and return them (sorted) so each gets a
/// NoteOff. Only the game's notes are in this set, never the keys the player holds.
pub fn release_game_notes(active: &mut HashSet<u8>) -> Vec<u8> {
    let mut notes: Vec<u8> = active.drain().collect();
    notes.sort_unstable();
    notes
}

/// A note that is due: its pitch and its start (microseconds). Two notes on one key played
/// back to back share the pitch but not the start.
pub type DueNote = (u8, u64);

/// Wait mode, one frame: `active` are the notes due now. Notes the player already hit stay
/// quiet while they sound (`satisfied`); the rest are waited for. Returns whether the song must
/// hold still. Notes that are no longer due (after a seek) stop holding it.
pub fn wait_blocked(
    waiting: &mut HashMap<u8, u64>,
    satisfied: &mut HashMap<u8, u64>,
    active: &[DueNote],
) -> bool {
    satisfied.retain(|n, start| active.contains(&(*n, *start)));
    waiting.retain(|n, start| active.contains(&(*n, *start)));
    for (n, start) in active {
        if satisfied.get(n) != Some(start) {
            waiting.insert(*n, *start);
        }
    }
    !waiting.is_empty()
}

/// The player pressed `note`: if the song was waiting for it, that note is satisfied until it
/// ends.
pub fn wait_note_hit(waiting: &mut HashMap<u8, u64>, satisfied: &mut HashMap<u8, u64>, note: u8) {
    if let Some(start) = waiting.remove(&note) {
        satisfied.insert(note, start);
    }
}

/// The volume actually sent to the synth: silent while muted, otherwise the stored volume on
/// the 5 % grid inside 0–200 % (NaN becomes 100 %).
pub fn output_gain(muted: bool, gain: f32) -> f32 {
    if muted {
        0.0
    } else {
        step_gain(gain, 0)
    }
}

/// Tooltip opacity for a HUD at `fade_alpha`: none once the HUD is dimmed, so a pointer left
/// resting on a control does not keep a bright label over the falling notes.
pub fn tooltip_alpha(fade_alpha: f32) -> f32 {
    ((fade_alpha - FADE_FLOOR) / (1.0 - FADE_FLOOR)).clamp(0.0, 1.0)
}

/// Hit label at `age` seconds: (rise in px, opacity, scale). Pops in, floats up, fades out.
pub fn label_pose(age: f32) -> (f32, f32, f32) {
    let p = (age / LABEL_LIFE_SECS).clamp(0.0, 1.0);
    let rise = 60.0 * p * (2.0 - p);
    let alpha = 1.0 - ((p - 0.5) / 0.5).clamp(0.0, 1.0);
    let scale = 1.0 + 0.25 * (1.0 - p / 0.2).clamp(0.0, 1.0);
    (rise, alpha, scale)
}

/// Scale of the streak number `since` seconds after it grew (1.0 at rest).
pub fn streak_pulse(since: f32) -> f32 {
    1.0 + 0.25 * (1.0 - since / 0.3).clamp(0.0, 1.0)
}

/// `142850` as `142,850`.
pub fn format_score(score: u64) -> String {
    let digits = score.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `text` cut with an ellipsis so that `measure(result) <= max_w` (empty when even the
/// ellipsis does not fit).
pub fn truncate_to_width(text: &str, max_w: f32, measure: impl Fn(&str) -> f32) -> String {
    if measure(text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for keep in (0..chars.len()).rev() {
        let candidate: String = chars[..keep].iter().collect::<String>() + "…";
        if measure(&candidate) <= max_w {
            return candidate;
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    fn wait_sets() -> (HashMap<u8, u64>, HashMap<u8, u64>) {
        (HashMap::new(), HashMap::new())
    }

    #[test]
    fn wait_releases_once_the_notes_are_hit() {
        let (mut waiting, mut satisfied) = wait_sets();
        assert!(wait_blocked(&mut waiting, &mut satisfied, &[(60, 100)]), "a note is due");
        wait_note_hit(&mut waiting, &mut satisfied, 60);
        assert!(
            !wait_blocked(&mut waiting, &mut satisfied, &[(60, 100)]),
            "the hit note is still sounding but must not hold the song again"
        );
        assert!(!wait_blocked(&mut waiting, &mut satisfied, &[]), "note over");
        assert!(wait_blocked(&mut waiting, &mut satisfied, &[(60, 900)]), "the next note on that key waits again");
    }

    #[test]
    fn wait_holds_a_chord_until_every_note_is_hit() {
        let (mut waiting, mut satisfied) = wait_sets();
        let chord = [(60, 100), (64, 100)];
        assert!(wait_blocked(&mut waiting, &mut satisfied, &chord));
        wait_note_hit(&mut waiting, &mut satisfied, 60);
        assert!(wait_blocked(&mut waiting, &mut satisfied, &chord), "64 is still due");
        wait_note_hit(&mut waiting, &mut satisfied, 64);
        assert!(!wait_blocked(&mut waiting, &mut satisfied, &chord));
    }

    #[test]
    fn wait_forgets_notes_that_are_gone_after_a_seek() {
        let (mut waiting, mut satisfied) = wait_sets();
        assert!(wait_blocked(&mut waiting, &mut satisfied, &[(60, 100)]));
        assert!(!wait_blocked(&mut waiting, &mut satisfied, &[]), "nothing is due at the new position");
        assert!(waiting.is_empty());
    }

    #[test]
    fn a_press_nobody_waited_for_does_not_pre_satisfy_a_note() {
        let (mut waiting, mut satisfied) = wait_sets();
        wait_note_hit(&mut waiting, &mut satisfied, 60);
        assert!(satisfied.is_empty());
        assert!(wait_blocked(&mut waiting, &mut satisfied, &[(60, 100)]));
    }

    #[test]
    fn wait_holds_again_for_a_note_that_starts_where_the_same_key_just_ended() {
        let (mut waiting, mut satisfied) = wait_sets();
        // Two contiguous notes on one key: the pitch never leaves the due set, only its start
        // changes.
        assert!(wait_blocked(&mut waiting, &mut satisfied, &[(60, 100)]));
        wait_note_hit(&mut waiting, &mut satisfied, 60);
        assert!(!wait_blocked(&mut waiting, &mut satisfied, &[(60, 100)]));
        assert!(
            wait_blocked(&mut waiting, &mut satisfied, &[(60, 600)]),
            "the second note is a new note and must be played too"
        );
    }

    #[test]
    fn output_gain_is_silent_when_muted_and_always_in_range() {
        assert_eq!(output_gain(true, 1.0), 0.0);
        assert_eq!(output_gain(false, 1.0), 1.0);
        assert_eq!(output_gain(false, f32::NAN), 1.0, "a corrupt config volume is 100 %");
        assert_eq!(output_gain(false, 7.0), GAIN_MAX);
        assert_eq!(output_gain(false, -1.0), 0.0);
    }

    #[test]
    fn tooltip_alpha_fades_out_with_the_hud() {
        assert_eq!(tooltip_alpha(1.0), 1.0);
        assert_eq!(tooltip_alpha(FADE_FLOOR), 0.0, "a dimmed HUD shows no tooltip");
        let mid = tooltip_alpha((1.0 + FADE_FLOOR) / 2.0);
        assert!(mid > 0.4 && mid < 0.6, "{mid}");
    }

    use super::*;

    fn bars(n: usize, len: f32) -> Vec<Duration> {
        (0..n).map(|i| Duration::from_secs_f32(i as f32 * len)).collect()
    }

    #[test]
    fn speed_is_clamped_and_snapped() {
        assert_eq!(clamp_speed(0.0), 0.25);
        assert_eq!(clamp_speed(f32::NAN), 1.0);
        assert_eq!(clamp_speed(3.0), 2.0);
        assert_eq!(clamp_speed(0.87), 0.85);
        assert_eq!(step_speed(0.8, 1), 0.85);
        let mut s = 1.0;
        for _ in 0..10 {
            s = step_speed(s, 1);
        }
        assert_eq!(s, 1.5);
        assert_eq!(step_speed(0.25, -1), 0.25);
        assert_eq!(step_speed(2.0, 1), 2.0);
    }

    #[test]
    fn gain_steps_do_not_drift() {
        let mut g = 0.0;
        for _ in 0..20 {
            g = step_gain(g, 1);
        }
        assert_eq!(g, 1.0);
        assert_eq!(step_gain(0.0, -1), 0.0);
        assert_eq!(step_gain(1.95, 5), 2.0);
        assert_eq!(step_gain(f32::NAN, 1), 1.05);
    }

    #[test]
    fn snap_to_bar_picks_the_nearest_bar_line() {
        let m = bars(11, 2.0);
        assert_eq!(snap_to_bar(&m, 2.9), 2.0);
        assert_eq!(snap_to_bar(&m, 3.1), 4.0);
        assert_eq!(snap_to_bar(&[], 3.3), 3.3);
    }

    #[test]
    fn loop_defaults_to_four_bars_snapped() {
        let m = bars(11, 2.0); // bars at 0, 2, ... 20
        assert_eq!(default_loop(&m, 5.0, 40.0), (4.0, 12.0));
        // Near the end the region stops at the song's end.
        let (a, b) = default_loop(&m, 19.0, 21.0);
        assert!(a >= 0.0 && b <= 21.0 && b - a >= 1.0, "{a}..{b}");
    }

    #[test]
    fn loop_without_bar_data_falls_back_to_seconds() {
        let (a, b) = default_loop(&[], 10.0, 12.0);
        assert!(a >= 0.0 && b <= 12.0 && b - a >= 1.0, "{a}..{b}");
        let (a, b) = default_loop(&[], 2.0, 100.0);
        assert_eq!((a, b), (2.0, 6.0));
        // A song shorter than one second still gives a valid region.
        let (a, b) = default_loop(&[], 0.0, 0.5);
        assert!(a >= 0.0 && b <= 0.5 && b >= a);
    }

    #[test]
    fn loop_handle_keeps_one_bar() {
        let m = bars(11, 2.0);
        let (a, b) = drag_loop_handle(&m, LoopHandle::End, 1.0, (4.0, 12.0), 20.0);
        assert_eq!(a, 4.0);
        assert!(b - a >= 2.0, "{a}..{b}");
        let (a, b) = drag_loop_handle(&m, LoopHandle::Start, 19.0, (4.0, 12.0), 20.0);
        assert_eq!(b, 12.0);
        assert!(b - a >= 2.0, "{a}..{b}");
        // Snaps to bar lines.
        let (a, _) = drag_loop_handle(&m, LoopHandle::Start, 6.9, (4.0, 12.0), 20.0);
        assert_eq!(a, 6.0);
    }

    #[test]
    fn countdown_counts_3_2_1() {
        assert_eq!(countdown_digit(-2.9, 3.0), Some(3));
        assert_eq!(countdown_digit(-1.5, 3.0), Some(2));
        assert_eq!(countdown_digit(-0.5, 3.0), Some(1));
        assert_eq!(countdown_digit(0.0, 3.0), None);
        assert_eq!(countdown_digit(5.0, 3.0), None);
    }

    #[test]
    fn fade_waits_then_dims_then_wakes() {
        let mut f = HudFade::new();
        for _ in 0..29 {
            f.update(0.1, false, false);
        }
        assert_eq!(f.alpha(), 1.0, "still full at 2.9 s idle");
        for _ in 0..11 {
            f.update(0.1, false, false);
        }
        assert_eq!(f.alpha(), FADE_FLOOR, "at the floor by 4.0 s idle");
        f.update(0.25, true, false);
        assert!((f.alpha() - 1.0).abs() < 1e-4, "one wake-up step restores full opacity");
        // Forced full (paused, countdown, popover) never dims.
        let mut f = HudFade::new();
        for _ in 0..100 {
            f.update(0.1, false, true);
        }
        assert_eq!(f.alpha(), 1.0);
    }

    #[test]
    fn fade_stays_at_floor_without_pointer_motion() {
        // A MIDI-keyboard-only player never wakes the HUD: it settles and stays.
        let mut f = HudFade::new();
        for _ in 0..600 {
            f.update(0.1, false, false);
        }
        assert_eq!(f.alpha(), FADE_FLOOR);
    }

    #[test]
    fn shortcuts_map_keys() {
        use Modal::*;
        use Shortcut::*;
        assert_eq!(shortcut_for(KeyCode::Space, None, false), Some(TogglePause));
        assert_eq!(shortcut_for(KeyCode::Space, Pause, false), Some(TogglePause));
        assert_eq!(shortcut_for(KeyCode::Escape, None, false), Some(Escape));
        assert_eq!(shortcut_for(KeyCode::Left, None, false), Some(SeekBars(-1)));
        assert_eq!(shortcut_for(KeyCode::Right, None, false), Some(SeekBars(1)));
        assert_eq!(shortcut_for(KeyCode::Up, None, false), Some(SpeedSteps(1)));
        assert_eq!(shortcut_for(KeyCode::Down, None, false), Some(SpeedSteps(-1)));
        assert_eq!(shortcut_for(KeyCode::L, None, false), Some(ToggleLoop));
        assert_eq!(shortcut_for(KeyCode::W, None, false), Some(ToggleWait));
        assert_eq!(shortcut_for(KeyCode::M, None, false), Some(ToggleMute));
        assert_eq!(shortcut_for(KeyCode::Enter, None, false), Option::None);
    }

    #[test]
    fn locked_lessons_keep_only_pause_escape_and_mute() {
        use Modal::None as NoModal;
        for k in [KeyCode::L, KeyCode::W, KeyCode::Left, KeyCode::Right, KeyCode::Up, KeyCode::Down] {
            assert_eq!(shortcut_for(k, NoModal, true), Option::None, "{k:?}");
        }
        assert_eq!(shortcut_for(KeyCode::Space, NoModal, true), Some(Shortcut::TogglePause));
        assert_eq!(shortcut_for(KeyCode::Escape, NoModal, true), Some(Shortcut::Escape));
        assert_eq!(shortcut_for(KeyCode::M, NoModal, true), Some(Shortcut::ToggleMute));
    }

    #[test]
    fn escape_closes_popover_before_pausing() {
        // The caller closes the open popover on Escape; no other key leaks through it.
        assert_eq!(shortcut_for(KeyCode::Escape, Modal::Volume, false), Some(Shortcut::Escape));
        assert_eq!(shortcut_for(KeyCode::Escape, Modal::Settings, false), Some(Shortcut::Escape));
        assert_eq!(shortcut_for(KeyCode::Space, Modal::Volume, false), Option::None);
        assert_eq!(shortcut_for(KeyCode::Left, Modal::Settings, false), Option::None);
    }

    #[test]
    fn release_game_notes_drains_and_sorts() {
        let mut active: HashSet<u8> = [64, 60, 67].into_iter().collect();
        assert_eq!(release_game_notes(&mut active), vec![60, 64, 67]);
        assert!(active.is_empty());
        assert!(release_game_notes(&mut active).is_empty());
    }

    #[test]
    fn label_fades_out_and_streak_pulse_settles() {
        assert!(label_pose(0.0).1 > 0.9);
        assert_eq!(label_pose(LABEL_LIFE_SECS).1, 0.0);
        let mut last = -1.0;
        for i in 0..=9 {
            let rise = label_pose(i as f32 * 0.1).0;
            assert!(rise >= last, "rise must not go back");
            assert!(rise <= 60.0);
            last = rise;
        }
        assert!(streak_pulse(0.0) > 1.0);
        assert_eq!(streak_pulse(1.0), 1.0);
    }

    #[test]
    fn long_titles_are_truncated() {
        let m = |s: &str| s.chars().count() as f32 * 10.0;
        let t = truncate_to_width("Nocturne in Eb Major", 100.0, m);
        assert!(t.ends_with('…'), "{t}");
        assert!(m(&t) <= 100.0, "{t}");
        assert_eq!(truncate_to_width("Short", 100.0, m), "Short");
        assert_eq!(truncate_to_width("Anything", 5.0, m), "");
    }

    #[test]
    fn seek_target_moves_by_bars_and_clamps() {
        let m = bars(11, 2.0); // bar lines at 0, 2, ... 20
        assert_eq!(seek_target(&m, 5.0, 1, 40.0), 6.0);
        assert_eq!(seek_target(&m, 5.0, -1, 40.0), 2.0);
        assert_eq!(seek_target(&m, 1.0, -1, 40.0), 0.0, "before the first bar");
        assert_eq!(seek_target(&m, -2.0, -1, 40.0), 0.0, "during the lead-in");
        assert_eq!(seek_target(&m, 19.0, 5, 25.0), 25.0, "past the last bar is the end");
        assert_eq!(seek_target(&[], 10.0, 1, 100.0), 12.0);
        assert_eq!(seek_target(&[], 1.0, -1, 100.0), 0.0);
        assert_eq!(seek_target(&[], 99.0, 1, 100.0), 100.0);
    }

    #[test]
    fn format_score_groups_thousands() {
        assert_eq!(format_score(0), "0");
        assert_eq!(format_score(999), "999");
        assert_eq!(format_score(1_000), "1,000");
        assert_eq!(format_score(142_850), "142,850");
        assert_eq!(format_score(1_234_567), "1,234,567");
    }
}
