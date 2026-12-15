mod backend;
mod manager;
mod types;

#[cfg(test)]
mod fake;

pub use backend::{MidirBackend, PortBackend, PortHandle};
pub use manager::DeviceManager;
pub use types::*;
