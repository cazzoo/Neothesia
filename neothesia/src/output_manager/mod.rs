pub mod midi_backend;
pub use midi_backend::{MidiBackend, MidiPortInfo};

#[cfg(feature = "synth")]
pub mod synth_backend;

#[cfg(feature = "synth")]
pub use synth_backend::SynthBackend;

use std::{
    fmt::{self, Display, Formatter},
    path::PathBuf,
    time::Instant,
};

use midi_file::midly::{num::u4, MidiMessage};

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum OutputDescriptor {
    #[cfg(feature = "synth")]
    Synth(Option<PathBuf>),
    MidiOut(MidiPortInfo),
    DummyOutput,
}

impl OutputDescriptor {
    pub fn is_dummy(&self) -> bool {
        matches!(self, Self::DummyOutput)
    }

    pub fn is_not_dummy(&self) -> bool {
        !self.is_dummy()
    }

    pub fn is_midi(&self) -> bool {
        matches!(self, OutputDescriptor::MidiOut(_))
    }

    pub fn is_synth(&self) -> bool {
        matches!(self, OutputDescriptor::Synth(_))
    }
}

impl Display for OutputDescriptor {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            #[cfg(feature = "synth")]
            OutputDescriptor::Synth(_) => write!(f, "Buildin Synth"),
            OutputDescriptor::MidiOut(info) => write!(f, "{info}"),
            OutputDescriptor::DummyOutput => write!(f, "No Output"),
        }
    }
}

#[derive(Clone)]
pub enum OutputConnection {
    Midi(midi_backend::MidiOutputConnection),
    #[cfg(feature = "synth")]
    Synth(synth_backend::SynthOutputConnection),
    DummyOutput,
}

impl OutputConnection {
    pub fn midi_event(&self, channel: u4, msg: MidiMessage) {
        // Remember what the game sounds so the microphone does not hear itself.
        crate::mic_filter::record_output(&msg);
        self.midi_event_untracked(channel, msg);
    }

    /// Like `midi_event`, without feedback-guard bookkeeping (for microphone notes).
    pub fn midi_event_untracked(&self, channel: u4, msg: MidiMessage) {
        match self {
            OutputConnection::Midi(b) => b.midi_event(channel, msg),
            #[cfg(feature = "synth")]
            OutputConnection::Synth(b) => b.midi_event(channel, msg),
            OutputConnection::DummyOutput => {}
        }
    }
    pub fn send_sysex(&self, message: &[u8]) {
        match self {
            OutputConnection::Midi(b) => b.send_sysex(message),
            _ => {}
        }
    }
    pub fn set_gain(&self, gain: f32) {
        match self {
            #[cfg(feature = "synth")]
            OutputConnection::Synth(b) => b.set_gain(gain),
            _ => {}
        }
    }
    #[cfg(feature = "synth")]
    fn synth(&self) -> Option<&synth_backend::SynthOutputConnection> {
        match self {
            OutputConnection::Synth(b) => Some(b),
            _ => None,
        }
    }
    pub fn stop_all(&self) {
        crate::mic_filter::clear_output();
        match self {
            OutputConnection::Midi(b) => b.stop_all(),
            #[cfg(feature = "synth")]
            OutputConnection::Synth(b) => b.stop_all(),
            OutputConnection::DummyOutput => {}
        }
    }
}

pub struct OutputManager {
    #[cfg(feature = "synth")]
    synth_backend: Option<SynthBackend>,
    midi_backend: Option<MidiBackend>,

    output_connection: (OutputDescriptor, OutputConnection),

    /// Dedicated MIDI output connection used exclusively for LUMI SysEx and LED control.
    /// Separate from the audio output so the user can keep the synth for sound
    /// while still driving the LUMI LEDs.
    lumi_connection: Option<midi_backend::MidiOutputConnection>,

    /// Dedicated MIDI output connection used exclusively for keyboard input.
    /// Separate from MIDI file playback so keyboard and file gains are independent.
    keyboard_connection: Option<OutputConnection>,

