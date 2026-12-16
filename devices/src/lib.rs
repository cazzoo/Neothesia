mod backend;
pub mod mic;
mod manager;
mod types;

#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub use backend::{MidirBackend, OutputHandle, PortBackend, PortHandle, pick_output};
pub use manager::{DeviceManager, MIC_ID};
pub use types::*;
