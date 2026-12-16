//! Microphone input: a pure note detector and the audio capture that feeds it.

mod detector;

pub use detector::{
    DetectedNote, DetectorConfig, MonophonicDetector, NoteDetector, freq_to_midi, rms_db,
};
