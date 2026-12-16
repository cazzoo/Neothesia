use std::{error::Error, fmt};

/// An error that can occur during initialization (i.e., while
/// creating a `MidiInput` or `MidiOutput` object).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InitError;

impl Error for InitError {}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        "MIDI support could not be initialized".fmt(f)
    }
}

impl From<midir::InitError> for InitError {
    fn from(_: midir::InitError) -> Self {
        Self
    }
}

pub struct MidiOutputManager {
    output: midir::MidiOutput,
}

impl MidiOutputManager {
    pub fn new() -> Result<Self, InitError> {
        let output = midir::MidiOutput::new("MidiIo-out-manager")?;

        Ok(Self { output })
    }

    pub fn outputs(&self) -> Vec<MidiOutputPort> {
        self.output
            .ports()
            .iter()
            .filter_map(|p| self.output.port_name(p).ok())
            .map(MidiOutputPort)
            .collect()
    }

    pub fn connect_output(port: MidiOutputPort) -> Option<MidiOutputConnection> {
        let output = midir::MidiOutput::new("MidiIo-out").unwrap();

        let port = output.ports().into_iter().find(|info| {
            output
                .port_name(info)
                .ok()
                .map(|name| name == port.0)
                .unwrap_or(false)
        });

        port.and_then(move |port| output.connect(&port, "MidiIo-in-conn").ok())
            .map(MidiOutputConnection)
    }
}

pub struct MidiInputManager {
    input: midir::MidiInput,
}

impl MidiInputManager {
    pub fn new() -> Result<Self, InitError> {
        let input = midir::MidiInput::new("MidiIo-in-manager")?;

        Ok(Self { input })
    }

    pub fn inputs(&self) -> Vec<MidiInputPort> {
        self.input
            .ports()
            .iter()
            .filter_map(|p| self.input.port_name(p).ok())
            .map(MidiInputPort)
            .collect()
    }

    pub fn connect_input<F>(port: MidiInputPort, mut callback: F) -> Option<MidiInputConnection>
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        let input = midir::MidiInput::new("MidiIo-in").unwrap();

        let port = input.ports().into_iter().find(|info| {
            input
                .port_name(info)
                .ok()
                .map(|name| name == port.0)
                .unwrap_or(false)
        });

        port.and_then(move |port| {
            input
                .connect(
                    &port,
                    "MidiIo-in-conn",
                    move |_, data, _| {
                        callback(data);
                        //
                    },
                    (),
                )
                .inspect_err(|err| log::error!("MIDI-in connection fail: {err}"))
                .ok()
        })
        .map(MidiInputConnection)
    }
}

/// Raw-bytes input helpers (SysEx enabled, errors reported). Existing API above is unchanged.
impl MidiInputManager {
    /// Names of all currently visible input ports.
    pub fn input_names(&self) -> Vec<String> {
        self.inputs().into_iter().map(|p| p.0).collect()
    }

    /// Connect to the `occurrence`-th (0-based) port called `name` in the current listing;
    /// all messages (including SysEx) go to `callback`.
    pub fn connect_input_raw<F>(
        name: &str,
        occurrence: usize,
        mut callback: F,
    ) -> Result<MidiInputConnection, String>
    where
        F: FnMut(&[u8]) + Send + 'static,
    {
        let mut input = midir::MidiInput::new("MidiIo-in").map_err(|e| e.to_string())?;
        input.ignore(midir::Ignore::None);
        let port = input
            .ports()
            .into_iter()
            .filter(|info| input.port_name(info).ok().as_deref() == Some(name))
            .nth(occurrence)
            .ok_or_else(|| format!("port not found: {name} (#{occurrence})"))?;
        input
            .connect(
                &port,
                "MidiIo-in-conn",
                move |_, data, _| callback(data),
                (),
            )
            .map(MidiInputConnection)
            .map_err(|e| e.to_string())
    }
}

/// Raw output helpers addressed by position in the current listing.
impl MidiOutputManager {
    /// Names of all currently visible output ports, in listing order.
    pub fn output_names(&self) -> Vec<String> {
        self.output
            .ports()
            .iter()
            .map(|p| self.output.port_name(p).unwrap_or_default())
            .collect()
    }

    /// Connects to the `index`-th output port of a fresh listing.
    pub fn connect_output_index(index: usize) -> Result<MidiOutputConnection, String> {
        let output = midir::MidiOutput::new("MidiIo-out").map_err(|e| e.to_string())?;
        let port = output
            .ports()
            .into_iter()
            .nth(index)
            .ok_or_else(|| format!("output port #{index} not found"))?;
        output
            .connect(&port, "MidiIo-out-conn")
            .map(MidiOutputConnection)
            .map_err(|e| e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MidiOutputPort(String);

impl std::fmt::Display for MidiOutputPort {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MidiInputPort(String);

impl std::fmt::Display for MidiInputPort {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[allow(unused)]
pub struct MidiInputConnection(midir::MidiInputConnection<()>);
pub struct MidiOutputConnection(midir::MidiOutputConnection);

impl MidiOutputConnection {
    /// Send a message to the port that this output connection is connected to.
    /// The message must be a valid MIDI message (see https://www.midi.org/specifications-old/item/table-1-summary-of-midi-message).
    pub fn send(&mut self, message: &[u8]) -> Result<(), SendError> {
        self.0.send(message)?;
        Ok(())
    }
}

/// An error that can occur when sending MIDI messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendError {
    InvalidData(&'static str),
    Other(&'static str),
}

impl Error for SendError {}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match *self {
            SendError::InvalidData(msg) | SendError::Other(msg) => msg.fmt(f),
        }
    }
}

impl From<midir::SendError> for SendError {
    fn from(err: midir::SendError) -> Self {
        match err {
            midir::SendError::InvalidData(e) => Self::InvalidData(e),
            midir::SendError::Other(e) => Self::Other(e),
        }
    }
}
