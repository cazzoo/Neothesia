use crate::virtual_resolution::{vh, vw};
use midi_file::{MidiNote, MidiTrack};
use neothesia_core::config;
use neothesia_core::waterfall::{NoteList, TrackChannelConfig};
use piano_layout::KeyboardLayout;
use std::rc::Rc;
use std::time::Duration;

use crate::render::ply::piano_keyboard::KeyboardTheme;

pub mod renderer_2d;

pub use renderer_2d::Waterfall2D;

/// Represents a note that should be rendered in the waterfall
#[derive(Clone, Debug)]
pub struct WaterfallNote {
    pub note: u8,
    pub start: f32,
    pub end: f32,
    pub velocity: u8,
    pub channel: u8,
    pub track_id: usize,
    pub track_color_id: usize,
}

impl From<&MidiNote> for WaterfallNote {
    fn from(n: &MidiNote) -> Self {
        Self {
            note: n.note,
            start: n.start.as_secs_f32(),
            end: n.end.as_secs_f32(),
            velocity: n.velocity,
            channel: n.channel,
            track_id: n.track_id,
            track_color_id: n.track_color_id,
        }
    }
}

/// Visual state of a note in the waterfall
#[derive(Clone, Debug)]
pub struct NoteVisual {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub color: (u8, u8, u8, u8),
    pub is_sharp: bool,
    pub progress: f32,
}

/// Configuration for waterfall rendering
#[derive(Clone, Debug)]
pub struct WaterfallConfig {
    pub animation_speed: f32,
    pub note_spacing: f32,
    pub colors: Vec<(u8, u8, u8)>,
}

impl Default for WaterfallConfig {
    fn default() -> Self {
        Self {
            animation_speed: 1.0,
            note_spacing: 2.0,
            colors: vec![(255, 80, 80), (80, 80, 255), (80, 255, 80), (255, 255, 80)],
        }
    }
}

/// Generic trait for waterfall rendering techniques
pub trait WaterfallRenderer {
    fn update(&mut self, time: f32, layout: &KeyboardLayout);
    fn render(&self);
    fn get_active_notes(&self) -> Vec<&WaterfallNote>;
    fn should_be_pressed(&self, note: u8) -> bool;
    fn get_pressed_keys(&self) -> Vec<u8>;
}

/// Main waterfall manager that coordinates rendering
pub struct Waterfall {
    notes: Vec<WaterfallNote>,
    config: WaterfallConfig,
    layout: KeyboardLayout,
    current_time: f32,
    renderer: Box<dyn WaterfallRenderer>,
}

impl Waterfall {
    pub fn new(notes: &[MidiNote], config: WaterfallConfig, layout: KeyboardLayout) -> Self {
        let waterfall_notes: Vec<WaterfallNote> = notes.iter().map(|n| n.into()).collect();
        let renderer = Box::new(Waterfall2D::new(&waterfall_notes, &config, &layout));

        Self {
            notes: waterfall_notes,
            config,
            layout,
            current_time: 0.0,
            renderer,
        }
    }

    pub fn update(&mut self, time: f32) {
        self.current_time = time;
        self.renderer.update(time, &self.layout);
    }

    pub fn render(&self) {
        self.renderer.render();
    }

    pub fn should_be_pressed(&self, note: u8) -> bool {
        self.renderer.should_be_pressed(note)
    }

    pub fn get_pressed_keys(&self) -> Vec<u8> {
        self.renderer.get_pressed_keys()
    }
}

pub struct PlyWaterfallRenderer {
    notes: NoteList,
    config: RenderConfig,
    layout: Option<KeyboardLayout>,
    current_time: f32,
    initialized: bool,
    /// Lessons: tracks drawn dimmed instead of the default channel-based dimming.
    dimmed_tracks: Option<Vec<usize>>,
}

impl PlyWaterfallRenderer {
    pub fn new() -> Self {
        Self {
            notes: NoteList::empty(),
            config: RenderConfig::default(),
            layout: None,
            current_time: 0.0,
            initialized: false,
            dimmed_tracks: None,
        }
    }

    pub fn set_dimmed_tracks(&mut self, tracks: Option<Vec<usize>>) {
        self.dimmed_tracks = tracks;
    }

