use crate::{
    Capabilities, DeviceEvent, DeviceId, DeviceInfo, DeviceKind, DeviceSettings, OutputHandle,
    PortBackend, PortHandle, classify, default_settings, normalize_port_name,
    mic::{
        AudioCapture, DetectorConfig, MicSettings, MicStatus, MonophonicDetector, NoteDetector,
        rms_db,
    },
};
use midi_file::midly::{MidiMessage, live::LiveEvent, num::u7};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

const SCAN_INTERVAL: Duration = Duration::from_secs(1);
/// Partial SysEx buffers larger than this are dropped.
const MAX_SYSEX: usize = 64 * 1024;
/// Id (and name) of the microphone pseudo-device.
/// Id (and name) of the microphone device.
pub const MIC_ID: &str = "Microphone";
/// Level reported before any audio arrived.
const MIC_SILENCE_DB: f32 = -120.0;

/// Keeps the microphone's `OpenPort` shaped like a MIDI one; the capture is owned by `Mic`.
struct MicHandle;
impl PortHandle for MicHandle {}

struct Mic {
    capture: Box<dyn AudioCapture>,
    settings: MicSettings,
    status: MicStatus,
    /// f32 bits of the last frame's RMS in dBFS, written by the audio thread.
    level: Arc<AtomicU32>,
    /// f32 bits of the detection threshold in dBFS, read by the audio thread.
    threshold: Arc<AtomicU32>,
    /// `capture.start` was called and its result has not arrived yet.
    pending: bool,
}

struct OpenPort {
    _handle: Box<dyn PortHandle>,
    held: Vec<(u8, u7)>,
    /// Name group the device belongs to (ports sharing a name).
    group: String,
    /// SysEx being reassembled (starts with F0).
    sysex: Option<Vec<u8>>,
}

pub struct DeviceManager<B: PortBackend> {
    backend: B,
    settings: HashMap<DeviceId, DeviceSettings>,
    legacy_input: Option<String>,
    last_scan: Option<Instant>,
    last_ports: Vec<String>,
    list_failing: bool,
    /// id -> port name for the latest listing
    present: Vec<(DeviceId, String, usize)>,
    known: HashMap<DeviceId, DeviceInfo>,
    open: HashMap<DeviceId, OpenPort>,
    failed: HashSet<DeviceId>,
    outputs: HashMap<DeviceId, Box<dyn OutputHandle>>,
    group_counts: HashMap<String, Vec<String>>,
    /// Groups whose size changed since the last reconcile: all their devices restart.
    restart_groups: HashSet<String>,
    mic: Option<Mic>,
    tx: Sender<(DeviceId, Vec<u8>)>,
    rx: Receiver<(DeviceId, Vec<u8>)>,
}

impl<B: PortBackend> DeviceManager<B> {
    pub fn new(
        backend: B,
        settings: HashMap<DeviceId, DeviceSettings>,
        legacy_input: Option<String>,
    ) -> Self {
        let (tx, rx) = channel();
        Self {
            backend,
            settings,
            legacy_input,
            last_scan: None,
            last_ports: Vec::new(),
            list_failing: false,
            present: Vec::new(),
            known: HashMap::new(),
            open: HashMap::new(),
            failed: HashSet::new(),
            outputs: HashMap::new(),
            group_counts: HashMap::new(),
            restart_groups: HashSet::new(),
            mic: None,
            tx,
            rx,
        }
    }

    pub fn poll(&mut self, now: Instant) -> Vec<DeviceEvent> {
        let mut events = Vec::new();
        self.drain(&mut events);

        let due = self
            .last_scan
            .is_none_or(|t| now.saturating_duration_since(t) >= SCAN_INTERVAL);
        if due {
            self.last_scan = Some(now);
            self.rescan();
        }

        self.reconcile(&mut events);
        events
    }

    fn rescan(&mut self) {
        let ports = match self.backend.list_inputs() {
            Ok(ports) => {
                self.list_failing = false;
                ports
            }
            Err(err) => {
                // Keep the current state; log once per transition into failure.
                if !self.list_failing {
                    log::error!("Failed to list MIDI inputs: {err}");
                    self.list_failing = true;
                }
                return;
            }
        };
        if ports == self.last_ports {
            return;
        }
        self.failed.clear();

        // Group by normalised name (ALSA client:port suffix stripped) for ids; the raw name
        // plus its occurrence among identical raw names addresses the physical port.
        let mut groups: HashMap<String, Vec<String>> = HashMap::new();
        let mut raw_counts: HashMap<&str, usize> = HashMap::new();
        let mut present = Vec::new();
        for raw in &ports {
            let base = normalize_port_name(raw);
            let group = groups.entry(base.to_string()).or_default();
            group.push(raw.clone());
            let n = group.len();
            let id = if n == 1 {
                DeviceId(base.to_string())
            } else {
                DeviceId(format!("{base} #{n}"))
            };
            let c = raw_counts.entry(raw.as_str()).or_insert(0);
            present.push((id, raw.clone(), *c));
            *c += 1;
        }

        for (id, name, _) in &present {
            let base = normalize_port_name(name);
            let (kind, capabilities) = classify(base);
            self.known.insert(
                id.clone(),
                DeviceInfo {
                    id: id.clone(),
                    name: base.to_string(),
                    kind,
                    capabilities,
                },
            );
            let legacy = self.legacy_input.as_deref();
            self.settings
                .entry(id.clone())
                .or_insert_with(|| default_settings(name, legacy));
        }

        // Ids shift when a group changes size, so every open device of a changed group is
        // closed and reopened fresh.
        // (A changed raw-name list, e.g. a new ALSA client number, also invalidates handles.)
        for (group, old) in &self.group_counts {
            if groups.get(group) != Some(old) {
                self.restart_groups.insert(group.clone());
            }
        }
        self.group_counts = groups;

        self.present = present;
        self.last_ports = ports;
    }

