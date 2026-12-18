//! The play screen's controls: pure logic, layout, widgets and drawing.
//!
//! `PlyPlayingScene` keeps playback, scoring and MIDI; it hands this module a
//! [`HudView`] each frame and applies the [`HudAction`]s it returns.

pub mod layout;
pub mod logic;
pub mod widgets;

use std::time::Duration;

use crate::gfx::{KeyCode, is_key_pressed};

use logic::{Modal, Shortcut, seek_target, shortcut_for};

/// Everything the HUD needs to know about the song each frame.
#[derive(Default)]
pub struct HudView<'a> {
    pub paused: bool,
    pub playback_time: f32,
    pub song_length: f32,
    pub lead_in: f32,
    pub speed: f32,
    pub gain: f32,
    pub muted: bool,
    pub wait_mode: bool,
    /// The loop region, when Loop is on.
    pub looper: Option<(f32, f32)>,
    /// A lesson rung: speed, Wait, Loop and seeking are fixed.
    pub locked: bool,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub score: u64,
    pub streak: u32,
    pub accuracy: f32,
    pub measures: &'a [Duration],
    /// Notes the song is waiting for in wait mode.
    pub waiting_notes: Vec<u8>,
    pub modal: Modal,
}

/// What the player asked for; the scene applies it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HudAction {
    TogglePause,
    Resume,
    Restart,
    Leave,
    SpeedSteps(i32),
    SetGain(f32),
    ToggleMute,
    ToggleWait,
    ToggleLoop,
    SetLoop(f32, f32),
    Seek(f32),
    SetModal(Modal),
    AllSettings,
}

/// The action a keyboard shortcut means in the current state.
pub fn action_for_shortcut(shortcut: Shortcut, view: &HudView) -> Option<HudAction> {
    Some(match shortcut {
        Shortcut::TogglePause if view.modal == Modal::Pause => HudAction::Resume,
        Shortcut::TogglePause => HudAction::TogglePause,
        Shortcut::Escape => match view.modal {
            Modal::None => HudAction::SetModal(Modal::Pause),
            Modal::Pause => HudAction::Resume,
            Modal::Volume | Modal::Settings => HudAction::SetModal(Modal::None),
        },
        Shortcut::SeekBars(n) => {
            HudAction::Seek(seek_target(view.measures, view.playback_time, n, view.song_length))
        }
        Shortcut::SpeedSteps(n) => HudAction::SpeedSteps(n),
        Shortcut::ToggleLoop => HudAction::ToggleLoop,
        Shortcut::ToggleWait => HudAction::ToggleWait,
        Shortcut::ToggleMute => HudAction::ToggleMute,
    })
}

const SHORTCUT_KEYS: [KeyCode; 9] = [
    KeyCode::Escape,
    KeyCode::Space,
    KeyCode::Left,
    KeyCode::Right,
    KeyCode::Up,
    KeyCode::Down,
    KeyCode::L,
    KeyCode::W,
    KeyCode::M,
];

#[derive(Default)]
pub struct Hud {}

impl Hud {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read this frame's input and return what the player asked for.
    pub fn update(&mut self, _dt: f32, view: &HudView) -> Vec<HudAction> {
        let mut actions = Vec::new();
        for key in SHORTCUT_KEYS {
            if !is_key_pressed(key) {
                continue;
            }
            if let Some(action) = shortcut_for(key, view.modal, view.locked)
                .and_then(|s| action_for_shortcut(s, view))
            {
                actions.push(action);
            }
        }
        actions
    }

    /// Draw the HUD (nothing yet: the controls arrive in the next tasks).
    pub fn render(&self, _view: &HudView) {}

    /// The player is dragging the timeline (the song holds still).
    pub fn is_scrubbing(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::logic::{Modal, Shortcut};
    use super::*;
    use std::time::Duration;

    fn measures() -> Vec<Duration> {
        (0..11).map(|i| Duration::from_secs_f32(i as f32 * 2.0)).collect()
    }

    #[test]
    fn shortcuts_become_actions() {
        let m = measures();
        let view = HudView { playback_time: 5.0, song_length: 40.0, measures: &m, ..Default::default() };
        assert_eq!(action_for_shortcut(Shortcut::SeekBars(1), &view), Some(HudAction::Seek(6.0)));
        assert_eq!(action_for_shortcut(Shortcut::SeekBars(-1), &view), Some(HudAction::Seek(2.0)));
        assert_eq!(action_for_shortcut(Shortcut::SpeedSteps(-1), &view), Some(HudAction::SpeedSteps(-1)));
        assert_eq!(action_for_shortcut(Shortcut::ToggleLoop, &view), Some(HudAction::ToggleLoop));
        assert_eq!(action_for_shortcut(Shortcut::ToggleWait, &view), Some(HudAction::ToggleWait));
        assert_eq!(action_for_shortcut(Shortcut::ToggleMute, &view), Some(HudAction::ToggleMute));
        assert_eq!(action_for_shortcut(Shortcut::TogglePause, &view), Some(HudAction::TogglePause));

        let on_card = HudView { modal: Modal::Pause, ..Default::default() };
        assert_eq!(action_for_shortcut(Shortcut::TogglePause, &on_card), Some(HudAction::Resume));
        assert_eq!(action_for_shortcut(Shortcut::Escape, &on_card), Some(HudAction::Resume));

        let playing = HudView::default();
        assert_eq!(action_for_shortcut(Shortcut::Escape, &playing), Some(HudAction::SetModal(Modal::Pause)));

        let popover = HudView { modal: Modal::Volume, ..Default::default() };
        assert_eq!(action_for_shortcut(Shortcut::Escape, &popover), Some(HudAction::SetModal(Modal::None)));
    }
}
