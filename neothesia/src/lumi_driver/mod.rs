//! Pure logic for LUMI key lights and automatic octave shifting.
// Task 6 wires this module into the app and removes this allow.
#![allow(dead_code, unused_imports)]

mod lights;
mod octave;

pub use lights::{light_frame, key_for_note, LightInputs, OctaveModel, UpcomingNote};
pub use octave::OctavePlanner;
