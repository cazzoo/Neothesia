use midi_file::midly;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceId(pub String);

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Midi,
    Lumi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capabilities {
    pub lights: bool,
    pub pressure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub kind: DeviceKind,
    pub capabilities: Capabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceSettings {
    pub enabled: bool,
    pub game_sound: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DeviceEvent {
    Connected(DeviceInfo),
    Disconnected(DeviceId),
    Midi {
        device: DeviceId,
        channel: u8,
        message: midly::MidiMessage,
    },
    /// Full message including F0 .. F7.
    SysEx { device: DeviceId, bytes: Vec<u8> },
}

pub fn classify(name: &str) -> (DeviceKind, Capabilities) {
    if name.to_lowercase().contains("lumi") {
        (
            DeviceKind::Lumi,
            Capabilities {
                lights: true,
                pressure: true,
            },
        )
    } else {
        (
            DeviceKind::Midi,
            Capabilities {
                lights: false,
                pressure: false,
            },
        )
    }
}

pub fn default_settings(name: &str, legacy_input: Option<&str>) -> DeviceSettings {
    let enabled = legacy_input == Some(name) || !name.contains("Through");
    DeviceSettings {
        enabled,
        game_sound: true,
    }
}
