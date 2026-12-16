//! ROLI LUMI Keys per-key LED control via the ROLI BLOCKS SysEx host protocol.
//!
//! Depends only on `std` and `log`. See `docs/hardware/lumi/PROTOCOL.md`.

pub mod codec;
pub mod factory;

pub use codec::*;
pub mod session;
#[cfg(any(test, feature = "sim"))]
pub mod sim;

pub use session::{LumiSession, SessionState, SessionStats};