    /// Runtime gain multiplier applied on top of config audio_gain
    /// This is session-only (not persisted)
    runtime_gain: f32,

    #[cfg(feature = "synth")]
    sound: SoundState,
}

/// Bank loading state shown by the Piano sound page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BankStatus {
    /// Nothing requested: the bundled bank plays.
    Idle,
    Loading(PathBuf),
    Active(PathBuf),
    Failed(PathBuf, String),
}

#[cfg(feature = "synth")]
struct SoundState {
    default_loader: crate::sound::loader::BankLoader,
    bank_loader: crate::sound::loader::BankLoader,
    default_path: Option<PathBuf>,
    /// Wanted bank and preset (`None` path: the bundled bank).
    wanted: Option<(Option<PathBuf>, (u16, u16))>,
    /// Chosen bank currently loaded in the synths.
    loaded: Option<PathBuf>,
    tone: neothesia_core::config::ToneV1,
    status: BankStatus,
    preview: Option<PreviewRun>,
    /// Loads the highlighted bank for a preview (separate from the chosen bank's loader).
    preview_loader: crate::sound::loader::BankLoader,
    /// A preview waiting for its bank to load.
    preview_wait: Option<(PathBuf, (u16, u16))>,
}

#[cfg(feature = "synth")]
const PREVIEW_TAIL_SECS: f64 = 1.0;

#[cfg(feature = "synth")]
struct PreviewRun {
    start: Instant,
    events: Vec<crate::sound::engine::PreviewEvent>,
    next: usize,
}

#[cfg(feature = "synth")]
impl SoundState {
    fn new() -> Self {
        Self {
            default_loader: Default::default(),
            bank_loader: Default::default(),
            default_path: crate::utils::resources::default_sf2().filter(|p| p.exists()),
            wanted: None,
            loaded: None,
            tone: Default::default(),
            status: BankStatus::Idle,
            preview: None,
            preview_loader: Default::default(),
            preview_wait: None,
        }
    }
}

impl Default for OutputManager {
    fn default() -> Self {
        Self::new()
    }
}

impl OutputManager {
    pub fn new() -> Self {
        #[cfg(feature = "synth")]
        let synth_backend = match SynthBackend::new() {
            Ok(synth_backend) => Some(synth_backend),
            Err(err) => {
                log::error!("{err:?}");
                None
            }
        };

        let midi_backend = match MidiBackend::new() {
            Ok(midi_device_manager) => Some(midi_device_manager),
            Err(e) => {
                log::error!("{e}");
                None
            }
        };

        Self {
            #[cfg(feature = "synth")]
            synth_backend,
            midi_backend,

            output_connection: (OutputDescriptor::DummyOutput, OutputConnection::DummyOutput),
            lumi_connection: None,
            keyboard_connection: None,

            runtime_gain: 1.0,

            #[cfg(feature = "synth")]
            sound: SoundState::new(),
        }
    }

    pub fn outputs(&self) -> Vec<OutputDescriptor> {
        let mut outs = Vec::new();

        #[cfg(feature = "synth")]
        if let Some(synth) = &self.synth_backend {
            outs.append(&mut synth.get_outputs());
        }
        if let Some(midi) = &self.midi_backend {
            outs.append(&mut midi.get_outputs());
        }

        outs.push(OutputDescriptor::DummyOutput);

        outs
    }

    pub fn is_synth_output(&self) -> bool {
        self.output_connection.0.is_synth()
    }

