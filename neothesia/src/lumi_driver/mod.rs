//! LUMI key lights and automatic octave shifting: pure logic plus the app-side driver.

mod driver;
mod lights;
mod octave;
pub mod panic_hook;

pub use driver::{
    clamp_speed, excuse_out_of_range, notes_to_real_time, DriverSettings, LumiDriver, SongView,
};
pub use lights::{key_for_note, light_frame, LightInputs, OctaveModel, UpcomingNote};
pub use octave::OctavePlanner;