    pub fn initialize(
        &mut self,
        tracks: &[MidiTrack],
        hidden_tracks: &[usize],
        track_channel_configs: &[TrackChannelConfig],
        config: &neothesia_core::config::Config,
        layout: &KeyboardLayout,
    ) {
        log::debug!(
            "[WATERFALL INIT] Initializing with {} tracks, range={:?}",
            tracks.len(),
            layout.range
        );

        self.notes = NoteList::new(tracks, hidden_tracks, track_channel_configs);

        log::debug!(
            "[WATERFALL INIT] Loaded {} notes after filtering",
            self.notes.len()
        );

        // Log first few notes for debugging
        for (i, note) in self.notes.inner().iter().take(5).enumerate() {
            log::debug!(
                "[WATERFALL INIT] Note {}: midi={}, start={:?}, duration={:?}, channel={}, track={}",
                i, note.note, note.start, note.duration, note.channel, note.track_id
            );
        }

        self.config = RenderConfig::from_neothesia_config(config, layout);
        self.layout = Some(layout.clone());
        self.initialized = true;

        log::debug!(
            "[WATERFALL INIT] Initialized with animation_speed={}",
            self.config.animation_speed
        );
    }

    pub fn update(&mut self, time: f32) {
        if !self.initialized {
            return;
        }
        self.current_time = time;
    }

    pub fn notes(&self) -> &NoteList {
        &self.notes
    }

    pub fn current_time(&self) -> f32 {
        self.current_time
    }

    pub fn animation_speed(&self) -> f32 {
        self.config.animation_speed
    }

    /// Change how fast the notes fall without rebuilding the waterfall.
    pub fn set_animation_speed(&mut self, speed: f32) {
        self.config.animation_speed = speed;
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub fn layout(&self) -> Option<&KeyboardLayout> {
        self.layout.as_ref()
    }

    /// Get notes that should be playing right now (current_time is between start and end)
    pub fn get_active_notes(&self) -> Vec<(u8, u8)> {
        self.get_active_notes_where(|_| true)
    }

    /// Like `get_active_notes`, limited to notes accepted by `keep`.
    pub fn get_active_notes_where(&self, keep: impl Fn(&MidiNote) -> bool) -> Vec<(u8, u8)> {
        self.active_where(keep)
            .map(|note| (note.note, note.velocity))
            .collect()
    }

    /// The notes due now as (pitch, start in microseconds), limited to notes accepted by `keep`.
    /// The start tells two back-to-back notes on one key apart.
    pub fn get_due_notes_where(&self, keep: impl Fn(&MidiNote) -> bool) -> Vec<(u8, u64)> {
        self.active_where(keep)
            .map(|note| (note.note, note.start.as_micros() as u64))
            .collect()
    }

    fn active_where<'a>(
        &'a self,
        keep: impl Fn(&MidiNote) -> bool + 'a,
    ) -> impl Iterator<Item = &'a MidiNote> + 'a {
        let current_time = self.current_time;
        let initialized = self.initialized;
        self.notes
            .inner()
            .iter()
            .filter(move |_| initialized)
            .filter(move |note| keep(note))
            .filter(move |note| {
                let start = note.start.as_secs_f32();
                let end = start + note.duration.as_secs_f32();
                current_time >= start && current_time < end
            })
    }

    /// Notes still sounding or starting before `until`, coloured like the waterfall bars
    /// (theme colour by pitch class, dimmed for the non-right-hand channel).
    pub fn lumi_notes(&self, from: f32, until: f32) -> Vec<crate::lumi_driver::UpcomingNote> {
        self.lumi_notes_where(from, until, |_| true)
    }

    /// Like `lumi_notes`, keeping only notes for which `keep` is true (a lesson's active hand).
    pub fn lumi_notes_where(
        &self,
        from: f32,
        until: f32,
        keep: impl Fn(&MidiNote) -> bool,
    ) -> Vec<crate::lumi_driver::UpcomingNote> {
        if !self.initialized || self.config.color_scheme.is_empty() {
            return Vec::new();
        }
        self.notes
            .inner()
            .iter()
            .filter(|n| n.channel != 9 && keep(n))
            .filter_map(|n| {
                let start = n.start.as_secs_f32();
                let end = start + n.duration.as_secs_f32();
                if end <= from || start >= until {
                    return None;
                }
                let c = &self.config.color_scheme
                    [(n.note % 12) as usize % self.config.color_scheme.len()];
                let k = if n.channel == 0 { 1.0 } else { 0.5 };
                let ch = |v: f32| (v * k).clamp(0.0, 255.0) as u8;
                Some(crate::lumi_driver::UpcomingNote {
                    note: n.note,
                    start,
                    end,
                    colour: [ch(c.r), ch(c.g), ch(c.b)],
                })
            })
            .collect()
    }

    /// Get notes that should be highlighted (about to be played within threshold)
    pub fn get_upcoming_notes(&self, threshold: f32) -> Vec<u8> {
        if !self.initialized {
            return Vec::new();
        }

        self.notes
            .inner()
            .iter()
            .filter(|note| {
                let start = note.start.as_secs_f32();
                let time_until = start - self.current_time;
                time_until > 0.0 && time_until <= threshold
            })
            .map(|note| note.note)
            .collect()
    }

