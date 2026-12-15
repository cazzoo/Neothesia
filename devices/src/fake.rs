use crate::{DeviceId, PortBackend, PortHandle};
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::mpsc::Sender,
};

#[derive(Default)]
pub struct FakeState {
    pub ports: Vec<String>,
    pub fail_open: Vec<String>,
    pub open_attempts: Vec<String>,
    pub sinks: HashMap<DeviceId, Sender<(DeviceId, Vec<u8>)>>,
}

#[derive(Clone, Default)]
pub struct FakeBackend(pub Rc<RefCell<FakeState>>);

impl FakeBackend {
    pub fn new(ports: &[&str]) -> Self {
        let b = Self::default();
        b.set_ports(ports);
        b
    }

    pub fn set_ports(&self, ports: &[&str]) {
        self.0.borrow_mut().ports = ports.iter().map(|s| s.to_string()).collect();
    }

    pub fn send(&self, id: &str, bytes: &[u8]) {
        let id = DeviceId(id.to_string());
        let st = self.0.borrow();
        st.sinks[&id].send((id.clone(), bytes.to_vec())).unwrap();
    }
}

struct FakeHandle;
impl PortHandle for FakeHandle {}

impl PortBackend for FakeBackend {
    fn list_inputs(&mut self) -> Vec<String> {
        self.0.borrow().ports.clone()
    }

    fn open(
        &mut self,
        port_name: &str,
        id: DeviceId,
        sink: Sender<(DeviceId, Vec<u8>)>,
    ) -> Result<Box<dyn PortHandle>, String> {
        let mut st = self.0.borrow_mut();
        st.open_attempts.push(port_name.to_string());
        if st.fail_open.iter().any(|p| p == port_name) {
            return Err("busy".into());
        }
        st.sinks.insert(id, sink);
        Ok(Box::new(FakeHandle))
    }
}
