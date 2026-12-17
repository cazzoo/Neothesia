//! Microphone calibration screen: stay quiet, then play C4 on every click.

use std::time::Duration;

use macroquad::prelude::*;
use midi_file::midly::{num::u7, MidiMessage};
use neothesia_core::config::MicSettingsV1;

use super::PlyScene;
use crate::context_macroquad::MacroquadContext;
use crate::mic_calibration::{Calibration, CalibrationResult, Phase, CLICK_COUNT, CLICK_NOTE, is_calibration_onset};
use crate::mic_filter::now_secs;
use crate::virtual_resolution::{vh, vmouse, vw};
use crate::NeothesiaEvent;
use crate::ui::components::{Header, NavItem};
use devices::mic::MicStatus;

const CLICK_LENGTH_SECS: f64 = 0.15;

pub struct MicCalibrationScene {
    /// `None` when the microphone is not running (an instruction is shown instead).
    calibration: Option<Calibration>,
    onsets: Vec<f64>,
    click_off_at: Option<f64>,
    pending_event: Option<NeothesiaEvent>,
    header: Header,
    mouse_was_down: bool,
}

impl MicCalibrationScene {
    pub fn new(ctx: &MacroquadContext) -> Self {
        let running = ctx.midi_input.microphone_status() == MicStatus::Running;
        Self {
            calibration: running.then(|| Calibration::new(now_secs())),
            onsets: Vec::new(),
            click_off_at: None,
            pending_event: None,
            header: Header::for_page(NavItem::Settings),
            mouse_was_down: true,
        }
    }

    fn restart(&mut self) {
        self.calibration = Some(Calibration::new(now_secs()));
        self.onsets.clear();
    }

    fn accept(&mut self, ctx: &mut MacroquadContext, latency_ms: f32, noise_floor_db: f32) {
        let mut settings: MicSettingsV1 =
            ctx.config.mic_settings(devices::MIC_ID).cloned().unwrap_or_default();
        settings.latency_ms = latency_ms;
        settings.noise_floor_db = noise_floor_db;
        settings.calibrated = true;
        let enabled = ctx
            .midi_input
            .settings()
            .get(&devices::DeviceId(devices::MIC_ID.into()))
            .is_some_and(|s| s.enabled);
        ctx.midi_input.set_microphone(enabled, settings, &mut ctx.config);
        self.pending_event = Some(NeothesiaEvent::Back);
    }

    fn instruction(&self) -> (String, Option<&'static str>) {
        match self.calibration.as_ref().map(Calibration::phase) {
            None => ("Turn the microphone on first (Settings > Devices)".into(), None),
            Some(Phase::Silence) => ("Stay quiet...".into(), None),
            Some(Phase::Clicks { fired }) => (
                format!("Play C4 on every click ({}/{})", fired, CLICK_COUNT),
                None,
            ),
            Some(Phase::Done(CalibrationResult::Ok { latency_ms, noise_floor_db })) => (
                format!("Delay {:.0} ms · noise {:.0} dB", latency_ms, noise_floor_db),
                None,
            ),
            Some(Phase::Done(r)) => (
                r.failure_message().unwrap_or_default().to_string(),
                None,
            ),
        }
    }

    /// Draws a button and returns whether it was clicked this frame.
    fn button(label: &str, x: f32, y: f32, w: f32, mx: f32, my: f32, clicked: bool) -> bool {
        let h = 44.0;
        let hover = mx >= x && mx <= x + w && my >= y && my <= y + h;
        let fill = if hover { Color::from_rgba(80, 90, 130, 255) } else { Color::from_rgba(50, 56, 84, 255) };
        draw_rectangle(x, y, w, h, fill);
        draw_text(label, x + 16.0, y + 29.0, 24.0, WHITE);
        hover && clicked
    }
}

