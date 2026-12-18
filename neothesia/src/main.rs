#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#![allow(clippy::collapsible_match, clippy::single_match)]

mod device_routing;
mod mic_filter;
mod mic_calibration;
mod midi_input;
mod common;
mod context;
mod output_manager;
mod sound;
mod scene;
mod song;
mod song_library;
mod scoring_data;
mod utils;
mod lumi_probe;
mod lumi_driver;

mod frame_stats;
mod gfx;
mod nav;
mod virtual_resolution;
mod render;
mod scoring;
mod course;
mod coach;
mod community;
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

// The app (egui)
mod app;
use app::main as app_main;

// ============================================================================
// PLY RENDERING ENTRY POINT (DEFAULT)
// ============================================================================

fn main() {
    if std::env::args().any(|a| a == "--lumi-probe") {
        std::process::exit(lumi_probe::run_probe());
    }
    app_main();
}
