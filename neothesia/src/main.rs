#![allow(clippy::collapsible_match, clippy::single_match)]

mod device_routing;
mod mic_filter;
mod mic_calibration;
mod midi_input_macroquad;
mod common;
mod context_macroquad;
mod output_manager;
mod sound;
mod scene;
mod song;
mod song_library;
mod scoring_data;
mod utils;
mod lumi_probe;
mod lumi_driver;

mod virtual_resolution;
mod render;
mod scoring;
mod achievements;
mod challenges;
mod course;
mod coach;
mod progress;
mod effects;
mod settings;
mod ui;

pub use common::NeothesiaEvent;
pub use common::PlayMode;
pub use common::SessionConfig;
pub use common::HandSelection;
pub use common::DifficultyLevel;
pub use song::Song;

// PLY Rendering (Macroquad) - DEFAULT
mod main_macroquad;
use main_macroquad::main as ply_main;

// ============================================================================
// PLY RENDERING ENTRY POINT (DEFAULT)
// ============================================================================

fn main() {
    if std::env::args().any(|a| a == "--lumi-probe") {
        std::process::exit(lumi_probe::run_probe());
    }
    ply_main();
}