impl PlyScene for MicCalibrationScene {
    fn update(&mut self, ctx: &mut MacroquadContext, _delta: Duration) -> Option<NeothesiaEvent> {
        let now = now_secs();
        let level = ctx.midi_input.microphone_level_db();
        // The capture opens asynchronously: begin once it is actually running.
        if self.calibration.is_none() && ctx.midi_input.microphone_status() == MicStatus::Running {
            self.restart();
        }
        if let Some(cal) = &mut self.calibration {
            let onsets = std::mem::take(&mut self.onsets);
            if cal.update(now, level, &onsets) {
                ctx.output_manager.connection().midi_event(
                    0u8.into(),
                    MidiMessage::NoteOn { key: u7::new(CLICK_NOTE), vel: u7::new(100) },
                );
                self.click_off_at = Some(now + CLICK_LENGTH_SECS);
            }
        }
        if let Some(t) = self.click_off_at
            && now >= t
        {
            self.click_off_at = None;
            ctx.output_manager.connection().midi_event(
                0u8.into(),
                MidiMessage::NoteOff { key: u7::new(CLICK_NOTE), vel: u7::new(0) },
            );
        }
        if is_key_pressed(KeyCode::Escape) {
            self.pending_event = Some(NeothesiaEvent::Back);
        }
        self.pending_event.take()
    }

    fn handle_midi_event(&mut self, _channel: u8, message: &MidiMessage) {
        // Only C4 counts: the click, harmonics and subharmonics must not.
        if is_calibration_onset(message) {
            self.onsets.push(now_secs());
        }
    }

    fn handle_midi_event_at(&mut self, channel: u8, message: &MidiMessage, _offset: f64) {
        // Calibration measures the raw delay: no latency compensation here.
        self.handle_midi_event(channel, message);
    }

    fn render(&mut self, ctx: &mut MacroquadContext) {
        clear_background(Color::from_rgba(14, 16, 28, 255));
        let (mx, my) = vmouse();
        let down = is_mouse_button_down(MouseButton::Left);
        let clicked = down && !self.mouse_was_down;
        self.mouse_was_down = down;

        draw_text("Calibrate microphone", 60.0, 140.0, 40.0, WHITE);
        let (text, _) = self.instruction();
        draw_text(&text, 60.0, vh() * 0.4, 48.0, WHITE);

        // Level meter, -60..0 dB.
        let level = ctx.midi_input.microphone_level_db();
        let frac = ((level + 60.0) / 60.0).clamp(0.0, 1.0);
        let bar_w = vw() - 120.0;
        draw_rectangle(60.0, vh() * 0.4 + 40.0, bar_w, 16.0, Color::from_rgba(40, 44, 64, 255));
        draw_rectangle(60.0, vh() * 0.4 + 40.0, bar_w * frac, 16.0, Color::from_rgba(90, 200, 140, 255));

        let y = vh() * 0.4 + 110.0;
        match self.calibration.as_ref().map(Calibration::phase).cloned() {
            Some(Phase::Done(CalibrationResult::Ok { latency_ms, noise_floor_db })) => {
                if Self::button("Accept", 60.0, y, 160.0, mx, my, clicked) {
                    self.accept(ctx, latency_ms, noise_floor_db);
                }
                if Self::button("Retry", 240.0, y, 160.0, mx, my, clicked) {
                    self.restart();
                }
            }
            Some(Phase::Done(_)) => {
                if Self::button("Retry", 60.0, y, 160.0, mx, my, clicked) {
                    self.restart();
                }
            }
            _ => {}
        }
        if Self::button("Back", 60.0, vh() - 80.0, 160.0, mx, my, clicked) {
            self.pending_event = Some(NeothesiaEvent::Back);
        }
        // The Settings tab returns to Settings like Back; other tabs leave calibration.
        match self.header.render(mx, my, clicked) {
            Some(NavItem::Back | NavItem::Settings) => self.pending_event = Some(NeothesiaEvent::Back),
            Some(nav) => self.pending_event = Some(nav.event(None)),
            None => {}
        }
    }
}
