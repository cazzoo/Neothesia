use crate::settings::interaction::SettingsInteraction;
use crate::settings::page::SettingsPage;
use crate::ui::components::{Dropdown, SectionHeader, SettingCard, Slider, ToggleSwitch};
use ::devices::{DeviceId, DeviceInfo, DeviceKind, DeviceSettings};
use neothesia_core::config::{
    ColourModeV1, Config, LumiSettingsV1, OctaveModeV1, LUMI_UI_BRIGHTNESS,
    LUMI_UI_FIXED_VELOCITY, LUMI_UI_SENSITIVITY,
};
use crate::gfx::prelude::{draw_rectangle, draw_text, Color, WHITE};
use neothesia_core::config::MicSettingsV1;
use neothesia_core::design::spacing;
use ::devices::mic::MicStatus;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    pub id: DeviceId,
    pub title: String,
    pub subtitle: Option<String>,
    pub enabled: bool,
    pub game_sound: Option<bool>,
}

/// Pure mapping from device state to display rows.
/// Connected devices first, then absent ones, each sorted by name.
pub fn device_rows(devices: &[(DeviceInfo, DeviceSettings, bool)]) -> Vec<DeviceRow> {
    let mut sorted: Vec<&(DeviceInfo, DeviceSettings, bool)> = devices.iter().collect();
    sorted.sort_by(|a, b| {
        (!a.2, &a.0.name, &a.0.id.0).cmp(&(!b.2, &b.0.name, &b.0.id.0))
    });

    sorted
        .into_iter()
        .map(|(info, settings, connected)| {
            let marker = if *connected { "●" } else { "○" };
            let title = if *connected {
                format!("{marker} {}", info.name)
            } else {
                format!("{marker} {} (not connected)", info.name)
            };

            let mut caps = Vec::new();
            if info.capabilities.lights {
                caps.push("lights");
            }
            if info.capabilities.pressure {
                caps.push("pressure");
            }
            let subtitle = (!caps.is_empty()).then(|| caps.join(" · "));

            DeviceRow {
                id: info.id.clone(),
                title,
                subtitle,
                enabled: settings.enabled,
                game_sound: settings.enabled.then_some(settings.game_sound),
            }
        })
        .collect()
}

/// Next value when a cycling dropdown is clicked.
fn next_octave_mode(m: OctaveModeV1) -> OctaveModeV1 {
    match m {
        OctaveModeV1::Auto => OctaveModeV1::Manual,
        OctaveModeV1::Manual => OctaveModeV1::Auto,
    }
}

fn next_colour_mode(m: ColourModeV1) -> ColourModeV1 {
    match m {
        ColourModeV1::Rainbow => ColourModeV1::Single,
        ColourModeV1::Single => ColourModeV1::Piano,
        ColourModeV1::Piano => ColourModeV1::Night,
        ColourModeV1::Night => ColourModeV1::Rainbow,
    }
}

fn octave_mode_label(m: OctaveModeV1) -> &'static str {
    match m {
        OctaveModeV1::Auto => "Auto (follows the music)",
        OctaveModeV1::Manual => "Manual (shift on the LUMI)",
    }
}

/// Colour-mode cycle including the untouched "device default" state.
fn next_colour_choice(m: Option<ColourModeV1>) -> Option<ColourModeV1> {
    match m {
        None => Some(ColourModeV1::Piano),
        Some(ColourModeV1::Single) => None,
        Some(m) => Some(next_colour_mode(m)),
    }
}

fn colour_choice_label(m: Option<ColourModeV1>) -> &'static str {
    m.map_or("Device default", colour_mode_label)
}

/// "Name: value" or "Name: device default" while the control is untouched.
fn value_label(name: &str, v: Option<u8>, unit: &str) -> String {
    match v {
        Some(v) => format!("{name}: {v}{unit}"),
        None => format!("{name}: device default"),
    }
}

fn colour_mode_label(m: ColourModeV1) -> &'static str {
    match m {
        ColourModeV1::Rainbow => "Rainbow",
        ColourModeV1::Single => "Single colour",
        ColourModeV1::Piano => "Piano",
        ColourModeV1::Night => "Night",
    }
}