    fn reconcile(&mut self, events: &mut Vec<DeviceEvent>) {
        // Close what is gone or disabled.
        let to_close: Vec<DeviceId> = self
            .open
            .iter()
            .filter(|(id, port)| {
                let here = self.present.iter().any(|(p, _, _)| p == *id)
                    || (id.0 == MIC_ID && self.mic.is_some());
                let enabled = self.settings.get(*id).is_none_or(|s| s.enabled);
                !here || !enabled || self.restart_groups.contains(&port.group)
            })
            .map(|(id, _)| id.clone())
            .collect();
        self.restart_groups.clear();
        for id in to_close {
            self.outputs.remove(&id);
            if id.0 == MIC_ID {
                self.stop_mic();
            }
            if let Some(port) = self.open.remove(&id) {
                for (channel, key) in port.held {
                    events.push(DeviceEvent::Midi {
                        device: id.clone(),
                        channel,
                        message: MidiMessage::NoteOff {
                            key,
                            vel: u7::new(0),
                        },
                    });
                }
            }
            events.push(DeviceEvent::Disconnected(id));
        }

        // Open what should be open.
        let candidates: Vec<(DeviceId, String, usize)> = self.present.clone();
        for (id, name, occurrence) in candidates {
            let enabled = self.settings.get(&id).is_some_and(|s| s.enabled);
            if !enabled || self.open.contains_key(&id) || self.failed.contains(&id) {
                continue;
            }
            match self
                .backend
                .open(&name, occurrence, id.clone(), self.tx.clone())
            {
                Ok(handle) => {
                    self.open.insert(
                        id.clone(),
                        OpenPort {
                            _handle: handle,
                            held: Vec::new(),
                            group: normalize_port_name(&name).to_string(),
                            sysex: None,
                        },
                    );
                    events.push(DeviceEvent::Connected(self.known[&id].clone()));
                }
                Err(err) => {
                    log::error!("Failed to open MIDI input '{name}': {err}");
                    self.failed.insert(id);
                }
            }
        }

        self.reconcile_mic(events);
    }

    /// Starts the microphone capture when it is enabled and not running.
    fn reconcile_mic(&mut self, events: &mut Vec<DeviceEvent>) {
        let id = DeviceId(MIC_ID.into());
        let enabled = self.settings.get(&id).is_some_and(|s| s.enabled);
        let Some(mic) = &mut self.mic else {
            return;
        };
        if !enabled {
            if mic.pending {
                mic.capture.stop();
                mic.pending = false;
            }
            mic.status = MicStatus::Off;
            return;
        }
        if self.open.contains_key(&id) || self.failed.contains(&id) {
            return;
        }
        if mic.pending {
            self.finish_mic_start(events);
            return;
        }

        let tx = self.tx.clone();
        let level = mic.level.clone();
        let device = id.clone();
        let mut detector: Option<(u32, MonophonicDetector)> = None;
        let threshold = mic.threshold.clone();
        let sink = Box::new(move |samples: &[f32], rate: u32| {
            level.store(rms_db(samples).to_bits(), Ordering::Relaxed);
            let det = match &mut detector {
                Some((r, d)) if *r == rate => d,
                slot => {
                    let cfg = DetectorConfig {
                        sample_rate: rate,
                        threshold_db: f32::from_bits(threshold.load(Ordering::Relaxed)),
                    };
                    &mut slot.insert((rate, MonophonicDetector::new(cfg))).1
                }
            };
            det.set_threshold_db(f32::from_bits(threshold.load(Ordering::Relaxed)));
            for n in det.process(samples) {
                let bytes = if n.on {
                    vec![0x90, n.note, n.velocity.max(1)]
                } else {
                    vec![0x80, n.note, 0]
                };
                let _ = tx.send((device.clone(), bytes));
            }
        });
        match mic.capture.start(mic.settings.input_device.as_deref(), sink) {
            Ok(()) => {
                mic.pending = true;
                mic.status = MicStatus::Starting;
                self.finish_mic_start(events);
            }
            Err(err) => self.mic_start_failed(err),
        }
    }

    /// Checks whether the capture finished opening and publishes the outcome.
    fn finish_mic_start(&mut self, events: &mut Vec<DeviceEvent>) {
        let id = DeviceId(MIC_ID.into());
        let Some(mic) = &mut self.mic else {
            return;
        };
        match mic.capture.poll_start() {
            None => {}
            Some(Ok(())) => {
                mic.pending = false;
                mic.status = MicStatus::Running;
                self.open.insert(
                    id.clone(),
                    OpenPort {
                        _handle: Box::new(MicHandle),
                        held: Vec::new(),
                        group: MIC_ID.to_string(),
                        sysex: None,
                    },
                );
                events.push(DeviceEvent::Connected(self.known[&id].clone()));
            }
            Some(Err(err)) => self.mic_start_failed(err),
        }
    }

    fn mic_start_failed(&mut self, err: String) {
        log::error!("Microphone unavailable: {err}");
        if let Some(mic) = &mut self.mic {
            mic.pending = false;
            mic.status = MicStatus::Unavailable(err);
        }
        self.failed.insert(DeviceId(MIC_ID.into()));
    }

