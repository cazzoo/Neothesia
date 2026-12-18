//! The play screen's controls: pure logic, layout, widgets and drawing.
//!
//! `PlyPlayingScene` keeps playback, scoring and MIDI; it hands this module a
//! [`HudView`] each frame and applies the [`HudAction`]s it returns.

pub mod layout;
pub mod logic;
pub mod widgets;