/// Height of the LUMI settings panel drawn under a LUMI card.
const LUMI_PANEL_H: f32 = 4.0 * 64.0 + 8.0;

/// Draws the LUMI settings controls at `(x, y)`; returns the changed settings, if any.
#[allow(clippy::too_many_arguments)]
fn render_lumi_panel(
    x: f32,
    y: f32,
    width: f32,
    current: &LumiSettingsV1,
    mx: f32,
    my: f32,
    mouse_pressed: bool,
    mouse_down: bool,
) -> Option<LumiSettingsV1> {
    let gap = spacing::MD;
    let col_w = (width - gap) / 2.0;
    let (x1, x2) = (x, x + col_w + gap);
    let row = |n: f32| y + n * 64.0;
    let mut next = current.clone();
    let mut changed = false;

    let mut octave = Dropdown::new(x1, row(0.0), col_w, "Octave mode", octave_mode_label(current.octave_mode));
    octave.height = 56.0;
    if octave.render(mx, my, mouse_pressed) {
        next.octave_mode = next_octave_mode(current.octave_mode);
        changed = true;
    }
    let mut colour = Dropdown::new(x2, row(0.0), col_w, "Menu colour mode", colour_choice_label(current.menu_colour_mode));
    colour.height = 56.0;
    if colour.render(mx, my, mouse_pressed) {
        next.menu_colour_mode = next_colour_choice(current.menu_colour_mode);
        changed = true;
    }

    let slider = |sx: f32, sy: f32, label: String, v: f32, min: f32, max: f32| {
        Slider::new(sx, sy + 20.0, col_w, &label, v, min, max, "").render(mx, my, mouse_pressed, mouse_down)
    };
    if let Some(v) = slider(
        x1,
        row(1.0),
        value_label("Light brightness", current.light_brightness, "%"),
        current.light_brightness.unwrap_or(LUMI_UI_BRIGHTNESS) as f32,
        0.0,
        100.0,
    ) {
        next.light_brightness = Some(v.round() as u8);
        changed = true;
    }
    if let Some(v) = slider(
        x2,
        row(1.0),
        format!("Hint lead time: {:.1} s", current.hint_lead_ms as f32 / 1000.0),
        current.hint_lead_ms as f32,
        500.0,
        3000.0,
    ) {
        next.hint_lead_ms = ((v / 100.0).round() * 100.0) as u16;
        changed = true;
    }
    if let Some(v) = slider(
        x1,
        row(2.0),
        value_label("Strike sensitivity", current.strike_sensitivity, ""),
        current.strike_sensitivity.unwrap_or(LUMI_UI_SENSITIVITY) as f32,
        0.0,
        127.0,
    ) {
        next.strike_sensitivity = Some(v.round() as u8);
        changed = true;
    }
    if let Some(v) = slider(
        x2,
        row(2.0),
        value_label("Pressure sensitivity", current.pressure_sensitivity, ""),
        current.pressure_sensitivity.unwrap_or(LUMI_UI_SENSITIVITY) as f32,
        0.0,
        127.0,
    ) {
        next.pressure_sensitivity = Some(v.round() as u8);
        changed = true;
    }

    // `None` = untouched (device decides), `Some(0)` = explicitly off.
    let fixed = current.fixed_velocity.filter(|v| *v > 0);
    if let Some(v) = ToggleSwitch::new(x1, row(3.0) + 20.0, "Fixed velocity", fixed.is_some()).render(mx, my, mouse_pressed) {
        next.fixed_velocity = Some(if v { LUMI_UI_FIXED_VELOCITY } else { 0 });
        changed = true;
    }
    if let Some(fv) = fixed {
        if let Some(v) = slider(x2, row(3.0), format!("Velocity: {fv}"), fv as f32, 1.0, 127.0) {
            next.fixed_velocity = Some(v.round() as u8);
            changed = true;
        }
    }
    changed.then_some(next)
}

/// Text summarising the calibration of the microphone.
pub fn mic_calibration_label(m: &MicSettingsV1) -> String {
    if m.calibrated {
        format!("Delay {:.0} ms · noise {:.0} dB", m.latency_ms, m.noise_floor_db)
    } else {
        "Not calibrated".to_string()
    }
}