    fn stop_mic(&mut self) {
        if let Some(mic) = &mut self.mic {
            mic.capture.stop();
            mic.pending = false;
            mic.level.store(MIC_SILENCE_DB.to_bits(), Ordering::Relaxed);
            if matches!(mic.status, MicStatus::Running | MicStatus::Starting) {
                mic.status = MicStatus::Off;
            }
        }
    }

    /// Installs (or, with `None`, removes) the microphone device. It is listed by
    /// `devices()` and starts capturing on the next `poll` once `enabled`. Calling this
    /// again restarts the capture so new settings take effect.
    pub fn set_microphone(
        &mut self,
        capture: Option<Box<dyn AudioCapture>>,
        settings: MicSettings,
        enabled: bool,
    ) {
        let id = DeviceId(MIC_ID.into());
        // Close a running capture through the normal path (held notes get a NoteOff).
        if self.open.contains_key(&id) {
            self.restart_groups.insert(MIC_ID.to_string());
        }
        self.failed.remove(&id);
        match capture {
            Some(capture) => {
                if let Some(old) = &mut self.mic {
                    old.capture.stop();
                }
                self.mic = Some(Mic {
                    capture,
                    threshold: Arc::new(AtomicU32::new(settings.threshold_db().to_bits())),
                    settings,
                    status: MicStatus::Off,
                    level: Arc::new(AtomicU32::new(MIC_SILENCE_DB.to_bits())),
                    pending: false,
                });
                self.known.insert(
                    id.clone(),
                    DeviceInfo {
                        id: id.clone(),
                        name: MIC_ID.to_string(),
                        kind: DeviceKind::Microphone,
                        capabilities: Capabilities {
                            lights: false,
                            pressure: false,
                        },
                    },
                );
                // Off and silent unless the user turned it on.
                let game_sound = self.settings.get(&id).is_some_and(|s| s.game_sound);
                self.settings
                    .insert(id, DeviceSettings { enabled, game_sound });
            }
            None => {
                // Without a capture the device is gone; the close path emits the NoteOffs.
                if let Some(old) = &mut self.mic {
                    old.capture.stop();
                }
                self.mic = None;
                self.known.remove(&id);
            }
        }
    }

    /// Changes the detection sensitivity of a running capture without restarting it.
    pub fn set_microphone_sensitivity_db(&mut self, sensitivity_db: f32) {
        if let Some(mic) = &mut self.mic {
            mic.settings.sensitivity_db = sensitivity_db;
            mic.threshold
                .store(mic.settings.threshold_db().to_bits(), Ordering::Relaxed);
        }
    }

    pub fn microphone_status(&self) -> MicStatus {
        self.mic.as_ref().map_or(MicStatus::Off, |m| m.status.clone())
    }

    /// RMS of the latest audio frame in dBFS, for a level meter.
    pub fn microphone_level_db(&self) -> f32 {
        self.mic.as_ref().map_or(MIC_SILENCE_DB, |m| {
            f32::from_bits(m.level.load(Ordering::Relaxed))
        })
    }

    /// Names of the available audio inputs (empty when unavailable).
    pub fn microphone_inputs(&self) -> Vec<String> {
        self.mic
            .as_ref()
            .and_then(|m| m.capture.list_inputs().ok())
            .unwrap_or_default()
    }

    fn drain(&mut self, events: &mut Vec<DeviceEvent>) {
        while let Ok((id, raw)) = self.rx.try_recv() {
            let Some(port) = self.open.get_mut(&id) else {
                continue;
            };
            let mut rest: &[u8] = &raw;
            if port.sysex.is_some() || rest.first() == Some(&0xF0) {
                match feed_sysex(port, &id, rest, events) {
                    // A channel message aborted the partial SysEx: it is a live event.
                    Some(at) => rest = &rest[at..],
                    None => continue,
                }
            }
            if let Ok(LiveEvent::Midi { channel, message }) = LiveEvent::parse(rest) {
                let channel = channel.as_int();
                let message = match message {
                    MidiMessage::NoteOn { key, vel } if vel.as_int() == 0 => {
                        MidiMessage::NoteOff { key, vel }
                    }
                    m => m,
                };
                match message {
                    MidiMessage::NoteOn { key, .. } => {
                        if !port.held.contains(&(channel, key)) {
                            port.held.push((channel, key));
                        }
                    }
                    MidiMessage::NoteOff { key, .. } => {
                        port.held.retain(|h| *h != (channel, key));
                    }
                    _ => {}
                }
                events.push(DeviceEvent::Midi {
                    device: id,
                    channel,
                    message,
                });
            }
        }
    }

    /// Sends raw bytes (e.g. one SysEx message) to the output paired with device `id`.
    /// The output is opened on first use, matched by the same raw name + occurrence as the input.
    pub fn send(&mut self, id: &DeviceId, bytes: &[u8]) -> Result<(), String> {
        if !self.outputs.contains_key(id) {
            let (_, name, occurrence) = self
                .present
                .iter()
                .find(|(p, _, _)| p == id)
                .ok_or_else(|| format!("device '{id}' is not present"))?;
            let handle = self.backend.open_output(name, *occurrence)?;
            self.outputs.insert(id.clone(), handle);
        }
        let result = self
            .outputs
            .get_mut(id)
            .map(|o| o.send(bytes))
            .unwrap_or_else(|| Err("no output".into()));
        if result.is_err() {
            // Drop the handle so the next send re-opens (e.g. after a replug).
            self.outputs.remove(id);
        }
        result
    }