    pub fn connect(&mut self, desc: OutputDescriptor) {
        if desc != self.output_connection.0 {
            match desc {
                #[cfg(feature = "synth")]
                OutputDescriptor::Synth(_) => {
                    if let Some(ref mut synth) = self.synth_backend {
                        log::info!("Creating dual synth connections");

                        self.output_connection = (
                            desc.clone(),
                            OutputConnection::Synth(synth.new_output_connection()),
                        );

                        self.keyboard_connection =
                            Some(OutputConnection::Synth(synth.new_output_connection()));

                        self.reload_sound();
                    }
                }
                OutputDescriptor::MidiOut(ref info) => {
                    let Some(conn) = MidiBackend::new_output_connection(info) else {
                        log::warn!("Failed to create MIDI output connection");
                        return;
                    };

                    log::info!("Creating dual MIDI connections");

                    self.output_connection = (desc, OutputConnection::Midi(conn.clone()));
                    self.keyboard_connection = Some(OutputConnection::Midi(conn));
                }
                OutputDescriptor::DummyOutput => {
                    log::info!("Creating dual dummy output connections");
                    self.output_connection = (desc, OutputConnection::DummyOutput);
                    self.keyboard_connection = Some(OutputConnection::DummyOutput);
                }
            }
        }
    }

    pub fn connection(&self) -> &OutputConnection {
        &self.output_connection.1
    }

    pub fn keyboard_connection(&self) -> &OutputConnection {
        self.keyboard_connection.as_ref().unwrap_or_else(|| {
            log::warn!("Keyboard connection not initialized, falling back to main connection");
            &self.output_connection.1
        })
    }

    /// Set the gain for the keyboard connection
    pub fn set_keyboard_gain(&self, gain: f32) {
        if let Some(conn) = &self.keyboard_connection {
            conn.set_gain(gain);
        }
    }

