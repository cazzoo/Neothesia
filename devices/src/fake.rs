use crate::{DeviceId, OutputHandle, PortBackend, PortHandle, pick_output};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Mutex, mpsc::Sender},
};

type Sent = Arc<Mutex<Vec<(usize, Vec<u8>)>>>;
type Sinks = HashMap<(String, usize), (DeviceId, Sender<(DeviceId, Vec<u8>)>)>;

#[derive(Default)]
pub struct FakeState {
    pub ports: Vec<String>,
    pub list_error: Option<String>,
    pub fail_open: Vec<String>,
    pub open_attempts: Vec<String>,
    /// Keyed by (port name, occurrence index) of the physical port that was opened.
    pub outputs: Vec<String>,
    /// (output index, bytes) for every message sent.
    pub sent: Sent,
    pub sinks: Sinks,
}

#[derive(Clone, Default)]
pub struct FakeBackend(pub Rc<RefCell<FakeState>>);

impl FakeBackend {
    pub fn new(ports: &[&str]) -> Self {
        let b = Self::default();
        b.set_ports(ports);
        b
    }

    pub fn set_outputs(&self, outputs: &[&str]) {
        self.0.borrow_mut().outputs = outputs.iter().map(|s| s.to_string()).collect();
    }

    pub fn set_ports(&self, ports: &[&str]) {
        self.0.borrow_mut().ports = ports.iter().map(|s| s.to_string()).collect();
    }

    /// Inject a message on the `index`-th physical port of the current listing.
    /// It is delivered to whichever device the manager bound to that physical port.
    pub fn send_physical(&self, index: usize, bytes: &[u8]) {
        let st = self.0.borrow();
        let name = &st.ports[index];
        let occ = st.ports[..index].iter().filter(|p| *p == name).count();
        let (id, tx) = &st.sinks[&(name.clone(), occ)];
        tx.send((id.clone(), bytes.to_vec())).unwrap();
    }

    /// Inject a message on the physical port currently bound to device `id`.
    pub fn send(&self, id: &str, bytes: &[u8]) {
        let st = self.0.borrow();
        let (id, tx) = st.sinks.values().find(|(i, _)| i.0 == id).unwrap();
        tx.send((id.clone(), bytes.to_vec())).unwrap();
    }
}

struct FakeOutput(Sent, usize);
impl OutputHandle for FakeOutput {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap().push((self.1, bytes.to_vec()));
        Ok(())
    }
}

struct FakeHandle;
impl PortHandle for FakeHandle {}

impl PortBackend for FakeBackend {
    fn list_inputs(&mut self) -> Result<Vec<String>, String> {
        let st = self.0.borrow();
        match &st.list_error {
            Some(e) => Err(e.clone()),
            None => Ok(st.ports.clone()),
        }
    }

    fn open(
        &mut self,
        port_name: &str,
        occurrence: usize,
        id: DeviceId,
        sink: Sender<(DeviceId, Vec<u8>)>,
    ) -> Result<Box<dyn PortHandle>, String> {
        let mut st = self.0.borrow_mut();
        st.open_attempts.push(port_name.to_string());
        if st.fail_open.iter().any(|p| p == port_name) {
            return Err("busy".into());
        }
        let exists = st.ports.iter().filter(|p| *p == port_name).count() > occurrence;
        if !exists {
            return Err("port not found".into());
        }
        st.sinks
            .insert((port_name.to_string(), occurrence), (id, sink));
        Ok(Box::new(FakeHandle))
    }

    fn list_outputs(&mut self) -> Result<Vec<String>, String> {
        Ok(self.0.borrow().outputs.clone())
    }

    fn open_output(
        &mut self,
        port_name: &str,
        occurrence: usize,
    ) -> Result<Box<dyn OutputHandle>, String> {
        let index = pick_output(&self.0.borrow().outputs, port_name, occurrence)
            .ok_or_else(|| format!("no MIDI output matches '{port_name}'"))?;
        Ok(Box::new(FakeOutput(self.0.borrow().sent.clone(), index)))
    }
}
