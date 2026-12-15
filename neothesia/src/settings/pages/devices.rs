use crate::settings::interaction::SettingsInteraction;
use crate::settings::page::SettingsPage;
use crate::ui::components::{SectionHeader, SettingCard, ToggleSwitch};
use ::devices::{DeviceId, DeviceInfo, DeviceSettings};
use neothesia_core::config::Config;
use neothesia_core::design::spacing;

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

pub struct DevicesPage {
    scroll_offset: f32,
    /// Refreshed by the scene before each render.
    pub devices: Vec<(DeviceInfo, DeviceSettings, bool)>,
}

impl DevicesPage {
    pub fn new() -> Self {
        Self {
            scroll_offset: 0.0,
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
        _config: &Config,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
        _mouse_down: bool,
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