/// Next input in the list (wraps through "system default" = `None`).
fn next_mic_input(current: Option<&str>, inputs: &[String]) -> Option<String> {
    match current {
        None => inputs.first().cloned(),
        Some(c) => match inputs.iter().position(|i| i == c) {
            Some(i) => inputs.get(i + 1).cloned(),
            None => None,
        },
    }
}

/// Fraction (0..=1) of the level meter for a dBFS level on a -60..0 scale.
fn meter_fraction(level_db: f32) -> f32 {
    ((level_db + 60.0) / 60.0).clamp(0.0, 1.0)
}

const MIC_PANEL_H: f32 = 3.0 * 64.0 + 8.0;

/// Microphone controls under its device card; returns the interaction, if any.
#[allow(clippy::too_many_arguments)]
fn render_mic_panel(
    x: f32,
    y: f32,
    width: f32,
    current: &MicSettingsV1,
    status: &MicStatus,
    level_db: f32,
    inputs: &[String],
    mx: f32,
    my: f32,
    mouse_pressed: bool,
    mouse_down: bool,
    sensitivity_dragging: &mut bool,
) -> SettingsInteraction {
    let gap = spacing::MD;
    let col_w = (width - gap) / 2.0;
    let (x1, x2) = (x, x + col_w + gap);
    let mut result = SettingsInteraction::None;

    let label = current.input_device.as_deref().unwrap_or("System default");
    let mut input = Dropdown::new(x1, y, col_w, "Input device", label);
    input.height = 56.0;
    if input.render(mx, my, mouse_pressed) {
        let mut next = current.clone();
        next.input_device = next_mic_input(current.input_device.as_deref(), inputs);
        result = SettingsInteraction::MicrophoneSettingsChanged(next);
    }

    // Level meter, -60..0 dB.
    draw_text("Level", x2, y + 16.0, 14.0, WHITE);
    draw_rectangle(x2, y + 26.0, col_w, 14.0, Color::from_rgba(40, 44, 64, 255));
    draw_rectangle(
        x2,
        y + 26.0,
        col_w * meter_fraction(level_db),
        14.0,
        Color::from_rgba(90, 200, 140, 255),
    );

    if let Some(v) = Slider::new(
        x1,
        y + 64.0 + 20.0,
        col_w,
        &format!("Sensitivity: {:+.0} dB", current.sensitivity_db),
        current.sensitivity_db,
        -12.0,
        12.0,
        "",
    )
    .render(mx, my, mouse_pressed, mouse_down)
    {
        let mut next = current.clone();
        next.sensitivity_db = v.round().clamp(-12.0, 12.0);
        if next.sensitivity_db != current.sensitivity_db {
            result = SettingsInteraction::MicrophoneSensitivityChanged(next);
        }
        *sensitivity_dragging = true;
    } else if *sensitivity_dragging && !mouse_down {
        *sensitivity_dragging = false;
        result = SettingsInteraction::MicrophoneSensitivityCommitted;
    }

    let (bx, by, bw, bh) = (x2, y + 64.0 + 8.0, 160.0, 40.0);
    let hover = mx >= bx && mx <= bx + bw && my >= by && my <= by + bh;
    let fill = if hover { Color::from_rgba(80, 90, 130, 255) } else { Color::from_rgba(50, 56, 84, 255) };
    draw_rectangle(bx, by, bw, bh, fill);
    draw_text("Calibrate...", bx + 16.0, by + 26.0, 22.0, WHITE);
    if hover && mouse_pressed {
        result = SettingsInteraction::CalibrateMicrophone;
    }

    let status_text = match status {
        MicStatus::Starting => "starting…".to_string(),
        MicStatus::Unavailable(reason) => format!("unavailable: {reason}"),
        _ => mic_calibration_label(current),
    };
    draw_text(&status_text, x1, y + 2.0 * 64.0 + 24.0, 18.0, WHITE);
    result
}