    pub fn devices(&self) -> Vec<(DeviceInfo, DeviceSettings, bool)> {
        let mut out: Vec<_> = self
            .present
            .iter()
            .map(|(id, _, _)| id.clone())
            .chain(
                self.settings
                    .keys()
                    .filter(|id| !self.present.iter().any(|(p, _, _)| p == *id))
                    // Stored microphone settings are hidden while there is no microphone.
                    .filter(|id| id.0 != MIC_ID || self.mic.is_some())
                    .cloned(),
            )
            .map(|id| {
                let info = self.known.get(&id).cloned().unwrap_or_else(|| {
                    let (kind, capabilities) = classify(&id.0);
                    DeviceInfo {
                        id: id.clone(),
                        name: id.0.clone(),
                        kind,
                        capabilities,
                    }
                });
                let s = self.settings.get(&id).copied().unwrap_or(DeviceSettings {
                    enabled: true,
                    game_sound: true,
                });
                let connected = self.open.contains_key(&id);
                (info, s, connected)
            })
            .collect();
        // present first (listing order), absent sorted by id for stability
        let n = self.present.len();
        out[n..].sort_by(|a, b| a.0.id.0.cmp(&b.0.id.0));
        out
    }

    pub fn settings(&self) -> &HashMap<DeviceId, DeviceSettings> {
        &self.settings
    }

    pub fn set_settings(&mut self, id: &DeviceId, s: DeviceSettings) {
        self.settings.insert(id.clone(), s);
    }
}

