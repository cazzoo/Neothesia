use crate::DeviceId;
use midi_io::{MidiInputConnection, MidiInputManager};
use std::sync::mpsc::Sender;

/// Dropping the handle closes the port.
pub trait PortHandle: Send {}

pub trait PortBackend {
    fn list_inputs(&mut self) -> Vec<String>;
    /// Opens the `occurrence`-th (0-based) physical port called `port_name` in the current
    /// listing; raw MIDI byte messages go to `sink` tagged with `id`.
    fn open(
        &mut self,
        port_name: &str,
        occurrence: usize,
        id: DeviceId,
        sink: Sender<(DeviceId, Vec<u8>)>,
    ) -> Result<Box<dyn PortHandle>, String>;
}

/// Production backend on top of midir (via `midi-io`).
#[derive(Default)]
pub struct MidirBackend;

struct MidirHandle(#[allow(dead_code)] MidiInputConnection);

impl PortHandle for MidirHandle {}

impl PortBackend for MidirBackend {
    fn list_inputs(&mut self) -> Vec<String> {
        MidiInputManager::new()
            .map(|m| m.input_names())
            .unwrap_or_default()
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
}
