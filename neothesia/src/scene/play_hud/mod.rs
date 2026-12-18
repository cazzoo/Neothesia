//! The play screen's controls: pure logic, layout, widgets and drawing.
//!
//! `PlyPlayingScene` keeps playback, scoring and MIDI; it hands this module a
//! [`HudView`] each frame and applies the [`HudAction`]s it returns.

pub mod feedback;
pub mod layout;
pub mod logic;
pub mod overlays;
pub mod panels;
pub mod popovers;
pub mod timeline;
pub mod widgets;

use std::time::Duration;

use crate::gfx::{KeyCode, is_key_pressed};

use layout::hud_layout;
use logic::{HudFade, Modal, Shortcut, seek_target, shortcut_for};
use panels::{Control, action_for_click, control_at, render_top};
use overlays::{pause_action_at, pause_layout};
use popovers::{Popovers, pop_layout};
use timeline::Timeline;
use widgets::Pointer;

use crate::virtual_resolution::{vh, vw};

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
    /// Scale of the streak number (pulses when it grows; 0 means unset).
    pub streak_scale: f32,
    pub accuracy: f32,
    pub measures: &'a [Duration],
    /// Notes the song is waiting for in wait mode.
    pub waiting_notes: Vec<u8>,
    pub modal: Modal,
    /// The waterfall's fall speed (the config's unit).
    pub fall_speed: f32,
    /// Top edge of the on-screen keyboard (0 when unknown).
    pub keyboard_top: f32,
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
    SetFallSpeed(f32),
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
pub struct Hud {
    fade: HudFade,
    last_pointer: Option<(f32, f32)>,
    /// The control under the pointer and for how long (tooltips show after a short hover).
    hover: Option<(Control, f32)>,
    timeline: Timeline,
    popovers: Popovers,
    /// Seconds since the HUD was created (drives the Wait cue's pulse).
    clock: f32,
}

/// Hover time before a tooltip shows.
const TOOLTIP_DELAY_SECS: f32 = 0.4;

impl Hud {
    pub fn new() -> Self {
        Self::default()
    }

    /// Read this frame's input and return what the player asked for.
    pub fn update(&mut self, dt: f32, view: &HudView) -> Vec<HudAction> {
        let mut actions = Vec::new();
        self.clock += dt;
        let p = Pointer::now();
        let layout = hud_layout(vw(), vh());

        // Fade: any pointer movement or press wakes the HUD; pause, countdown and popovers
        // keep it fully visible.
        let moved = self.last_pointer.is_some_and(|(x, y)| (x - p.x).abs() + (y - p.y).abs() > 1.0);
        self.last_pointer = Some((p.x, p.y));
        let force_full = view.paused || view.playback_time < 0.0 || view.modal != Modal::None;
        // A shortcut also wakes it, so a keyboard-only player sees what the key changed.
        let key_used = SHORTCUT_KEYS.iter().any(|k| is_key_pressed(*k));
        self.fade.update(dt, moved || p.down || key_used, force_full);

        // Tooltip hover.
        self.hover = match (control_at(&layout, p.x, p.y), self.hover) {
            (Some(c), Some((h, t))) if c == h => Some((c, t + dt)),
            (Some(c), _) => Some((c, 0.0)),
            (None, _) => None,
        };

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

        if view.modal == Modal::Pause && p.just_pressed {
            let pause = pause_layout(vw(), vh());
            actions.extend(pause_action_at(&pause, p.x, p.y));
        }

        // The pause card (drawn later) owns the clicks while it is up. With a popover open only
        // popover buttons respond, so a click cannot change the song behind it.
        if p.just_pressed && view.modal != Modal::Pause {
            if let Some(action) = action_for_click(&layout, view.locked, p.x, p.y) {
                let action = match action {
                    HudAction::SetModal(m) if view.modal == m => HudAction::SetModal(Modal::None),
                    other => other,
                };
                if view.modal == Modal::None || matches!(action, HudAction::SetModal(_)) {
                    actions.push(action);
                }
            }
        }

        // A press outside an open popover closes it (unless it already switched popovers).
        let canvas = (vw(), vh());
        if p.just_pressed && matches!(view.modal, Modal::Volume | Modal::Settings) {
            let on_panel = pop_layout(view.modal, &layout, view.locked, canvas.0, canvas.1)
                .is_some_and(|pl| pl.panel.contains(p.x, p.y));
            if !on_panel && !actions.iter().any(|a| matches!(a, HudAction::SetModal(_))) {
                actions.push(HudAction::SetModal(Modal::None));
            }
        }

        self.timeline.update(&layout.timeline_track, view, &p, &mut actions);
        self.popovers.update(&layout, view, canvas, &p, &mut actions);
        actions
    }

    /// Draw the HUD over the song.
    pub fn render(&self, view: &HudView) {
        let layout = hud_layout(vw(), vh());
        let tip = self
            .hover
            .filter(|(_, t)| *t >= TOOLTIP_DELAY_SECS && view.modal == Modal::None)
            .map(|(c, _)| c);
        let p = Pointer::now();
        render_top(&layout, view, &p, self.fade.alpha(), tip);
        self.timeline.render(&layout.timeline_track, view, &p, self.fade.alpha());
        self.popovers.render(&layout, view, (vw(), vh()), &p);
        let canvas = (vw(), vh());
        overlays::render_countdown(view, canvas);
        overlays::render_wait_chip(view, canvas, self.clock);
        if view.modal == Modal::Pause {
            overlays::render_pause(view, canvas, &p);
        }
    }

    /// The player is dragging the timeline (the song holds still).
    pub fn is_scrubbing(&self) -> bool {
        self.timeline.is_scrubbing()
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