/// Feeds `raw` to the SysEx reassembler of `port`. Returns the offset of a channel
/// status byte that aborted a partial SysEx (to be parsed as a live event), else None.
fn feed_sysex(
    port: &mut OpenPort,
    id: &DeviceId,
    raw: &[u8],
    events: &mut Vec<DeviceEvent>,
) -> Option<usize> {
    for (i, &b) in raw.iter().enumerate() {
        match b {
            0xF0 => port.sysex = Some(vec![0xF0]),
            0xF7 => {
                if let Some(mut bytes) = port.sysex.take() {
                    bytes.push(0xF7);
                    events.push(DeviceEvent::SysEx {
                        device: id.clone(),
                        bytes,
                    });
                }
            }
            // Real-time bytes may interleave with SysEx; they carry no data here.
            0xF8..=0xFF => {}
            // Any other status byte aborts the message and starts a live event.
            0x80..=0xF6 => {
                port.sysex = None;
                return Some(i);
            }
            _ => {
                if let Some(buf) = &mut port.sysex {
                    buf.push(b);
                    if buf.len() > MAX_SYSEX {
                        port.sysex = None;
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Capabilities, DeviceKind, fake::FakeBackend};

    fn id(s: &str) -> DeviceId {
        DeviceId(s.into())
    }

    fn mgr(ports: &[&str]) -> (DeviceManager<FakeBackend>, FakeBackend) {
        let fake = FakeBackend::new(ports);
        (DeviceManager::new(fake.clone(), HashMap::new(), None), fake)
    }

    fn midi(device: &str, channel: u8, message: MidiMessage) -> DeviceEvent {
        DeviceEvent::Midi {
            device: id(device),
            channel,
            message,
        }
    }

    fn note(key: u8, vel: u8) -> (u7, u7) {
        (u7::new(key), u7::new(vel))
    }

    #[test]
    fn classify_lumi_case_insensitive() {
        let lumi = (
            DeviceKind::Lumi,
            Capabilities {
                lights: true,
                pressure: true,
            },
        );
        assert_eq!(classify("LUMI Keys BLOCK"), lumi);
        assert_eq!(classify("lumi keys"), lumi);
        assert_eq!(
            classify("Yamaha P-125"),
            (
                DeviceKind::Midi,
                Capabilities {
                    lights: false,
                    pressure: false
                }
            )
        );
    }

    #[test]
    fn default_settings_rules() {
        assert!(!default_settings("Midi Through Port-0", None).enabled);
        let y = default_settings("Yamaha", None);
        assert!(y.enabled && y.game_sound);
        assert!(default_settings("Midi Through Port-0", Some("Midi Through Port-0")).enabled);
    }

    #[test]
    fn connects_all_enabled_ports() {
        let (mut m, fake) = mgr(&["A", "B"]);
        let t0 = Instant::now();
        let ev = m.poll(t0);
        assert_eq!(ev.len(), 2);
        assert!(matches!(&ev[0], DeviceEvent::Connected(i) if i.id == id("A")));
        assert!(matches!(&ev[1], DeviceEvent::Connected(i) if i.id == id("B")));
        fake.send("B", &[0x90, 60, 100]);
        let (key, vel) = note(60, 100);
        assert_eq!(
            m.poll(t0),
            vec![midi("B", 0, MidiMessage::NoteOn { key, vel })]
        );
    }

    #[test]
    fn velocity_zero_is_note_off() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0x90, 60, 0]);
        let (key, vel) = note(60, 0);
        assert_eq!(
            m.poll(t0),
            vec![midi("A", 0, MidiMessage::NoteOff { key, vel })]
        );
    }

    #[test]
    fn sysex_passthrough() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        let bytes = vec![0xF0, 0x00, 0x21, 0x10, 0x77, 0x01, 0xF7];
        fake.send("A", &bytes);
        assert_eq!(
            m.poll(t0),
            vec![DeviceEvent::SysEx {
                device: id("A"),
                bytes
            }]
        );
    }

    #[test]
    fn duplicate_names_get_suffix() {
        let (mut m, _f) = mgr(&["USB MIDI", "USB MIDI"]);
        let ev = m.poll(Instant::now());
        assert!(matches!(&ev[0], DeviceEvent::Connected(i) if i.id == id("USB MIDI")));
        assert!(
            matches!(&ev[1], DeviceEvent::Connected(i) if i.id == id("USB MIDI #2")
            && i.name == "USB MIDI")
        );
    }

    #[test]
    fn duplicate_names_bind_distinct_physical_ports() {
        let (mut m, fake) = mgr(&["USB MIDI", "USB MIDI"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send_physical(1, &[0x90, 60, 100]);
        let (key, vel) = note(60, 100);
        assert_eq!(
            m.poll(t0),
            vec![midi("USB MIDI #2", 0, MidiMessage::NoteOn { key, vel })]
        );
        fake.send_physical(0, &[0x90, 61, 100]);
        let (key, vel) = note(61, 100);
        assert_eq!(
            m.poll(t0),
            vec![midi("USB MIDI", 0, MidiMessage::NoteOn { key, vel })]
        );
    }

    #[test]
    fn duplicate_group_restarts_when_size_changes() {
        let (mut m, fake) = mgr(&["X", "X"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send_physical(0, &[0x90, 60, 100]);
        fake.send_physical(1, &[0x90, 62, 100]);
        assert_eq!(m.poll(t0).len(), 2);
        fake.set_ports(&["X"]);
        let ev = m.poll(t0 + Duration::from_secs(1));
        let (k60, v0) = note(60, 0);
        let (k62, _) = note(62, 0);
        assert_eq!(ev.len(), 5);
        assert!(ev.contains(&midi("X", 0, MidiMessage::NoteOff { key: k60, vel: v0 })));
        assert!(ev.contains(&midi("X #2", 0, MidiMessage::NoteOff { key: k62, vel: v0 })));
        assert!(ev.contains(&DeviceEvent::Disconnected(id("X"))));
        assert!(ev.contains(&DeviceEvent::Disconnected(id("X #2"))));
        assert!(matches!(&ev[4], DeviceEvent::Connected(i) if i.id == id("X")));
        let connected: Vec<_> = m.devices().into_iter().filter(|d| d.2).collect();
        assert_eq!(connected.len(), 1);
        assert_eq!(connected[0].0.id, id("X"));
        fake.send_physical(0, &[0x90, 65, 100]);
        let (key, vel) = note(65, 100);
        assert_eq!(
            m.poll(t0 + Duration::from_secs(1)),
            vec![midi("X", 0, MidiMessage::NoteOn { key, vel })]
        );
    }

    #[test]
    fn alsa_suffix_is_stripped_from_ids() {
        assert_eq!(
            normalize_port_name("Yamaha P-125:Yamaha P-125 MIDI 1 20:0"),
            "Yamaha P-125:Yamaha P-125 MIDI 1"
        );
        assert_eq!(normalize_port_name("Plain Name"), "Plain Name");
        assert_eq!(normalize_port_name("Port 1"), "Port 1");
        assert_eq!(normalize_port_name("Foo 20:x"), "Foo 20:x");
        let a = "Yamaha P-125:Yamaha P-125 MIDI 1 20:0";
        let b = "Yamaha P-125:Yamaha P-125 MIDI 1 28:0";
        let (mut m, fake) = mgr(&[a]);
        let t0 = Instant::now();
        let ev = m.poll(t0);
        let want = id("Yamaha P-125:Yamaha P-125 MIDI 1");
        assert!(matches!(&ev[..], [DeviceEvent::Connected(i)] if i.id == want && i.name == want.0));
        // replug under a new client number: same id, reopened on the new raw name
        fake.set_ports(&[b]);
        let ev = m.poll(t0 + Duration::from_secs(1));
        assert!(
            matches!(&ev[..], [DeviceEvent::Disconnected(d), DeviceEvent::Connected(i)]
            if *d == want && i.id == want)
        );
        assert_eq!(
            fake.0.borrow().open_attempts.last().map(String::as_str),
            Some(b)
        );
    }

    #[test]
    fn legacy_input_matches_normalised() {
        assert!(
            default_settings(
                "Midi Through:Midi Through Port-0 14:0",
                Some("Midi Through:Midi Through Port-0 20:0")
            )
            .enabled
        );
        assert!(!default_settings("Midi Through:Midi Through Port-0 14:0", None).enabled);
        assert_eq!(classify("LUMI Keys 20:0").0, DeviceKind::Lumi);
    }

    #[test]
    fn list_failure_keeps_state() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        let ev = m.poll(t0);
        assert!(matches!(&ev[..], [DeviceEvent::Connected(i)] if i.id == id("A")));
        fake.0.borrow_mut().list_error = Some("boom".into());
        assert!(m.poll(t0 + Duration::from_secs(1)).is_empty());
        assert!(m.poll(t0 + Duration::from_secs(2)).is_empty());
        assert!(m.list_failing);
        fake.0.borrow_mut().list_error = None;
        assert!(m.poll(t0 + Duration::from_secs(3)).is_empty());
        assert!(!m.list_failing);
        assert!(m.devices()[0].2);
    }

    #[test]
    fn hotplug_connect_disconnect() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        assert_eq!(m.poll(t0).len(), 1);
        fake.set_ports(&["A", "C"]);
        assert!(m.poll(t0 + Duration::from_millis(500)).is_empty());
        let ev = m.poll(t0 + Duration::from_millis(1100));
        assert!(matches!(&ev[..], [DeviceEvent::Connected(i)] if i.id == id("C")));
        fake.set_ports(&["C"]);
        let ev = m.poll(t0 + Duration::from_millis(2200));
        assert_eq!(ev, vec![DeviceEvent::Disconnected(id("A"))]);
    }

    #[test]
    fn held_notes_released_on_disconnect() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0x90, 60, 100]);
        fake.send("A", &[0x90, 64, 100]);
        assert_eq!(m.poll(t0).len(), 2);
        fake.set_ports(&[]);
        let ev = m.poll(t0 + Duration::from_secs(1));
        let (k60, v0) = note(60, 0);
        let (k64, _) = note(64, 0);
        assert_eq!(
            ev,
            vec![
                midi("A", 0, MidiMessage::NoteOff { key: k60, vel: v0 }),
                midi("A", 0, MidiMessage::NoteOff { key: k64, vel: v0 }),
                DeviceEvent::Disconnected(id("A")),
            ]
        );
    }

    #[test]
    fn disable_closes_device() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0x90, 60, 100]);
        m.poll(t0);
        m.set_settings(
            &id("A"),
            DeviceSettings {
                enabled: false,
                game_sound: true,
            },
        );
        let ev = m.poll(t0 + Duration::from_millis(10));
        assert_eq!(ev.len(), 2);
        assert!(matches!(
            ev[0],
            DeviceEvent::Midi {
                message: MidiMessage::NoteOff { .. },
                ..
            }
        ));
        assert_eq!(ev[1], DeviceEvent::Disconnected(id("A")));
        let d = m.devices();
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].0.id, id("A"));
        assert!(!d[0].2);
    }

    #[test]
    fn open_failure_is_not_fatal() {
        let (mut m, fake) = mgr(&["Busy"]);
        fake.0.borrow_mut().fail_open.push("Busy".into());
        let t0 = Instant::now();
        assert!(m.poll(t0).is_empty());
        assert!(m.poll(t0 + Duration::from_secs(2)).is_empty());
        assert_eq!(fake.0.borrow().open_attempts.len(), 1);
        // port list changes -> retried
        fake.set_ports(&["Busy", "X"]);
        m.poll(t0 + Duration::from_secs(4));
        assert_eq!(fake.0.borrow().open_attempts.len(), 3); // Busy again + X
    }

    fn sysex_events(ev: &[DeviceEvent]) -> Vec<Vec<u8>> {
        ev.iter()
            .filter_map(|e| match e {
                DeviceEvent::SysEx { bytes, .. } => Some(bytes.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn send_reaches_paired_output() {
        let (mut m, fake) = mgr(&["Other", "LUMI Keys BLOCK"]);
        fake.set_outputs(&["Other", "LUMI Keys BLOCK"]);
        m.poll(Instant::now());
        m.send(&id("LUMI Keys BLOCK"), &[0xF0, 1, 0xF7]).unwrap();
        assert_eq!(
            *fake.0.borrow().sent.lock().unwrap(),
            vec![(1, vec![0xF0, 1, 0xF7])]
        );
    }

    #[test]
    fn send_pairs_by_normalised_name_on_alsa() {
        let (mut m, fake) = mgr(&["LUMI Keys BLOCK 20:0"]);
        fake.set_outputs(&["Midi Through 14:0", "LUMI Keys BLOCK 24:1"]);
        m.poll(Instant::now());
        m.send(&id("LUMI Keys BLOCK"), &[0xF0, 0xF7]).unwrap();
        assert_eq!(fake.0.borrow().sent.lock().unwrap()[0].0, 1);
    }

    #[test]
    fn send_without_output_errors() {
        let (mut m, fake) = mgr(&["LUMI Keys BLOCK"]);
        fake.set_outputs(&["Something else"]);
        m.poll(Instant::now());
        assert!(m.send(&id("LUMI Keys BLOCK"), &[0xF0, 0xF7]).is_err());
        assert!(m.send(&id("Nope"), &[0xF0, 0xF7]).is_err());
        assert!(fake.0.borrow().sent.lock().unwrap().is_empty());
    }

    #[test]
    fn sysex_split_across_callbacks() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0xF0, 0x00, 0x21]);
        assert!(sysex_events(&m.poll(t0)).is_empty());
        fake.send("A", &[0x10, 0x77, 0x00, 0xF7]);
        assert_eq!(
            sysex_events(&m.poll(t0)),
            vec![vec![0xF0, 0x00, 0x21, 0x10, 0x77, 0x00, 0xF7]]
        );
    }

    #[test]
    fn new_f0_discards_partial() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0xF0, 1, 2]);
        fake.send("A", &[0xF0, 9, 0xF7]);
        assert_eq!(sysex_events(&m.poll(t0)), vec![vec![0xF0, 9, 0xF7]]);
    }

    #[test]
    fn realtime_inside_split_sysex_keeps_reassembly() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0xF0, 1]);
        fake.send("A", &[0xF8]);
        fake.send("A", &[2, 0xF7]);
        assert_eq!(sysex_events(&m.poll(t0)), vec![vec![0xF0, 1, 2, 0xF7]]);
    }

    #[test]
    fn note_on_aborting_partial_sysex_is_delivered() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0xF0, 1, 2]);
        fake.send("A", &[0x90, 60, 100]);
        let ev = m.poll(t0);
        assert!(sysex_events(&ev).is_empty());
        let key = u7::new(60);
        let vel = u7::new(100);
        assert_eq!(ev, vec![midi("A", 0, MidiMessage::NoteOn { key, vel })]);
        // Reassembly continues cleanly afterwards.
        fake.send("A", &[0xF0, 5, 0xF7]);
        assert_eq!(sysex_events(&m.poll(t0)), vec![vec![0xF0, 5, 0xF7]]);
    }

    #[test]
    fn oversized_partial_sysex_is_dropped() {
        let (mut m, fake) = mgr(&["A"]);
        let t0 = Instant::now();
        m.poll(t0);
        fake.send("A", &[0xF0]);
        for _ in 0..70 {
            fake.send("A", &[0x11; 1024]);
        }
        fake.send("A", &[0xF7]);
        assert!(sysex_events(&m.poll(t0)).is_empty());
    }

    // ---- microphone ----

    use crate::mic::{AudioCapture, AudioSink, MicSettings, MicStatus};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct FakeCapture {
        sink: Arc<Mutex<Option<AudioSink>>>,
        fail: Option<String>,
        /// Fails in `poll_start` instead of `start`.
        fail_late: Option<String>,
        started: Arc<Mutex<Vec<Option<String>>>>,
        /// `poll_start` answers "still opening" this many times first.
        opening_polls: Arc<Mutex<usize>>,
    }

    impl AudioCapture for FakeCapture {
        fn start(&mut self, device: Option<&str>, sink: AudioSink) -> Result<(), String> {
            self.started.lock().unwrap().push(device.map(String::from));
            if let Some(e) = &self.fail {
                return Err(e.clone());
            }
            *self.sink.lock().unwrap() = Some(sink);
            Ok(())
        }
        fn poll_start(&mut self) -> Option<Result<(), String>> {
            let mut n = self.opening_polls.lock().unwrap();
            if *n > 0 {
                *n -= 1;
                return None;
            }
            Some(self.fail_late.clone().map_or(Ok(()), Err))
        }
        fn stop(&mut self) {
            *self.sink.lock().unwrap() = None;
        }
        fn list_inputs(&self) -> Result<Vec<String>, String> {
            Ok(vec!["Built-in".into(), "USB Mic".into()])
        }
    }

    impl FakeCapture {
        /// Replays `samples` through the sink in odd-sized chunks, like an audio callback.
        fn feed(&self, samples: &[f32], rate: u32) {
            let mut guard = self.sink.lock().unwrap();
            if let Some(sink) = guard.as_mut() {
                for chunk in samples.chunks(441) {
                    sink(chunk, rate);
                }
            }
        }
    }

    fn sine(hz: f32, secs: f32, rate: u32, amp: f32) -> Vec<f32> {
        (0..(secs * rate as f32) as usize)
            .map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin())
            .collect()
    }

    const MIC: &str = "Microphone";

    fn mic_mgr(cap: &FakeCapture, enabled: bool) -> DeviceManager<FakeBackend> {
        let (mut m, _) = mgr(&[]);
        m.set_microphone(Some(Box::new(cap.clone())), MicSettings::default(), enabled);
        m
    }

    fn keys(ev: &[DeviceEvent]) -> Vec<(u8, bool)> {
        ev.iter()
            .filter_map(|e| match e {
                DeviceEvent::Midi {
                    device,
                    channel: 0,
                    message,
                } if *device == id(MIC) => match message {
                    MidiMessage::NoteOn { key, .. } => Some((key.as_int(), true)),
                    MidiMessage::NoteOff { key, .. } => Some((key.as_int(), false)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn mic_emits_note_events() {
        let cap = FakeCapture::default();
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        let ev = m.poll(t0);
        assert!(
            matches!(&ev[..], [DeviceEvent::Connected(i)]
                if i.id == id(MIC) && i.kind == DeviceKind::Microphone)
        );
        assert_eq!(m.microphone_status(), MicStatus::Running);

        let mut audio = vec![0.0; 4410];
        audio.extend(sine(440.0, 0.5, 44100, 0.1));
        audio.extend(vec![0.0; 13230]);
        cap.feed(&audio, 44100);
        let ev = m.poll(t0);
        assert_eq!(keys(&ev), vec![(69, true), (69, false)], "{ev:?}");
        assert!(m.microphone_level_db() < -50.0, "ends in silence");
    }

    #[test]
    fn mic_level_follows_input() {
        let cap = FakeCapture::default();
        let mut m = mic_mgr(&cap, true);
        m.poll(Instant::now());
        cap.feed(&sine(440.0, 0.2, 44100, 0.1), 44100);
        let db = m.microphone_level_db();
        assert!((-30.0..-20.0).contains(&db), "{db}");
    }

    #[test]
    fn mic_disabled_emits_nothing() {
        let cap = FakeCapture::default();
        let mut m = mic_mgr(&cap, false);
        assert!(m.poll(Instant::now()).is_empty());
        assert_eq!(m.microphone_status(), MicStatus::Off);
        assert!(cap.started.lock().unwrap().is_empty());
        cap.feed(&sine(440.0, 0.5, 44100, 0.1), 44100);
        assert!(m.poll(Instant::now()).is_empty());
    }

    #[test]
    fn mic_start_failure_is_unavailable() {
        let cap = FakeCapture {
            fail: Some("permission denied".into()),
            ..Default::default()
        };
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        assert!(m.poll(t0).is_empty());
        assert_eq!(
            m.microphone_status(),
            MicStatus::Unavailable("permission denied".into())
        );
        // Not retried every poll.
        m.poll(t0 + Duration::from_millis(10));
        assert_eq!(cap.started.lock().unwrap().len(), 1);
        let mic = m.devices().into_iter().find(|d| d.0.id == id(MIC)).unwrap();
        assert!(!mic.2, "not connected");
    }

    #[test]
    fn mic_defaults_off_and_silent() {
        let cap = FakeCapture::default();
        let m = mic_mgr(&cap, false);
        let (info, settings, connected) =
            m.devices().into_iter().find(|d| d.0.id == id(MIC)).unwrap();
        assert_eq!(info.kind, DeviceKind::Microphone);
        assert_eq!(
            info.capabilities,
            Capabilities {
                lights: false,
                pressure: false
            }
        );
        assert!(!settings.enabled && !settings.game_sound);
        assert!(!connected);
        // Enabling keeps the sound default off.
        let mut m = m;
        m.set_microphone(Some(Box::new(cap.clone())), MicSettings::default(), true);
        assert!(!m.settings()[&id(MIC)].game_sound);
    }

    #[test]
    fn mic_disable_releases_held_notes() {
        let cap = FakeCapture::default();
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        m.poll(t0);
        let mut audio = vec![0.0; 4410];
        audio.extend(sine(440.0, 0.3, 44100, 0.1));
        cap.feed(&audio, 44100);
        assert_eq!(keys(&m.poll(t0)), vec![(69, true)]);
        m.set_settings(
            &id(MIC),
            DeviceSettings {
                enabled: false,
                game_sound: false,
            },
        );
        let ev = m.poll(t0 + Duration::from_millis(10));
        assert_eq!(keys(&ev), vec![(69, false)]);
        assert_eq!(ev.last(), Some(&DeviceEvent::Disconnected(id(MIC))));
        assert_eq!(m.microphone_status(), MicStatus::Off);
        assert!(cap.sink.lock().unwrap().is_none(), "capture stopped");
    }

    #[test]
    fn mic_uses_selected_input_and_lists_inputs() {
        let cap = FakeCapture::default();
        let (mut m, _) = mgr(&[]);
        let settings = MicSettings {
            input_device: Some("USB Mic".into()),
            ..Default::default()
        };
        m.set_microphone(Some(Box::new(cap.clone())), settings, true);
        m.poll(Instant::now());
        assert_eq!(*cap.started.lock().unwrap(), vec![Some("USB Mic".to_string())]);
        assert_eq!(m.microphone_inputs(), vec!["Built-in", "USB Mic"]);
    }

    #[test]
    fn mic_settings_change_restarts_capture() {
        let cap = FakeCapture::default();
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        m.poll(t0);
        let loud = MicSettings {
            sensitivity_db: 12.0,
            ..Default::default()
        };
        m.set_microphone(Some(Box::new(cap.clone())), loud, true);
        let ev = m.poll(t0 + Duration::from_millis(10));
        assert!(matches!(&ev[..], [DeviceEvent::Disconnected(_), DeviceEvent::Connected(_)]));
        assert_eq!(cap.started.lock().unwrap().len(), 2);
        assert_eq!(m.microphone_status(), MicStatus::Running);
    }

    #[test]
    fn mic_sensitivity_change_does_not_restart_and_applies_live() {
        let cap = FakeCapture::default();
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        m.poll(t0);
        // 0.01 amplitude is about -43 dBFS: above the default -48 dB threshold.
        let quiet_note = sine(440.0, 0.3, 44100, 0.01);
        m.set_microphone_sensitivity_db(12.0); // threshold -36 dB
        cap.feed(&quiet_note, 44100);
        assert!(keys(&m.poll(t0)).is_empty(), "too quiet at the raised threshold");
        cap.feed(&vec![0.0; 22050], 44100);
        assert!(keys(&m.poll(t0)).is_empty());
        m.set_microphone_sensitivity_db(-12.0);
        let mut audio = vec![0.0; 4410];
        audio.extend(quiet_note);
        cap.feed(&audio, 44100);
        assert_eq!(keys(&m.poll(t0)), vec![(69, true)]);
        assert_eq!(cap.started.lock().unwrap().len(), 1, "never restarted");
        assert_eq!(m.microphone_status(), MicStatus::Running);
    }

    #[test]
    fn mic_start_is_asynchronous() {
        let cap = FakeCapture::default();
        *cap.opening_polls.lock().unwrap() = 2;
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        assert!(m.poll(t0).is_empty());
        assert_eq!(m.microphone_status(), MicStatus::Starting);
        assert!(m.poll(t0).is_empty());
        assert_eq!(m.microphone_status(), MicStatus::Starting);
        let ev = m.poll(t0);
        assert!(matches!(&ev[..], [DeviceEvent::Connected(_)]));
        assert_eq!(m.microphone_status(), MicStatus::Running);
    }

    #[test]
    fn mic_async_start_failure_and_disable_while_starting() {
        let cap = FakeCapture {
            fail_late: Some("denied".into()),
            ..Default::default()
        };
        *cap.opening_polls.lock().unwrap() = 1;
        let mut m = mic_mgr(&cap, true);
        let t0 = Instant::now();
        m.poll(t0);
        assert_eq!(m.microphone_status(), MicStatus::Starting);
        m.poll(t0);
        assert_eq!(m.microphone_status(), MicStatus::Unavailable("denied".into()));

        let cap = FakeCapture::default();
        *cap.opening_polls.lock().unwrap() = 5;
        let mut m = mic_mgr(&cap, true);
        m.poll(t0);
        m.set_settings(
            &id(MIC),
            DeviceSettings { enabled: false, game_sound: false },
        );
        m.poll(t0);
        assert_eq!(m.microphone_status(), MicStatus::Off);
        assert!(cap.sink.lock().unwrap().is_none(), "pending capture stopped");
    }

    #[test]
    fn no_microphone_means_no_entry() {
        let (m, _) = mgr(&[]);
        assert_eq!(m.microphone_status(), MicStatus::Off);
        assert!(m.devices().is_empty());
        assert!(m.microphone_inputs().is_empty());
    }
}