pub struct DevicesPage {
    scroll_offset: f32,
    pub mic_status: MicStatus,
    /// The sensitivity slider is being dragged (its release saves the config).
    sensitivity_dragging: bool,
    pub mic_level_db: f32,
    pub mic_inputs: Vec<String>,
    /// Refreshed by the scene before each render.
    pub devices: Vec<(DeviceInfo, DeviceSettings, bool)>,
}

impl DevicesPage {
    pub fn new() -> Self {
        Self {
            scroll_offset: 0.0,
            mic_status: MicStatus::Off,
            sensitivity_dragging: false,
            mic_level_db: -90.0,
            mic_inputs: Vec::new(),
            devices: Vec::new(),
        }
    }
}

impl SettingsPage for DevicesPage {
    fn title(&self) -> &str {
        "Devices"
    }

    fn description(&self) -> &str {
        "Choose which keyboards are used and whether they make sound"
    }

    fn render(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        _height: f32,
        config: &Config,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
        mouse_down: bool,
    ) -> SettingsInteraction {
        let content_x = x + spacing::XL;
        let content_width = width - spacing::XL * 2.0;
        let my = my + self.scroll_offset;

        let header = SectionHeader::new(content_x, y - self.scroll_offset, content_width, "DEVICES");
        let mut card_y = header.render();

        let rows = device_rows(&self.devices);
        if rows.is_empty() {
            SettingCard::new(
                content_x,
                card_y,
                content_width,
                "No MIDI devices found",
                "Plug in a keyboard; it will appear here automatically",
            )
            .render();
            return SettingsInteraction::None;
        }

        let mut interaction = SettingsInteraction::None;
        for row in &rows {
            let card = SettingCard::new(
                content_x,
                card_y,
                content_width,
                &row.title,
                row.subtitle.as_deref().unwrap_or(""),
            );
            card.render();

            let toggle_x = content_x + content_width - 260.0 - spacing::LG;
            let current = self
                .devices
                .iter()
                .find(|(info, _, _)| info.id == row.id)
                .map(|(_, s, _)| *s);

            if let Some(current) = current {
                if let Some(v) =
                    ToggleSwitch::new(toggle_x, card_y + 16.0, "Enabled", row.enabled)
                        .render(mx, my, mouse_pressed)
                {
                    interaction = SettingsInteraction::DeviceSettingsChanged(
                        row.id.clone(),
                        DeviceSettings {
                            enabled: v,
                            ..current
                        },
                    );
                }
                if let Some(game_sound) = row.game_sound {
                    if let Some(v) =
                        ToggleSwitch::new(toggle_x, card_y + 46.0, "Game sound", game_sound)
                            .render(mx, my, mouse_pressed)
                    {
                        interaction = SettingsInteraction::DeviceSettingsChanged(
                            row.id.clone(),
                            DeviceSettings {
                                game_sound: v,
                                ..current
                            },
                        );
                    }
                }
            }

            card_y += card.height + spacing::MD;

            let is_lumi = self
                .devices
                .iter()
                .any(|(info, _, _)| info.id == row.id && info.kind == DeviceKind::Lumi);
            let is_mic = self
                .devices
                .iter()
                .any(|(info, _, _)| info.id == row.id && info.kind == DeviceKind::Microphone);
            if is_mic {
                let current = config.mic_settings(&row.id.0).cloned().unwrap_or_default();
                let next = render_mic_panel(
                    content_x,
                    card_y,
                    content_width,
                    &current,
                    &self.mic_status,
                    self.mic_level_db,
                    &self.mic_inputs,
                    mx,
                    my,
                    mouse_pressed,
                    mouse_down,
                    &mut self.sensitivity_dragging,
                );
                if !matches!(next, SettingsInteraction::None) {
                    interaction = next;
                }
                card_y += MIC_PANEL_H + spacing::MD;
            }

            if is_lumi && row.enabled {
                let current = config.lumi_settings(&row.id.0).cloned().unwrap_or_default();
                if let Some(next) = render_lumi_panel(
                    content_x,
                    card_y,
                    content_width,
                    &current,
                    mx,
                    my,
                    mouse_pressed,
                    mouse_down,
                ) {
                    interaction = SettingsInteraction::LumiSettingsChanged(row.id.clone(), next);
                }
                card_y += LUMI_PANEL_H + spacing::MD;
            }
        }

        interaction
    }

