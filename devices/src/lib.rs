mod backend;
mod manager;
mod types;

#[cfg(test)]
mod fake;

pub use backend::{MidirBackend, OutputHandle, PortBackend, PortHandle, pick_output};
pub use manager::DeviceManager;
pub use types::*;
