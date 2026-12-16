use crate::DeviceId;
use crate::normalize_port_name;
use midi_io::{MidiInputConnection, MidiInputManager, MidiOutputConnection, MidiOutputManager};
use std::sync::mpsc::Sender;

/// Dropping the handle closes the port.
pub trait PortHandle: Send {}

/// An open MIDI output; dropping it closes the port.
pub trait OutputHandle: Send {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
}

/// Index of the output matching an input called `name` (`occurrence`-th among identical raw
/// names). The raw name wins; if no output has it, the normalised name (ALSA `client:port`
/// suffix stripped) is compared instead.
pub fn pick_output(outputs: &[String], name: &str, occurrence: usize) -> Option<usize> {
    let nth = |pred: &dyn Fn(&String) -> bool| {
        outputs
            .iter()
            .enumerate()
            .filter(|(_, o)| pred(o))
            .map(|(i, _)| i)
            .nth(occurrence)
    };
    let base = normalize_port_name(name);
    nth(&|o| o == name).or_else(|| nth(&|o| normalize_port_name(o) == base))
}

pub trait PortBackend {
    /// Err means the listing is unavailable (not that no devices exist).
    fn list_inputs(&mut self) -> Result<Vec<String>, String>;
    /// Opens the `occurrence`-th (0-based) physical port called `port_name` in the current
    /// listing; raw MIDI byte messages go to `sink` tagged with `id`.
    fn open(
        &mut self,
        port_name: &str,
        occurrence: usize,
        id: DeviceId,
        sink: Sender<(DeviceId, Vec<u8>)>,
    ) -> Result<Box<dyn PortHandle>, String>;
    /// Names of the visible output ports (diagnostics only).
    fn list_outputs(&mut self) -> Result<Vec<String>, String>;
    /// Opens the output paired with the input `port_name` (see [`pick_output`]).
    fn open_output(
        &mut self,
        port_name: &str,
        occurrence: usize,
    ) -> Result<Box<dyn OutputHandle>, String>;
}

/// Production backend on top of midir (via `midi-io`).
#[derive(Default)]
pub struct MidirBackend {
    client: Option<MidiInputManager>,
}

struct MidirHandle(#[allow(dead_code)] MidiInputConnection);

impl PortHandle for MidirHandle {}

struct MidirOutput(MidiOutputConnection);

impl OutputHandle for MidirOutput {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.send(bytes).map_err(|e| e.to_string())
    }
}

impl PortBackend for MidirBackend {
    fn list_inputs(&mut self) -> Result<Vec<String>, String> {
        if self.client.is_none() {
            self.client = Some(MidiInputManager::new().map_err(|e| e.to_string())?);
        }
        Ok(self
            .client
            .as_ref()
            .map(|m| m.input_names())
            .unwrap_or_default())
    }

    fn open(
        &mut self,
        port_name: &str,
        occurrence: usize,
        id: DeviceId,
        sink: Sender<(DeviceId, Vec<u8>)>,
    ) -> Result<Box<dyn PortHandle>, String> {
        let conn = MidiInputManager::connect_input_raw(port_name, occurrence, move |data| {
            let _ = sink.send((id.clone(), data.to_vec()));
        })?;
        Ok(Box::new(MidirHandle(conn)))
    }

    fn list_outputs(&mut self) -> Result<Vec<String>, String> {
        Ok(MidiOutputManager::new()
            .map_err(|e| e.to_string())?
            .output_names())
    }

    fn open_output(
        &mut self,
        port_name: &str,
        occurrence: usize,
    ) -> Result<Box<dyn OutputHandle>, String> {
        let names = MidiOutputManager::new()
            .map_err(|e| e.to_string())?
            .output_names();
        let index = pick_output(&names, port_name, occurrence)
            .ok_or_else(|| format!("no MIDI output matches '{port_name}'"))?;
        let conn = MidiOutputManager::connect_output_index(index)?;
        Ok(Box::new(MidirOutput(conn)))
    }
}