    fn handle_scroll(&mut self, delta: f32) {
        self.scroll_offset = (self.scroll_offset - delta * 20.0).max(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::devices::{Capabilities, DeviceKind};

    fn dev(
        name: &str,
        kind: DeviceKind,
        caps: bool,
        enabled: bool,
        connected: bool,
    ) -> (DeviceInfo, DeviceSettings, bool) {
        (
            DeviceInfo {
                id: DeviceId(name.into()),
                name: name.into(),
                kind,
                capabilities: Capabilities {
                    lights: caps,
                    pressure: caps,
                },
            },
            DeviceSettings {
                enabled,
                game_sound: true,
            },
            connected,
        )
    }

    #[test]
    fn lumi_cycles_visit_every_value() {
        let mut m = ColourModeV1::Piano;
        let seen: Vec<_> = (0..4)
            .map(|_| {
                m = next_colour_mode(m);
                m
            })
            .collect();
        assert_eq!(
            seen,
            [ColourModeV1::Night, ColourModeV1::Rainbow, ColourModeV1::Single, ColourModeV1::Piano]
        );
        // The device-default state is part of the colour cycle.
        let mut c = None;
        let seen: Vec<_> = (0..5)
            .map(|_| {
                c = next_colour_choice(c);
                c
            })
            .collect();
        assert_eq!(seen[4], None);
        assert!(seen[..4].iter().all(Option::is_some));
        assert_eq!(value_label("X", None, "%"), "X: device default");
        assert_eq!(value_label("X", Some(5), "%"), "X: 5%");
        assert_eq!(next_octave_mode(next_octave_mode(OctaveModeV1::Auto)), OctaveModeV1::Auto);
    }

    #[test]
    fn mic_label_and_helpers() {
        let mut m = MicSettingsV1::default();
        assert_eq!(mic_calibration_label(&m), "Not calibrated");
        m.latency_ms = 85.0;
        m.noise_floor_db = -52.0;
        m.calibrated = true;
        assert_eq!(mic_calibration_label(&m), "Delay 85 ms · noise -52 dB");
        m.latency_ms = 0.0;
        assert_eq!(mic_calibration_label(&m), "Delay 0 ms · noise -52 dB");
        let inputs = vec!["A".to_string(), "B".to_string()];
        assert_eq!(next_mic_input(None, &inputs), Some("A".into()));
        assert_eq!(next_mic_input(Some("A"), &inputs), Some("B".into()));
        assert_eq!(next_mic_input(Some("B"), &inputs), None);
        assert_eq!(meter_fraction(-60.0), 0.0);
        assert_eq!(meter_fraction(0.0), 1.0);
    }

    #[test]
    fn connected_lumi_enabled() {
        let rows = device_rows(&[dev("LUMI Keys BLOCK", DeviceKind::Lumi, true, true, true)]);
        assert_eq!(rows[0].title, "● LUMI Keys BLOCK");
        assert_eq!(rows[0].subtitle.as_deref(), Some("lights · pressure"));
        assert_eq!(rows[0].game_sound, Some(true));
        assert!(rows[0].enabled);
    }

    #[test]
    fn absent_disabled_through() {
        let rows = device_rows(&[dev("Midi Through", DeviceKind::Midi, false, false, false)]);
        assert_eq!(rows[0].title, "○ Midi Through (not connected)");
        assert_eq!(rows[0].subtitle, None);
        assert_eq!(rows[0].game_sound, None);
    }

    #[test]
    fn connected_first_then_absent_each_alphabetical() {
        let rows = device_rows(&[
            dev("Zeta", DeviceKind::Midi, false, true, false),
            dev("Beta", DeviceKind::Midi, false, true, true),
            dev("Alpha", DeviceKind::Midi, false, true, false),
            dev("Gamma", DeviceKind::Midi, false, true, true),
        ]);
        let names: Vec<&str> = rows.iter().map(|r| r.id.0.as_str()).collect();
        assert_eq!(names, ["Beta", "Gamma", "Alpha", "Zeta"]);
    }
}