    pub fn render_ply(&self, cx: f32, cy: f32, cw: f32, ch: f32) {
        if !self.initialized {
            return;
        }

        use crate::gfx::prelude::*;

        let layout = match &self.layout {
            Some(l) => l,
            None => return,
        };

        let keyboard_height = ch * 0.2;
        let keyboard_top = cy + ch - keyboard_height - 20.0;
        let keyboard_width = cw * 0.95;
        let keyboard_x = cx + (cw - keyboard_width) / 2.0;
        let pixels_per_second = self.config.animation_speed;
        let scale_x = keyboard_width / layout.width;

        let range_start = layout.range.start() as usize;

        for note in self.notes.inner().iter() {
            if layout.range.contains(note.note) && note.channel != 9 {
                let key = &layout.keys[note.note as usize - range_start];

                let color_idx = (note.note % 12) as usize % self.config.color_scheme.len();
                let ply_color = &self.config.color_scheme[color_idx];

                let note_start = note.start.as_secs_f32();
                let note_duration = note.duration.as_secs_f32();
                let time_until_start = note_start - self.current_time;
                let height = note_duration * pixels_per_second;
                let y = keyboard_top - (time_until_start * pixels_per_second) - height;

                let x = keyboard_x + key.x() * scale_x;
                let w = key.width() * scale_x - 1.0;

                let note_bottom = y + height;
                let clipped_bottom = note_bottom.min(keyboard_top);
                let clipped_height = (clipped_bottom - y).max(0.0);

                if clipped_height <= 0.0 || y > keyboard_top || y + clipped_height < cy {
                    continue;
                }

                let is_right_hand = match &self.dimmed_tracks {
                    Some(dimmed) => !dimmed.contains(&note.track_id),
                    None => note.channel == 0,
                };
                let brightness = if is_right_hand { 1.0 } else { 0.5 };
                let alpha: u8 = if is_right_hand { 255 } else { 180 };

                let r = ((ply_color.r / 255.0) * brightness * 255.0) as u8;
                let g = ((ply_color.g / 255.0) * brightness * 255.0) as u8;
                let b = ((ply_color.b / 255.0) * brightness * 255.0) as u8;

                let color = Color::from_rgba(r, g, b, alpha);

                let glow = Color::from_rgba(r, g, b, 40);
                draw_rectangle(x - 2.0, y - 2.0, w + 4.0, clipped_height + 4.0, glow);

                draw_rectangle(x, y, w, clipped_height.max(4.0), color);

                let highlight_height = (clipped_height * 0.15).min(8.0);
                let hr = ((r as f32) * 1.3).min(255.0) as u8;
                let hg = ((g as f32) * 1.3).min(255.0) as u8;
                let hb = ((b as f32) * 1.3).min(255.0) as u8;
                draw_rectangle(x, y, w, highlight_height, Color::from_rgba(hr, hg, hb, 160));
            }
        }
    }
    pub fn render_ply_fullscreen(&self) {
        use crate::gfx::prelude::*;
        let sw = vw();
        let sh = vh();
        self.render_ply(0.0, 0.0, sw, sh);
    }
}

struct RenderConfig {
    animation_speed: f32,
    color_scheme: Vec<Rgb255>,
    background_color: Rgb255,
}

impl RenderConfig {
    fn default() -> Self {
        Self {
            animation_speed: 1.0,
            color_scheme: vec![
                Rgb255::rgb(255.0, 0.0, 0.0),
                Rgb255::rgb(0.0, 0.0, 255.0),
                Rgb255::rgb(0.0, 255.0, 0.0),
                Rgb255::rgb(255.0, 255.0, 0.0),
            ],
            background_color: Rgb255::rgb(0.0, 0.0, 0.0),
        }
    }

    fn from_neothesia_config(
        config: &neothesia_core::config::Config,
        layout: &piano_layout::KeyboardLayout,
    ) -> Self {
        let theme_name = config.piano_theme_name();
        let theme = KeyboardTheme::get_theme(theme_name).unwrap_or_else(|| {
            log::warn!(
                "Unknown theme name '{}' for waterfall, falling back to Modern",
                theme_name
            );
            KeyboardTheme::modern()
        });
        let pressed_colors = theme.pressed_colors();

        Self {
            animation_speed: config.animation_speed(),
            color_scheme: pressed_colors
                .iter()
                .map(|(r, g, b)| Rgb255::u_rgba(*r, *g, *b, 255))
                .collect(),
            background_color: {
                let bg = config.background_color();
                Rgb255::u_rgba(bg.0, bg.1, bg.2, 255)
            },
        }
    }
}

/// A colour with 0–255 channels, as the keyboard themes store them.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgb255 {
    r: f32,
    g: f32,
    b: f32,
}

impl Rgb255 {
    const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b }
    }

    const fn u_rgba(r: u8, g: u8, b: u8, _a: u8) -> Self {
        Self::rgb(r as f32, g as f32, b as f32)
    }
}