    /// Open a dedicated MIDI output connection to the LUMI device.
    /// Matches by port name (the LUMI appears with identical names on input and output).
    /// This is independent of the main audio output connection.
    /// Returns `true` if a LUMI connection was successfully established, `false` otherwise.
    pub fn connect_lumi_by_port_name(&mut self, port_name: &str) -> bool {
        log::info!(
            "Attempting to connect LUMI SysEx output for input port: '{}'",
            port_name
        );
        let Some(backend) = &self.midi_backend else {
            log::error!("No MIDI backend available!");
            return false;
        };
        let outputs = backend.get_outputs();

        log::debug!(
            "Available MIDI outputs: {}",
            outputs
                .iter()
                .map(|o| o.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );

        // Only connect to LUMI output if the selected INPUT is actually a LUMI device.
        // Must contain "LUMI" in port name (case-insensitive) to be considered LUMI hardware.
        let port_name_lower = port_name.to_lowercase();
        if !port_name_lower.contains("lumi") {
            log::info!(
                "Selected input '{}' is not a LUMI device, disconnecting LUMI connection",
                port_name
            );
            self.disconnect_lumi();
            return false;
        }

        // The LUMI port name on input and output might differ slightly; try exact match first,
        // then substring match (e.g. "LUMI Keys" appears in both directions).
        let found = outputs
            .iter()
            .find(|o| o.to_string() == port_name)
            .or_else(|| {
                log::debug!("No exact match, trying substring match for '{}'", port_name);
                outputs.iter().find(|o| {
                    let n = o.to_string().to_lowercase();
                    // Both input AND output must contain "lumi" for a valid match
                    let matches = n.contains("lumi");
                    if matches {
                        log::debug!("LUMI substring match: '{}' matches '{}'", n, port_name);
                    }
                    matches
                })
            });

        if let Some(OutputDescriptor::MidiOut(info)) = found {
            log::info!("Found LUMI output port: {}", info);
            match MidiBackend::new_output_connection(info) {
                Some(conn) => {
                    self.lumi_connection = Some(conn);
                    log::info!("LUMI SysEx output connected: {}", info);
                    return true;
                }
                None => {
                    log::error!("Failed to connect to LUMI SysEx output: {}", info);
                    return false;
                }
            }
        } else {
            log::warn!(
                "LUMI SysEx output not found for input port: '{}'",
                port_name
            );
            log::warn!(
                "Available outputs: {}",
                outputs
                    .iter()
                    .map(|o| o.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return false;
        }
    }

    pub fn disconnect_lumi(&mut self) {
        self.lumi_connection = None;
    }

    /// Check if a dedicated LUMI connection is active
    pub fn has_lumi_connection(&self) -> bool {
        self.lumi_connection.is_some()
    }

    /// Returns the connection to use for LUMI SysEx.
    /// Prefers the dedicated LUMI connection; falls back to the main output if it is a MIDI port.
    pub fn lumi_connection(&self) -> OutputConnection {
        if let Some(ref c) = self.lumi_connection {
            log::debug!("Using dedicated LUMI connection");
            return OutputConnection::Midi(c.clone());
        }
        // Fallback: main output if it happens to be MIDI
        log::warn!("No dedicated LUMI connection, falling back to main output");
        self.output_connection.1.clone()
    }

    #[cfg(feature = "synth")]
    fn synth_connections(&self) -> Vec<&synth_backend::SynthOutputConnection> {
        let mut conns = vec![self.output_connection.1.synth()];
        conns.push(self.keyboard_connection.as_ref().and_then(|c| c.synth()));
        conns.into_iter().flatten().collect()
    }

    /// New connections start empty: load the bundled bank, then the wanted one.
    #[cfg(feature = "synth")]
    fn reload_sound(&mut self) {
        self.sound.loaded = None;
        self.cancel_preview();
        match self.sound.default_path.clone() {
            Some(path) => self.sound.default_loader.request(path),
            None => log::warn!("No bundled sound bank found"),
        }
        let tone = self.sound.tone;
        self.apply_tone(&tone);
        if let Some((path, preset)) = self.sound.wanted.clone() {
            self.want_bank(path, preset);
        }
    }

    /// What should sound: the bank `path` (`None`: bundled) with `preset`, plus its tone.
    /// Parsing happens on a worker; the old bank keeps playing until the new one is ready.
    #[cfg(feature = "synth")]
    pub fn set_sound(
        &mut self,
        path: Option<PathBuf>,
        preset: (u16, u16),
        tone: &neothesia_core::config::ToneV1,
    ) {
        self.sound.tone = *tone;
        self.sound.wanted = Some((path.clone(), preset));
        self.apply_tone(tone);
        self.want_bank(path, preset);
    }

    /// Applies the saved bank selection and its tone (a missing file means the bundled bank).
    #[cfg(feature = "synth")]
    pub fn sync_from_config(&mut self, config: &neothesia_core::config::Config) {
        let sel = config.bank_selection();
        let (path, _missing) =
            neothesia_core::config::resolve_selection(sel, |p| p.exists(), None);
        let (preset, tone) = match (&path, sel) {
            (Some(p), Some(sel)) => ((sel.bank, sel.program), config.tone_for(p)),
            (None, Some(sel)) => ((0, 0), config.tone_for(&sel.path)),
            _ => ((0, 0), Default::default()),
        };
        self.set_sound(path, preset, &tone);
    }

    #[cfg(feature = "synth")]
    fn want_bank(&mut self, path: Option<PathBuf>, preset: (u16, u16)) {
        self.sound.wanted = Some((path.clone(), preset));
        if !matches!(self.output_connection.1, OutputConnection::Synth(_)) {
            return;
        }
        let path = path.filter(|p| Some(p) != self.sound.default_path.as_ref());
        match path {
            None => {
                // The bundled bank is the chosen one.
                self.sound.bank_loader.cancel();
                self.stop_synth_notes();
                for c in self.synth_connections() {
                    c.swap_bank(None, preset);
                }
                self.sound.loaded = None;
                self.sound.status = BankStatus::Idle;
            }
            Some(path) if self.sound.loaded.as_ref() == Some(&path) => {
                self.stop_synth_notes();
                if let Some(c) = self.output_connection.1.synth() {
                    c.select_preset(preset);
                }
                if let Some(c) = self.keyboard_connection.as_ref().and_then(|c| c.synth()) {
                    c.select_preset(preset);
                }
                self.sound.status = BankStatus::Active(path);
            }
            Some(path) => {
                self.sound.status = BankStatus::Loading(path.clone());
                self.sound.bank_loader.request(path);
            }
        }
    }

    #[cfg(feature = "synth")]
    fn stop_synth_notes(&mut self) {
        self.cancel_preview();
        for c in self.synth_connections() {
            c.stop_all();
        }
        crate::mic_filter::clear_output();
    }

    /// Sends a parsed bank to both connections (held notes are released first).
    #[cfg(feature = "synth")]
    pub fn apply_bank(&mut self, bank: crate::sound::loader::LoadedBank, preset: (u16, u16)) {
        self.stop_synth_notes();
        let crate::sound::loader::LoadedBank { path, song, keyboard } = bank;
        if let Some(c) = self.output_connection.1.synth() {
            c.swap_bank(Some(song), preset);
        }
        if let Some(c) = self.keyboard_connection.as_ref().and_then(|c| c.synth()) {
            c.swap_bank(Some(keyboard), preset);
        }
        self.sound.loaded = Some(path.clone());
        self.sound.status = BankStatus::Active(path);
    }

    /// Room, tuning and volume go to every channel of both connections.
    #[cfg(feature = "synth")]
    pub fn apply_tone(&mut self, tone: &neothesia_core::config::ToneV1) {
        use crate::sound::tone::{reverb_for, trim_gain, tuning_table};
        self.sound.tone = *tone;
        for c in self.synth_connections() {
            c.set_tone(
                reverb_for(tone.room),
                tuning_table(tone.a4_hz),
                trim_gain(tone.trim_db),
            );
        }
    }

    #[cfg(feature = "synth")]
    pub fn bank_status(&self) -> &BankStatus {
        &self.sound.status
    }

    /// Plays the preview phrase of `preset` from the bank at `path` on channel 15.
    /// The saved selection does not change. A bank that is not the active one is loaded
    /// in the background and added to the synth for the preview only.
    #[cfg(feature = "synth")]
    pub fn preview(&mut self, path: PathBuf, preset: (u16, u16)) {
        if self.keyboard_connection.as_ref().and_then(|c| c.synth()).is_none() {
            return;
        }
        self.cancel_preview();
        let active = self.sound.loaded.clone().or_else(|| self.sound.default_path.clone());
        match crate::sound::engine::preview_target(&path, preset, active.as_deref()) {
            crate::sound::engine::PreviewTarget::Active(preset) => {
                if let Some(c) = self.keyboard_connection.as_ref().and_then(|c| c.synth()) {
                    c.start_preview(None, preset);
                }
                self.begin_preview_run();
            }
            crate::sound::engine::PreviewTarget::Load(path, preset) => {
                self.sound.preview_wait = Some((path.clone(), preset));
                self.sound.preview_loader.request(path);
            }
        }
    }

    #[cfg(feature = "synth")]
    fn begin_preview_run(&mut self) {
        self.sound.preview = Some(PreviewRun {
            start: Instant::now(),
            events: crate::sound::engine::preview_schedule(),
            next: 0,
        });
    }

    #[cfg(feature = "synth")]
    pub fn is_previewing(&self) -> bool {
        self.sound.preview.is_some() || self.sound.preview_wait.is_some()
    }

    /// A key played by the user (mouse or on-screen): applies the bank's Touch and ends
    /// any running preview, like a key from a MIDI device.
    pub fn play_player_note(
        &mut self,
        touch: neothesia_core::config::TouchV1,
        channel: u8,
        message: MidiMessage,
    ) {
        #[cfg(feature = "synth")]
        if matches!(message, MidiMessage::NoteOn { .. }) {
            self.cancel_preview();
        }
        let message = crate::device_routing::touch_adjusted(touch, message);
        self.connection().midi_event(channel.into(), message);
    }

    pub fn stop_preview(&self) {
        #[cfg(feature = "synth")]
        if self.sound.preview.is_some()
            && let Some(c) = self.keyboard_connection.as_ref()
        {
            c.midi_event_untracked(
                crate::sound::router::PREVIEW_CHANNEL.into(),
                MidiMessage::Controller {
                    controller: 123.into(),
                    value: 0.into(),
                },
            );
        }
    }

    /// Ends the preview run (call after `stop_preview`, or when a key is played).
    #[cfg(feature = "synth")]
    pub fn cancel_preview(&mut self) {
        self.stop_preview();
        self.sound.preview_wait = None;
        self.sound.preview_loader.cancel();
        if self.sound.preview.take().is_some() {
            self.end_synth_preview();
        }
    }

    /// Drops the temporary preview bank and restores channel 15.
    #[cfg(feature = "synth")]
    fn end_synth_preview(&self) {
        if let Some(c) = self.keyboard_connection.as_ref().and_then(|c| c.synth()) {
            c.end_preview();
        }
    }

    /// Drives background loads and the preview schedule; call once per frame.
    pub fn update(&mut self) {
        #[cfg(feature = "synth")]
        {
            self.poll_loads();
            self.tick_preview(Instant::now());
        }
    }

    #[cfg(feature = "synth")]
    fn poll_loads(&mut self) {
        if let Some((path, result)) = self.sound.default_loader.poll() {
            match result {
                Ok(bank) => {
                    if let Some(c) = self.output_connection.1.synth() {
                        c.set_default_bank(bank.song);
                    }
                    if let Some(c) = self.keyboard_connection.as_ref().and_then(|c| c.synth()) {
                        c.set_default_bank(bank.keyboard);
                    }
                }
                Err(e) => log::error!("Could not load {path:?}: {e}"),
            }
        }
        if let Some((path, result)) = self.sound.preview_loader.poll() {
            match (result, self.sound.preview_wait.take()) {
                (Ok(bank), Some((want, preset))) if want == path => {
                    if let Some(c) = self.keyboard_connection.as_ref().and_then(|c| c.synth()) {
                        c.start_preview(Some(bank.keyboard), preset);
                    }
                    self.begin_preview_run();
                }
                (Err(e), Some((want, _))) if want == path => {
                    log::error!("Could not load {path:?} for preview: {e}");
                }
                (_, other) => self.sound.preview_wait = other,
            }
        }
        if let Some((path, result)) = self.sound.bank_loader.poll() {
            let preset = match &self.sound.wanted {
                Some((Some(p), preset)) if *p == path => Some(*preset),
                _ => None,
            };
            match (result, preset) {
                (Ok(bank), Some(preset)) => self.apply_bank(bank, preset),
                (Err(e), _) => {
                    log::error!("Could not load {path:?}: {e}");
                    self.sound.status = BankStatus::Failed(path, e);
                }
                _ => {}
            }
        }
    }

    #[cfg(feature = "synth")]
    fn tick_preview(&mut self, now: Instant) {
        let Some(run) = self.sound.preview.as_mut() else {
            return;
        };
        let elapsed = now.duration_since(run.start).as_secs_f64();
        let mut due = Vec::new();
        while let Some(ev) = run.events.get(run.next) {
            if ev.at_secs > elapsed {
                break;
            }
            due.push(*ev);
            run.next += 1;
        }
        // Let the last notes ring out before the temporary bank goes away.
        let tail = run.events.last().map_or(0.0, |e| e.at_secs) + PREVIEW_TAIL_SECS;
        let done = run.next >= run.events.len() && elapsed >= tail;
        if let Some(conn) = self.keyboard_connection.as_ref() {
            for ev in due {
                let msg = if ev.vel == 0 {
                    MidiMessage::NoteOff { key: ev.key.into(), vel: 0.into() }
                } else {
                    MidiMessage::NoteOn { key: ev.key.into(), vel: ev.vel.into() }
                };
                conn.midi_event_untracked(ev.channel.into(), msg);
            }
        }
        if done {
            self.sound.preview = None;
            self.end_synth_preview();
        }
    }

    pub fn set_runtime_gain(&mut self, gain: f32) {
        self.runtime_gain = gain.clamp(0.0, 2.0);
    }

    pub fn runtime_gain(&self) -> f32 {
        self.runtime_gain
    }
}
