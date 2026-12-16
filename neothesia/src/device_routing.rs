//! Pure routing of device events to the active scene, the synth and the toast.

use std::collections::HashMap;

use devices::{DeviceEvent, DeviceId, DeviceKind, DeviceSettings};
use midi_file::midly::MidiMessage;

#[derive(Debug, Default, PartialEq)]
pub struct Routed {
    pub to_scene: Option<(u8, MidiMessage)>,
    pub to_synth: Option<(u8, MidiMessage)>,
    pub toast: Option<String>,
    /// Hand the event to the LUMI driver (SysEx replies, hot-plug).
    pub to_lumi: bool,
    /// Seconds added to a hit's timestamp (negative for the microphone's latency).
    pub time_offset_secs: f64,
    /// The event came from the microphone (its synth sound must skip the feedback guard).
    pub from_mic: bool,
}

pub fn route(
    event: &DeviceEvent,
    settings: &HashMap<DeviceId, DeviceSettings>,
    mic_latency_ms: f32,
) -> Routed {
    match event {
        DeviceEvent::Midi {
            device,
            channel,
            message,
        } => {
            let game_sound = settings.get(device).is_none_or(|s| s.game_sound);
            let from_mic = device.0 == devices::MIC_ID;
            let kind = if from_mic { DeviceKind::Microphone } else { DeviceKind::Midi };
            Routed {
                to_scene: Some((*channel, *message)),
                to_synth: game_sound.then_some((*channel, *message)),
                toast: None,
                to_lumi: false,
                time_offset_secs: crate::mic_filter::timing_offset_secs(kind, mic_latency_ms),
                from_mic,
            }
        }
        DeviceEvent::Connected(info) => Routed {
            toast: Some(format!("🎹 Connected: {}", info.name)),
            to_lumi: true,
            ..Routed::default()
        },
        DeviceEvent::Disconnected(id) => Routed {
            toast: Some(format!("🎹 Disconnected: {id}")),
            to_lumi: true,
            ..Routed::default()
        },
        DeviceEvent::SysEx { device, bytes } => {
            log::debug!("[MIDI-IN] SysEx from {device}: {} bytes", bytes.len());
            Routed {
                to_lumi: true,
                ..Routed::default()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use devices::{Capabilities, DeviceInfo, DeviceKind};
    use midi_file::midly::num::u7;

    fn settings(game_sound: bool) -> HashMap<DeviceId, DeviceSettings> {
        HashMap::from([(
            DeviceId("P".into()),
            DeviceSettings {
                enabled: true,
                game_sound,
            },
        )])
    }

    fn note_on() -> DeviceEvent {
        DeviceEvent::Midi {
            device: DeviceId("P".into()),
            channel: 0,
            message: MidiMessage::NoteOn {
                key: u7::new(60),
                vel: u7::new(90),
            },
        }
    }

    #[test]
    fn game_sound_off_scores_but_silent() {
        let r = route(&note_on(), &settings(false), 0.0);
        assert!(r.to_scene.is_some());
        assert!(r.to_synth.is_none());
    }

    #[test]
    fn game_sound_on_plays() {
        let r = route(&note_on(), &settings(true), 0.0);
        assert!(r.to_scene.is_some());
        assert!(r.to_synth.is_some());
    }

    #[test]
    fn mic_events_carry_latency_offset() {
        let ev = DeviceEvent::Midi {
            device: DeviceId(devices::MIC_ID.into()),
            channel: 0,
            message: MidiMessage::NoteOn {
                key: u7::new(60),
                vel: u7::new(90),
            },
        };
        let r = route(&ev, &HashMap::new(), 80.0);
        assert!(r.from_mic);
        assert!((r.time_offset_secs + 0.08).abs() < 1e-9);
        assert_eq!(route(&note_on(), &settings(true), 80.0).time_offset_secs, 0.0);
    }

    #[test]
    fn sysex_goes_to_the_lumi_driver_only() {
        let ev = DeviceEvent::SysEx {
            device: DeviceId("P".into()),
            bytes: vec![0xF0, 0x7E, 0xF7],
        };
        assert_eq!(
            route(&ev, &settings(true), 0.0),
            Routed {
                to_lumi: true,
                ..Routed::default()
            }
        );
    }

    #[test]
    fn connect_toast() {
        let ev = DeviceEvent::Connected(DeviceInfo {
            id: DeviceId("LUMI Keys".into()),
            name: "LUMI Keys".into(),
            kind: DeviceKind::Lumi,
            capabilities: Capabilities {
                lights: true,
                pressure: true,
            },
        });
        let r = route(&ev, &HashMap::new(), 0.0);
        assert_eq!(r.toast.as_deref(), Some("🎹 Connected: LUMI Keys"));
    }
}
