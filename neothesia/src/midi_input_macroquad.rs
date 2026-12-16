use std::collections::{HashMap, HashSet};
use std::time::Instant;

use devices::mic::{CpalCapture, MicSettings, MicStatus};
use devices::{
    DeviceEvent, DeviceId, DeviceInfo, DeviceManager, DeviceSettings, MidirBackend, MIC_ID,
};
use midi_file::midly::MidiMessage;
use neothesia_core::config::{Config, KnownDeviceV1, MicSettingsV1};

const PRESSURE_HISTORY_LEN: usize = 128;

/// App-side adapter around the devices layer; also tracks pressure.
pub struct MacroquadMidiInputManager {
    manager: DeviceManager<MidirBackend>,
    pressure_history: Vec<f32>,
    pressed_notes: HashSet<u8>,
    note_pressures: HashMap<u8, f32>,
    /// Device ids already written to the config.
    persisted: HashSet<DeviceId>,
    mic_latency_ms: f32,
}

fn mic_settings_from(config: &Config) -> MicSettings {
    let m = config.mic_settings(MIC_ID).cloned().unwrap_or_default();
    MicSettings {
        input_device: m.input_device,
        latency_ms: m.latency_ms,
        noise_floor_db: m.noise_floor_db,
        sensitivity_db: m.sensitivity_db,
    }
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

        let mut manager = DeviceManager::new(MidirBackend::default(), settings, legacy);
        // The microphone entry exists always; it captures only when enabled (off by default).
        let mic_enabled = manager.settings().get(&DeviceId(MIC_ID.into())).is_some_and(|s| s.enabled);
        manager.set_microphone(
            Some(Box::new(CpalCapture::new())),
            mic_settings_from(config),
            mic_enabled,
        );

        Self {
            manager,
            pressure_history: vec![0.0; PRESSURE_HISTORY_LEN],
            pressed_notes: HashSet::new(),
            note_pressures: HashMap::new(),
            persisted,
            mic_latency_ms: config.mic_settings(MIC_ID).map_or(0.0, |m| m.latency_ms),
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

    /// Calibrated microphone delay, subtracted from microphone hit times.
    pub fn mic_latency_ms(&self) -> f32 {
        self.mic_latency_ms
    }

    pub fn microphone_status(&self) -> MicStatus {
        self.manager.microphone_status()
    }

    pub fn microphone_level_db(&self) -> f32 {
        self.manager.microphone_level_db()
    }

    pub fn microphone_inputs(&self) -> Vec<String> {
        self.manager.microphone_inputs()
    }

    /// Apply microphone settings (restarts capture), persist them with the enabled flag.
    pub fn set_microphone(&mut self, enabled: bool, settings: MicSettingsV1, config: &mut Config) {
        config.set_mic_settings(MIC_ID, settings);
        self.mic_latency_ms = config.mic_settings(MIC_ID).map_or(0.0, |m| m.latency_ms);
        let id = DeviceId(MIC_ID.into());
        let game_sound = self.manager.settings().get(&id).is_some_and(|s| s.game_sound);
        self.manager.set_settings(&id, DeviceSettings { enabled, game_sound });
        self.manager.set_microphone(
            Some(Box::new(CpalCapture::new())),
            mic_settings_from(config),
            enabled,
        );
        self.persist(config);
    }

    /// Live sensitivity change: updates the running capture and the in-memory config only.
    /// The caller saves the config when the slider is released.
    pub fn set_microphone_sensitivity(&mut self, settings: MicSettingsV1, config: &mut Config) {
        self.manager.set_microphone_sensitivity_db(settings.sensitivity_db);
        config.set_mic_settings(MIC_ID, settings);
    }

    pub fn pressure_history(&self) -> &[f32] {
        &self.pressure_history
    }

    pub fn active_note_pressure(&self) -> f32 {
        self.note_pressures.values().copied().fold(0.0f32, f32::max)
    }
}
