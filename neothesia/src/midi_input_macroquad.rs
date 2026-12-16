use std::collections::{HashMap, HashSet};
use std::time::Instant;

use devices::{DeviceEvent, DeviceId, DeviceInfo, DeviceManager, DeviceSettings, MidirBackend};
use midi_file::midly::MidiMessage;
use neothesia_core::config::{Config, KnownDeviceV1};

const PRESSURE_HISTORY_LEN: usize = 128;

/// App-side adapter around the devices layer; also tracks pressure.
pub struct MacroquadMidiInputManager {
    manager: DeviceManager<MidirBackend>,
    pressure_history: Vec<f32>,
    pressed_notes: HashSet<u8>,
    note_pressures: HashMap<u8, f32>,
    /// Device ids already written to the config.
    persisted: HashSet<DeviceId>,
}

impl MacroquadMidiInputManager {
    pub fn new(config: &Config) -> Self {
        let settings: HashMap<DeviceId, DeviceSettings> = config
            .known_devices()
            .iter()
            .map(|d| {
                (
                    DeviceId(d.id.clone()),
                    DeviceSettings {
                        enabled: d.enabled,
                        game_sound: d.game_sound,
                    },
                )
            })
            .collect();
        let persisted = settings.keys().cloned().collect();
        let legacy = config.legacy_input().map(str::to_owned);
        log::info!(
            "[MIDI-IN] {} known devices, legacy input {:?}",
            settings.len(),
            legacy
        );

        Self {
            manager: DeviceManager::new(MidirBackend::default(), settings, legacy),
            pressure_history: vec![0.0; PRESSURE_HISTORY_LEN],
            pressed_notes: HashSet::new(),
            note_pressures: HashMap::new(),
            persisted,
        }
    }

    /// Poll the device layer (hot-plug, events) and update pressure tracking.
    pub fn poll(&mut self) -> Vec<DeviceEvent> {
        let events = self.manager.poll(Instant::now());
        for event in &events {
            if let DeviceEvent::Midi { message, .. } = event {
                self.track_pressure(message);
            }
        }

        let max_pressure = self.active_note_pressure();
        self.pressure_history.push(max_pressure);
        if self.pressure_history.len() > PRESSURE_HISTORY_LEN {
            self.pressure_history.remove(0);
        }
        events
    }

    fn track_pressure(&mut self, message: &MidiMessage) {
        match message {
            MidiMessage::NoteOn { key, .. } => {
                self.pressed_notes.insert(key.as_int());
            }
            MidiMessage::NoteOff { key, .. } => {
                self.pressed_notes.remove(&key.as_int());
                self.note_pressures.remove(&key.as_int());
            }
            MidiMessage::Aftertouch { key, vel } => {
                self.note_pressures
                    .insert(key.as_int(), vel.as_int() as f32 / 127.0);
            }
            MidiMessage::ChannelAftertouch { vel } => {
                let pressure = vel.as_int() as f32 / 127.0;
                for note in &self.pressed_notes {
                    self.note_pressures.insert(*note, pressure);
                }
            }
            _ => {}
        }
    }

    pub fn devices(&self) -> Vec<(DeviceInfo, DeviceSettings, bool)> {
        self.manager.devices()
    }

    /// Send raw bytes (SysEx) to a device.
    pub fn send(&mut self, id: &DeviceId, bytes: &[u8]) -> Result<(), String> {
        self.manager.send(id, bytes)
    }

    pub fn settings(&self) -> &HashMap<DeviceId, DeviceSettings> {
        self.manager.settings()
    }

    /// Apply new settings for a device and persist all known devices.
    pub fn set_device_settings(&mut self, id: &DeviceId, s: DeviceSettings, config: &mut Config) {
        self.manager.set_settings(id, s);
        self.persist(config);
    }

    /// Persist devices that appeared since the last call (with their defaults).
    pub fn persist_new_devices(&mut self, config: &mut Config) {
        if self.manager.settings().keys().any(|id| !self.persisted.contains(id)) {
            self.persist(config);
        }
    }

    fn persist(&mut self, config: &mut Config) {
        let mut known: Vec<KnownDeviceV1> = self
            .manager
            .settings()
            .iter()
            .map(|(id, s)| KnownDeviceV1 {
                id: id.0.clone(),
                enabled: s.enabled,
                game_sound: s.game_sound,
                // Keep the LUMI settings stored for this device.
                lumi: config.lumi_settings(&id.0).cloned(),
                mic: config.mic_settings(&id.0).cloned(),
            })
            .collect();
        known.sort_by(|a, b| a.id.cmp(&b.id));
        self.persisted = self.manager.settings().keys().cloned().collect();
        config.set_known_devices(known);
        config.save();
    }

    pub fn pressure_history(&self) -> &[f32] {
        &self.pressure_history
    }

    pub fn active_note_pressure(&self) -> f32 {
        self.note_pressures.values().copied().fold(0.0f32, f32::max)
    }
}
