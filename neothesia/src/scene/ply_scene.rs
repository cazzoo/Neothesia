//! Scene implementations: playing, Free Play and the score screen.
//!
//! This module provides PLY rendering implementations of all scenes,
//! adapted from the WGPU versions to work with Context.

use crate::{
    context::Context,
    effects::{EffectsManager, ScreenFlash, ScreenShake},
    scoring::{LiveScoreTracker, StreakMilestone, TimingQuality},
    settings::SettingsPage,
    song::Song,
    song_library::SongRepository,
    NeothesiaEvent,
};
use std::time::Duration;

use crate::render::ply::PianoKeyboardRenderer;
use crate::scene::play_hud::logic::{self, Modal};
use crate::scene::play_hud::{Hud, HudAction, HudView};
use crate::ui::components::{Header, NavItem};
use crate::virtual_resolution::{vh, vmouse, vw};
use crate::gfx::prelude::*;
use neothesia_core::config::Config;
use neothesia_core::design::{colors, spacing};
use piano_layout::KeyboardLayout;

const SIDEBAR_WIDTH: f32 = 256.0;
/// PLY-specific scene trait
pub trait PlyScene {
    /// Update the scene logic
    fn update(&mut self, ctx: &mut Context, delta: Duration) -> Option<NeothesiaEvent>;

    /// Render the scene (see `crate::gfx`).
    fn render(&mut self, ctx: &mut Context);

    /// Handle MIDI input events (for visual feedback on virtual piano)
    fn handle_midi_event(&mut self, _channel: u8, _message: &midi_file::midly::MidiMessage) {
        log::debug!("[SCENE-MIDI] Default (no-op) handler called - scene has no MIDI override");
    }

    /// Like `handle_midi_event`, with a time offset (seconds, usually <= 0) to add to the
    /// hit's timestamp. Scenes that do not score hits ignore the offset.
    fn handle_midi_event_at(
        &mut self,
        channel: u8,
        message: &midi_file::midly::MidiMessage,
        _time_offset_secs: f64,
    ) {
        self.handle_midi_event(channel, message);
    }

    /// Called when the background library scan has finished
    fn on_library_updated(&mut self, _ctx: &mut Context) {}

    /// The page this scene shows, for Back; `None` for screens that are not pages
    /// (playing, score, lesson cards, mic calibration).
    fn route(&self) -> Option<crate::nav::Route> {
        None
    }

    /// Short type name, for frame-time logs.
    fn debug_name(&self) -> &'static str {
        let full = std::any::type_name::<Self>();
        full.rsplit("::").next().unwrap_or(full)
    }
}

/// Top bar button
struct TopBarButton {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl TopBarButton {
    fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn is_hovered(&self, mx: f32, my: f32) -> bool {
        mx >= self.x && mx <= self.x + self.w && my >= self.y && my <= self.y + self.h
    }

    fn render(&self, mx: f32, my: f32, mouse_down: bool) {
        let hovered = self.is_hovered(mx, my);
        let color = if hovered && mouse_down {
            Color::from_rgba(97, 97, 97, 255)
        } else if hovered {
            Color::from_rgba(87, 87, 87, 255)
        } else {
            Color::from_rgba(67, 67, 67, 255)
        };
        draw_rectangle(self.x, self.y, self.w, self.h, color);
    }
}

/// PLY Playing Scene — full top bar with playback controls
/// How long a LUMI key flashes after a press, in real seconds.
const LUMI_FLASH_SECS: f32 = 0.15;

pub struct PlyPlayingScene {
    song: Song,
    paused: bool,
    piano_keyboard: PianoKeyboardRenderer,
    mouse_was_pressed: bool,
    waterfall: Option<crate::render::ply::waterfall::PlyWaterfallRenderer>,
    playback_time: f32,

    // Top bar state
    speed_multiplier: f32,
    runtime_gain: f32,
    looper_active: bool,
    looper_start: f32,
    looper_end: f32,
    is_seeking: bool,
    is_dragging_looper_start: bool,
    is_dragging_looper_end: bool,
    wait_mode: bool,
    waiting_for_notes: std::collections::HashSet<u8>,

    // Cached song duration
    song_length: f32,
    lead_in: f32,

    // Waterfall audio tracking
    active_waterfall_notes: std::collections::HashSet<u8>,

    live_score: LiveScoreTracker,
    effects: EffectsManager,
    last_timing_quality: Option<TimingQuality>,

    // LUMI hints: key flashes `(note, correct, until)` in song time, the LUMI's key range
    // when out-of-range notes are excused, and what the range overlay shows.
    lumi_flashes: Vec<(u8, bool, f32)>,
    lumi_excuse_range: Option<(u8, u8)>,
    lumi_overlay: (Option<(u8, u8)>, Option<i8>, Option<i8>),

    /// Set when this scene plays one rung of a lesson; `None` for ordinary song play.
    lesson: Option<LessonRun>,
    /// (pitch, song time) of every key press, for run recording; saved when the song ends.
    presses: Vec<(u8, f32)>,
    /// Set when the player seeks, loops, changes speed or toggles wait mode mid-run: the
    /// recorded run is then saved untimed and ignored by the analysis.
    run_disturbed: bool,
    /// Real seconds spent actually playing (key pressed in the last 5 s), for progression.
    activity: crate::progress::events::ActivityTracker,
    /// The run was already reported to progression (it played to its end).
    run_reported: bool,

    /// The play controls (shortcuts now; drawn controls in later tasks).
    hud: Hud,
    /// What is on screen over the song: the pause card or a popover.
    modal: Modal,
    /// Whether the song was paused before a popover opened, to restore on close.
    paused_before_modal: bool,
    muted: bool,
}

/// Lesson rung state: which hand is scored and the presses recorded so far.
struct LessonRun {
    play: crate::scene::courses::LessonPlay,
    /// (pitch, song time in seconds) of every key press.
    hits: Vec<(u8, f32)>,
}

impl PlyPlayingScene {
    pub fn new(song: Song, session: &crate::common::SessionConfig) -> Self {
        let config = Config::new();
        let range = config.piano_range();
        let keyboard_range = piano_layout::KeyboardRange::new(range.clone());
        let sizing = piano_layout::Sizing::new(40.0, 120.0);
        let layout = KeyboardLayout::from_range(sizing, keyboard_range);

        let piano_keyboard = PianoKeyboardRenderer::new(layout, &config);

        // Compute song duration from tracks and count total notes
        let lead_in = 3.0f32;
        let mut last_note_end = 0.0f32;
        let mut total_notes_in_song = 0u32;
        for track in song.file.tracks.iter() {
            total_notes_in_song += track.notes.len() as u32;
            if let Some(note) = track.notes.last() {
                let end = note.start.as_secs_f32() + note.duration.as_secs_f32();
                last_note_end = last_note_end.max(end);
            }
        }
        let song_length = last_note_end + lead_in;

        let playback = crate::common::PlaybackSettings::from(session);
        let mut song = song;
        song.config.wait_mode = playback.wait_mode;

        // Initialize gain from config
        let runtime_gain = logic::step_gain(config.playback_gain(), 0);

        Self {
            song,
            paused: false,
            piano_keyboard,
            mouse_was_pressed: false,
            waterfall: None,
            playback_time: -lead_in,
            speed_multiplier: logic::clamp_speed(playback.speed),
            runtime_gain,
            looper_active: false,
            looper_start: 0.0,
            looper_end: 0.0,
            is_seeking: false,
            is_dragging_looper_start: false,
            is_dragging_looper_end: false,
            wait_mode: playback.wait_mode,
            waiting_for_notes: std::collections::HashSet::new(),
            song_length,
            lead_in,
            active_waterfall_notes: std::collections::HashSet::new(),
            live_score: LiveScoreTracker::new().with_total_notes(total_notes_in_song),
            effects: EffectsManager::new(),
            last_timing_quality: None,
            lumi_flashes: Vec::new(),
            lumi_excuse_range: None,
            lumi_overlay: (None, None, None),
            lesson: None,
            presses: Vec::new(),
            run_disturbed: false,
            activity: Default::default(),
            run_reported: false,
            hud: Hud::new(),
            modal: Modal::None,
            paused_before_modal: false,
            muted: false,
        }
    }

    /// Play one rung of a lesson: only the active hand's track is scored and waited for;
    /// the other track is played by the game and drawn dimmed.
    pub fn new_lesson(song: Song, play: crate::scene::courses::LessonPlay) -> Self {
        let session = crate::common::SessionConfig::default();
        let mut scene = Self::new(song, &session);
        scene.speed_multiplier = logic::clamp_speed(play.speed);
        scene.wait_mode = play.learn_mode;
        scene.song.config.wait_mode = play.learn_mode;
        let scored: u32 = scene
            .song
            .file
            .tracks
            .iter()
            .flat_map(|t| t.notes.iter())
            .filter(|n| play.is_scored(n))
            .count() as u32;
        scene.live_score = LiveScoreTracker::new().with_total_notes(scored);
        scene.lesson = Some(LessonRun { play, hits: Vec::new() });
        scene
    }

    /// Active waterfall notes of the hand the player is not playing (the game plays these).
    fn auto_hand_active_notes(&self, lesson: &LessonRun) -> Vec<(u8, u8)> {
        self.waterfall
            .as_ref()
            .map(|w| w.get_active_notes_where(|n| !lesson.play.is_scored(n)))
            .unwrap_or_default()
    }

    /// Song time on the LUMI driver's clock: real seconds at the current speed.
    fn lumi_clock(&self) -> f32 {
        self.playback_time / crate::lumi_driver::clamp_speed(self.speed_multiplier)
    }

    /// Hand the driver this frame's song state and refresh the overlay.
    fn feed_lumi(&mut self, ctx: &mut Context) {
        self.lumi_excuse_range = if ctx.lumi_excuse { ctx.lumi.range() } else { None };
        self.lumi_overlay = (ctx.lumi.range(), ctx.lumi.pending_shift(), ctx.lumi.out_of_range_hint());
        let now = self.lumi_clock();
        self.lumi_flashes.retain(|f| f.2 > now);
        if !ctx.lumi.is_driving() {
            return;
        }
        // The driver works in real seconds: lead, windows and gaps are "at current speed".
        let speed = crate::lumi_driver::clamp_speed(self.speed_multiplier);
        let lead = ctx.lumi.lead();
        let window = lead.max(4.0);
        // In a lesson rung only the active hand's notes are lit.
        let lesson = self.lesson.as_ref();
        let notes = self
            .waterfall
            .as_ref()
            .map(|w| {
                w.lumi_notes_where(self.playback_time, self.playback_time + window * speed, |n| {
                    lesson.is_none_or(|l| l.play.is_scored(n))
                })
            })
            .unwrap_or_default();
        ctx.lumi_view = Some(crate::lumi_driver::SongView {
            now,
            lead,
            notes: crate::lumi_driver::notes_to_real_time(notes, speed),
            waiting: self.waiting_for_notes.iter().copied().collect(),
            flashes: self.lumi_flashes.clone(),
        });
    }

    pub fn new_resumed(song: Song, resume_time: f32, session: &crate::common::SessionConfig) -> Self {
        let wait_mode = song.config.wait_mode;
        let mut scene = Self::new(song, session);
        scene.wait_mode = wait_mode;
        scene.song.config.wait_mode = wait_mode;
        scene.playback_time = resume_time;
        scene.run_disturbed = resume_time > 0.0;
        scene.paused = true; // Start paused, user can unpause when ready
        scene
    }

    fn initialize_waterfall(&mut self, ctx: &mut Context) {
        use crate::render::ply::waterfall::PlyWaterfallRenderer;
        use neothesia_core::waterfall::TrackChannelConfig;

        let mut waterfall = PlyWaterfallRenderer::new();
        let tracks: &[midi_file::MidiTrack] = &self.song.file.tracks;
        let hidden_tracks: Vec<usize> = Vec::new();
        let track_channel_configs: Vec<TrackChannelConfig> = Vec::new();

        let range = ctx.config.piano_range();
        let keyboard_range = piano_layout::KeyboardRange::new(range);
        let sizing = piano_layout::Sizing::new(40.0, 120.0);
        let layout = KeyboardLayout::from_range(sizing, keyboard_range);

        waterfall.initialize(
            tracks,
            &hidden_tracks,
            &track_channel_configs,
            &ctx.config,
            &layout,
        );
        if let Some(lesson) = &self.lesson {
            let dimmed: Vec<usize> = tracks
                .iter()
                .map(|t| t.track_id)
                .filter(|id| {
                    !crate::scene::courses::scored_track(&lesson.play, *id)
                })
                .collect();
            waterfall.set_dimmed_tracks(Some(dimmed));
        }
        self.waterfall = Some(waterfall);
    }

    /// What the HUD needs to know this frame.
    fn hud_view(&self) -> HudView<'_> {
        let mut waiting: Vec<u8> = self.waiting_for_notes.iter().copied().collect();
        waiting.sort_unstable();
        HudView {
            paused: self.paused,
            playback_time: self.playback_time,
            song_length: self.song_length,
            lead_in: self.lead_in,
            speed: self.speed_multiplier,
            gain: self.runtime_gain,
            muted: self.muted,
            wait_mode: self.wait_mode,
            looper: self.looper_active.then_some((self.looper_start, self.looper_end)),
            locked: self.lesson.is_some(),
            title: crate::scoring::run_summary::song_title(&self.song.file.name),
            subtitle: self
                .lesson
                .as_ref()
                .map_or("MIDI Performance", |l| l.play.label.as_str()),
            score: self.live_score.score(),
            streak: self.live_score.streak().current(),
            accuracy: self.live_score.accuracy() as f32,
            measures: &self.song.file.measures,
            waiting_notes: waiting,
            modal: self.modal,
        }
    }

    /// NoteOff for every note the game is playing (never the keys the player holds).
    fn release_notes(
        active: &mut std::collections::HashSet<u8>,
        keyboard: &mut PianoKeyboardRenderer,
        ctx: &mut Context,
    ) {
        use midi_file::midly::{num::u7, MidiMessage};
        for note in logic::release_game_notes(active) {
            keyboard.handle_note_event(note, 0);
            ctx.output_manager.connection().midi_event(
                0u8.into(),
                MidiMessage::NoteOff { key: u7::new(note), vel: u7::new(0) },
            );
        }
    }

    /// The volume that is actually sent: zero while muted.
    fn apply_gain(&self, ctx: &mut Context) {
        let gain = if self.muted { 0.0 } else { self.runtime_gain };
        ctx.output_manager.connection().set_gain(gain);
    }

    /// Begin the run again: same speed and mode, fresh score, back to the lead-in.
    fn restart(&mut self, ctx: &mut Context) {
        // What was played so far still counts for progression.
        self.report_early_exit(ctx);
        Self::release_notes(&mut self.active_waterfall_notes, &mut self.piano_keyboard, ctx);
        self.playback_time = -self.lead_in;
        self.paused = false;
        self.modal = Modal::None;
        self.looper_active = false;
        self.live_score = LiveScoreTracker::new().with_total_notes(self.live_score.total_song_notes());
        self.presses.clear();
        if let Some(l) = &mut self.lesson {
            l.hits.clear();
        }
        self.run_disturbed = false;
        self.run_reported = false;
        self.activity = Default::default();
        self.last_timing_quality = None;
        self.waiting_for_notes.clear();
        self.lumi_flashes.clear();
        self.effects = EffectsManager::new();
    }

    /// Carry out what the player asked for. Returns an event when the scene is left.
    fn apply_action(&mut self, ctx: &mut Context, action: HudAction) -> Option<NeothesiaEvent> {
        let locked = self.lesson.is_some();
        match action {
            HudAction::TogglePause => self.paused = !self.paused,
            HudAction::Resume => {
                self.modal = Modal::None;
                self.paused = false;
            }
            HudAction::Restart => self.restart(ctx),
            HudAction::Leave => {
                self.paused = true;
                return Some(if locked { self.lesson_exit() } else { NeothesiaEvent::Back });
            }
            HudAction::SpeedSteps(n) if !locked => {
                self.run_disturbed = true;
                self.speed_multiplier = logic::step_speed(self.speed_multiplier, n);
            }
            HudAction::SetGain(g) => {
                self.runtime_gain = logic::step_gain(g, 0);
                self.muted = false;
                self.apply_gain(ctx);
            }
            HudAction::ToggleMute => {
                self.muted = !self.muted;
                self.apply_gain(ctx);
            }
            HudAction::ToggleWait if !locked => {
                self.run_disturbed = true;
                self.wait_mode = !self.wait_mode;
                self.song.config.wait_mode = self.wait_mode;
                if !self.wait_mode {
                    self.waiting_for_notes.clear();
                }
            }
            HudAction::ToggleLoop if !locked => {
                self.run_disturbed = true;
                self.looper_active = !self.looper_active;
                if self.looper_active {
                    let (start, end) =
                        logic::default_loop(&self.song.file.measures, self.playback_time, self.song_length);
                    self.looper_start = start;
                    self.looper_end = end;
                }
            }
            HudAction::SetLoop(start, end) if !locked => {
                self.run_disturbed = true;
                self.looper_start = start;
                self.looper_end = end;
            }
            HudAction::Seek(t) if !locked => {
                self.run_disturbed = true;
                self.playback_time = t.clamp(0.0, self.song_length);
                if let Some(waterfall) = &mut self.waterfall {
                    waterfall.update(self.playback_time);
                }
                Self::release_notes(&mut self.active_waterfall_notes, &mut self.piano_keyboard, ctx);
            }
            HudAction::SetModal(next) => match (self.modal, next) {
                (Modal::None, Modal::None) => {}
                (Modal::None, opened) => {
                    self.paused_before_modal = self.paused;
                    self.paused = true;
                    self.modal = opened;
                }
                (_, Modal::None) => {
                    self.paused = self.paused_before_modal;
                    self.modal = Modal::None;
                }
                (_, other) => self.modal = other,
            },
            HudAction::AllSettings if !locked => {
                self.paused = true;
                ctx.resume_playback_time = Some(self.playback_time);
                // Persist scene-local speed so new_resumed restores it (wait mode
                // travels in the song config clone below).
                ctx.session.speed = self.speed_multiplier;
                self.song.config.wait_mode = self.wait_mode;
                ctx.resume_song = Some(self.song.clone());
                return Some(NeothesiaEvent::ShowSettings);
            }
            // Locked in a lesson rung: speed, Wait, Loop, seeking and the Settings link.
            _ => {}
        }
        None
    }

    fn percentage(&self) -> f32 {
        if self.song_length <= 0.0 {
            return 0.0;
        }
        (self.playback_time / self.song_length).clamp(0.0, 1.0)
    }

    fn set_percentage(&mut self, p: f32) {
        self.run_disturbed = true;
        self.playback_time = p.clamp(0.0, 1.0) * self.song_length;
    }

    fn format_time(secs: f32) -> String {
        let total_secs = secs.max(0.0) as u64;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{}:{:02}", mins, secs)
    }

    // ─── Top Bar Layout Constants ───
    const TOP_BAR_H: f32 = 30.0;
    const PROGRESS_BAR_H: f32 = 45.0;

    // ─── Design System Colors (Sonic Obsidian) ───
    const COLOR_BACKGROUND: Color = Color::new(0.055, 0.055, 0.075, 1.0); // #0e0e13
    const COLOR_SURFACE_CONTAINER: Color = Color::new(0.098, 0.098, 0.122, 1.0); // #19191f
    const COLOR_SURFACE_CONTAINER_HIGHEST: Color = Color::new(0.145, 0.145, 0.173, 1.0); // #25252c
    const COLOR_PRIMARY: Color = Color::new(0.859, 0.565, 1.0, 1.0); // #db90ff
    const COLOR_PRIMARY_CONTAINER: Color = Color::new(0.827, 0.482, 1.0, 1.0); // #d37bff
    const COLOR_SECONDARY: Color = Color::new(0.373, 0.620, 1.0, 1.0); // #5f9eff
    const COLOR_TERTIARY: Color = Color::new(1.0, 0.431, 0.502, 1.0); // #ff6e80
    const COLOR_ON_SURFACE: Color = Color::new(0.973, 0.961, 0.992, 1.0); // #f8f5fd
    const COLOR_ON_SURFACE_VARIANT: Color = Color::new(0.667, 0.655, 0.694, 1.0); // #acaab1
    const COLOR_OUTLINE_VARIANT: Color = Color::new(0.282, 0.278, 0.302, 1.0); // #48474d
    const COLOR_SURFACE_VARIANT: Color = Color::new(0.145, 0.145, 0.173, 1.0); // #25252c

    fn render_top_bar(&self, mx: f32, my: f32, mouse_down: bool) {
        let sw = vw();
        let dark_gray = Color::from_rgba(37, 35, 42, 255);

        // Panel background
        draw_rectangle(0.0, 0.0, sw, Self::TOP_BAR_H, dark_gray);

        // ── Left: Back button ──
        let back_btn = TopBarButton::new(0.0, 0.0, Self::TOP_BAR_H, Self::TOP_BAR_H);
        back_btn.render(mx, my, mouse_down);
        crate::scene::ply_fonts::draw_body("<", 10.0, 20.0, 18.0, WHITE);

        // ── Center: Speed + Gain ──
        let group_w = 170.0;
        let gap = 20.0;
        let total_w = group_w * 2.0 + gap;
        let start_x = (sw - total_w) / 2.0;

        // Speed group
        let speed_x = start_x;
        crate::scene::ply_fonts::draw_body(
            "Speed",
            speed_x,
            20.0,
            12.0,
            Color::from_rgba(200, 200, 200, 255),
        );

        let speed_minus = TopBarButton::new(speed_x + 50.0, 3.0, 35.0, 24.0);
        speed_minus.render(mx, my, mouse_down);
        crate::scene::ply_fonts::draw_body("-", speed_x + 63.0, 20.0, 16.0, WHITE);

        let speed_pct = format!("{}%", (self.speed_multiplier() * 100.0).round());
        crate::scene::ply_fonts::draw_body(&speed_pct, speed_x + 88.0, 20.0, 14.0, WHITE);

        let speed_plus = TopBarButton::new(speed_x + 135.0, 3.0, 35.0, 24.0);
        speed_plus.render(mx, my, mouse_down);
        crate::scene::ply_fonts::draw_body("+", speed_x + 148.0, 20.0, 16.0, WHITE);

        // Gain group
        let gain_x = start_x + group_w + gap;
        crate::scene::ply_fonts::draw_body(
            "Gain",
            gain_x,
            20.0,
            12.0,
            Color::from_rgba(200, 200, 200, 255),
        );

        let gain_minus = TopBarButton::new(gain_x + 50.0, 3.0, 35.0, 24.0);
        gain_minus.render(mx, my, mouse_down);
        crate::scene::ply_fonts::draw_body("-", gain_x + 63.0, 20.0, 16.0, WHITE);

        let gain_pct = format!("{}%", (self.runtime_gain * 100.0).round());
        crate::scene::ply_fonts::draw_body(&gain_pct, gain_x + 88.0, 20.0, 14.0, WHITE);

        let gain_plus = TopBarButton::new(gain_x + 135.0, 3.0, 35.0, 24.0);
        gain_plus.render(mx, my, mouse_down);
        crate::scene::ply_fonts::draw_body("+", gain_x + 148.0, 20.0, 16.0, WHITE);

        // ── Right: Playback controls ──
        let btn_size = Self::TOP_BAR_H;
        let mut rx = sw;

        // Play / Pause button
        rx -= btn_size;
        let play_btn = TopBarButton::new(rx, 0.0, btn_size, btn_size);
        play_btn.render(mx, my, mouse_down);
        if self.paused {
            crate::scene::ply_fonts::draw_body(">", rx + 10.0, 20.0, 18.0, WHITE);
        } else {
            crate::scene::ply_fonts::draw_body("||", rx + 8.0, 20.0, 16.0, WHITE);
        }

        // Looper button
        rx -= btn_size;
        let looper_color = if self.looper_active {
            Color::from_rgba(56, 145, 255, 255)
        } else {
            Color::from_rgba(67, 67, 67, 255)
        };
        let looper_hover = mx >= rx && mx <= rx + btn_size && my >= 0.0 && my <= btn_size;
        let looper_bg = if looper_hover && mouse_down {
            Color::from_rgba(97, 97, 97, 255)
        } else if looper_hover {
            Color::from_rgba(87, 87, 87, 255)
        } else {
            looper_color
        };
        draw_rectangle(rx, 0.0, btn_size, btn_size, looper_bg);
        crate::scene::ply_fonts::draw_body("L", rx + 10.0, 20.0, 16.0, WHITE);

        // Wait mode button
        rx -= btn_size;
        let wait_color = if self.wait_mode {
            Color::from_rgba(56, 145, 255, 255)
        } else {
            Color::from_rgba(67, 67, 67, 255)
        };
        let wait_hover = mx >= rx && mx <= rx + btn_size && my >= 0.0 && my <= btn_size;
        let wait_bg = if wait_hover && mouse_down {
            Color::from_rgba(97, 97, 97, 255)
        } else if wait_hover {
            Color::from_rgba(87, 87, 87, 255)
        } else {
            wait_color
        };
        draw_rectangle(rx, 0.0, btn_size, btn_size, wait_bg);
        crate::scene::ply_fonts::draw_body("W", rx + 10.0, 20.0, 16.0, WHITE);
    }

    fn render_progress_bar(&self, mx: f32, my: f32, mouse_down: bool) {
        let sw = vw();
        let bar_y = Self::TOP_BAR_H;
        let bar_h = Self::PROGRESS_BAR_H;
        let progress_w = sw * self.percentage();

        // Background
        draw_rectangle(0.0, bar_y, sw, bar_h, Color::from_rgba(30, 30, 35, 255));

        // Played portion
        draw_rectangle(
            0.0,
            bar_y,
            progress_w,
            bar_h,
            Color::from_rgba(56, 145, 255, 255),
        );

        // Hover highlight
        if my >= bar_y && my <= bar_y + bar_h && mx >= 0.0 && mx <= sw {
            draw_rectangle(
                mx - 1.0,
                bar_y,
                2.0,
                bar_h,
                Color::from_rgba(255, 255, 255, 100),
            );
        }

        // Measure markers
        let light = Color::from_rgba(255, 255, 255, 128);
        let dark = Color::from_rgba(102, 102, 102, 255);
        for m in self.song.file.measures.iter() {
            let measure_pct = m.as_secs_f32() / self.song_length;
            let mx_pos = measure_pct * sw;
            let color = if mx_pos < progress_w { light } else { dark };
            draw_rectangle(mx_pos, bar_y, 1.0, bar_h, color);
        }

        // Looper region
        if self.looper_active && self.song_length > 0.0 {
            let loop_start_x = (self.looper_start / self.song_length) * sw;
            let loop_end_x = (self.looper_end / self.song_length) * sw;

            // Looper region overlay
            draw_rectangle(
                loop_start_x,
                bar_y - 5.0,
                loop_end_x - loop_start_x,
                bar_h + 10.0,
                Color::from_rgba(255, 56, 187, 60),
            );

            // Looper handles
            let handle_w = 5.0;
            let handle_h = bar_h + 10.0;

            let ls_hover = mx >= loop_start_x - 3.0
                && mx <= loop_start_x + handle_w + 3.0
                && my >= bar_y - 5.0
                && my <= bar_y + bar_h + 5.0;
            let ls_color = if ls_hover || self.is_dragging_looper_start {
                WHITE
            } else {
                Color::from_rgba(255, 56, 187, 255)
            };
            draw_rectangle(loop_start_x, bar_y - 5.0, handle_w, handle_h, ls_color);

            let le_hover = mx >= loop_end_x - 3.0
                && mx <= loop_end_x + handle_w + 3.0
                && my >= bar_y - 5.0
                && my <= bar_y + bar_h + 5.0;
            let le_color = if le_hover || self.is_dragging_looper_end {
                WHITE
            } else {
                Color::from_rgba(255, 56, 187, 255)
            };
            draw_rectangle(loop_end_x, bar_y - 5.0, handle_w, handle_h, le_color);
        }

        // Playback cursor — thin white line
        draw_rectangle(progress_w - 1.0, bar_y, 2.0, bar_h, WHITE);

        // Time labels
        let current = Self::format_time(self.playback_time.max(0.0));
        let total = Self::format_time(self.song_length);
        let time_text = format!("{} / {}", current, total);
        draw_text(
            &time_text,
            10.0,
            bar_y + bar_h - 8.0,
            12.0,
            Color::from_rgba(200, 200, 200, 255),
        );
    }

    fn speed_multiplier(&self) -> f32 {
        self.speed_multiplier
    }

    fn find_matching_note(&self, pressed_note: u8, time_offset_secs: f64) -> Option<std::time::Duration> {
        use std::time::Duration;

        let Some(waterfall) = &self.waterfall else {
            return None;
        };

        // The offset is in real seconds; song time runs at the playback speed.
        let current_time_secs =
            self.playback_time + (time_offset_secs * self.speed_multiplier() as f64) as f32;
        let timing_window =
            Duration::from_secs_f32(crate::coach::recorder::hit_window_song_secs(self.speed_multiplier()));

        for midi_note in waterfall.notes().inner().iter() {
            if midi_note.note != pressed_note {
                continue;
            }
            // In a lesson only the active hand's notes can be hit.
            if self.lesson.as_ref().is_some_and(|l| !l.play.is_scored(midi_note)) {
                continue;
            }

            let note_start = midi_note.start;
            let note_start_secs = note_start.as_secs_f32();

            let delta = if current_time_secs >= note_start_secs {
                Duration::from_secs_f32(current_time_secs - note_start_secs)
            } else {
                Duration::from_secs_f32(note_start_secs - current_time_secs)
            };

            if delta <= timing_window {
                return Some(delta);
            }
        }

        None
    }

    fn process_note_hit(&mut self, pressed_note: u8, time_offset_secs: f64) {
        self.waiting_for_notes.remove(&pressed_note);
        let t = self.playback_time + (time_offset_secs * self.speed_multiplier() as f64) as f32;
        self.presses.push((pressed_note, t));
        self.activity.note_on();
        if self.lesson.is_some() {
            if let Some(l) = &mut self.lesson {
                l.hits.push((pressed_note, t));
            }
        }

        // Key lights flash for 150 ms of real time: green for a hit, red for a key that
        // matches no song note.
        let until = self.lumi_clock() + LUMI_FLASH_SECS;
        if let Some(delta) = self.find_matching_note(pressed_note, time_offset_secs) {
            let quality = TimingQuality::from_delta(delta);
            self.lumi_flashes.push((pressed_note, quality != TimingQuality::Miss, until));
            let (_, milestone) = self.live_score.on_note_hit(quality);
            self.last_timing_quality = Some(quality);

            match quality {
                TimingQuality::Miss => {
                    self.effects.trigger_shake(ScreenShake::small());
                }
                _ => {}
            }

            if let Some(m) = milestone {
                match m {
                    StreakMilestone::Multiplier8x => {
                        self.effects.trigger_flash(ScreenFlash::gold(0.3));
                    }
                    StreakMilestone::OnFire => {
                        self.effects.trigger_shake(ScreenShake::medium());
                        self.effects.trigger_flash(ScreenFlash::gold(0.5));
                    }
                    StreakMilestone::Legendary => {
                        self.effects.trigger_shake(ScreenShake::large());
                        self.effects.trigger_flash(ScreenFlash::gold(0.8));
                    }
                    _ => {}
                }
            }
        } else {
            self.lumi_flashes.push((pressed_note, false, until));
        }
    }

    /// Record this run (every expected note with its outcome) at song end.
    /// Leaving a lesson rung returns to the page the lesson was started from.
    fn lesson_exit(&self) -> NeothesiaEvent {
        NeothesiaEvent::Back
    }

    /// Returns the recorded run (`None` when the song has no file to record it under).
    fn save_run(&mut self, ctx: &mut Context) -> Option<crate::coach::recorder::RunRecord> {
        let key = match (&self.lesson, &self.song.path) {
            (Some(l), _) => l.play.song_key.clone(),
            (None, Some(path)) => path.to_string_lossy().into_owned(),
            (None, None) => return None,
        };
        let map = match &self.lesson {
            Some(l) => Some((l.play.rh_track, l.play.lh_track)),
            None => crate::coach::two_part_map(&self.song.file.tracks),
        };
        // A drill's time 0 is the start of its passage in the song.
        let offset = self.lesson.as_ref().map_or(0.0, |l| l.play.time_offset);
        let expected = crate::coach::recorder::expected_notes(
            &self.song.file.tracks,
            &self.song.config,
            &ctx.config.piano_range(),
            |n| self.lesson.as_ref().is_none_or(|l| l.play.is_scored(n)),
            map,
            offset,
        );
        let presses: Vec<(u8, f32)> = self.presses.iter().map(|(p, t)| (*p, *t + offset)).collect();
        let timed = crate::coach::recorder::run_timed(self.wait_mode, self.run_disturbed);
        let run = crate::coach::recorder::build_run(&key, self.speed_multiplier, timed, &expected, &presses);
        if let Err(e) = ctx.song_library_db.save_run(&run) {
            log::warn!("Could not save run: {e}");
        }
        self.run_reported = true;
        let ev = crate::progress::events::run_event_from_record(&run, self.activity.active_secs(), self.run_devices(ctx));
        if let Some(ev) = crate::progress::events::report_if_played(ev) {
            ctx.progress_event(ev);
        }
        Some(run)
    }

    /// "Practice · Medium · Both hands · 100 % speed"
    fn settings_label(&self, session: &crate::common::SessionConfig) -> String {
        use crate::common::{DifficultyLevel, HandSelection};
        let difficulty = match session.difficulty {
            DifficultyLevel::Easy => "Easy",
            DifficultyLevel::Medium => "Medium",
            DifficultyLevel::Hard => "Hard",
        };
        let hands = match session.hand_selection {
            HandSelection::Left => "Left hand",
            HandSelection::Right => "Right hand",
            HandSelection::Both => "Both hands",
        };
        format!(
            "{} \u{00b7} {difficulty} \u{00b7} {hands} \u{00b7} {:.0} % speed",
            session.mode.label(),
            self.speed_multiplier * 100.0
        )
    }

    fn create_score_data(&self) -> crate::scoring_data::ScoreData {
        let result = self.live_score.to_score_data();
        crate::scoring_data::ScoreData {
            total_notes: result.total_notes as usize,
            correct_notes: (result.total_notes - result.miss_count) as usize,
            missed_notes: result.miss_count as usize,
            too_early: 0,
            too_late: 0,
            on_time: (result.perfect_count + result.good_count + result.okay_count) as usize,
            accuracy: result.accuracy,
            grade: result.grade().to_string(),
            stars: result.stars.count(),
            max_streak: result.max_streak,
            score: result.score,
            perfect_count: result.perfect_count,
            good_count: result.good_count,
            okay_count: result.okay_count,
            summary: Default::default(),
        }
    }

    /// Render the score panel in top-left corner with glassmorphism background
    fn render_score_panel(&self) {
        let score = self.live_score.score();
        let streak = self.live_score.streak().current();
        let accuracy = self.live_score.accuracy();

        // Panel dimensions and position (top-left)
        let panel_x = 32.0;
        let panel_y = 32.0;
        let panel_w = 220.0;
        let panel_h = 140.0;

        // Glassmorphism background (surface_container with transparency)
        draw_rectangle(
            panel_x,
            panel_y,
            panel_w,
            panel_h,
            Color::new(0.098, 0.098, 0.122, 0.85), // surface_container at 85% opacity
        );

        // Left accent border (2px primary color)
        draw_rectangle(panel_x, panel_y, 3.0, panel_h, Self::COLOR_PRIMARY);

        // "CURRENT SCORE" label (small, uppercase, on_surface_variant)
        crate::scene::ply_fonts::draw_label(
            "CURRENT SCORE",
            panel_x + 16.0,
            panel_y + 20.0,
            10.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );

        // Score number (large, primary color)
        let score_text = format!("{}", score);
        crate::scene::ply_fonts::draw_headline(
            &score_text,
            panel_x + 16.0,
            panel_y + 55.0,
            32.0,
            Self::COLOR_PRIMARY,
        );

        // Streak and Accuracy row
        let row_y = panel_y + 90.0;

        // Streak label and value
        crate::scene::ply_fonts::draw_label(
            "STREAK",
            panel_x + 16.0,
            row_y,
            8.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );
        let streak_text = format!("x{}", streak);
        crate::scene::ply_fonts::draw_body(
            &streak_text,
            panel_x + 16.0,
            row_y + 18.0,
            16.0,
            Self::COLOR_SECONDARY,
        );

        // Separator line
        draw_rectangle(
            panel_x + 85.0,
            row_y - 5.0,
            1.0,
            35.0,
            Self::COLOR_OUTLINE_VARIANT,
        );

        // Accuracy label and value
        crate::scene::ply_fonts::draw_label(
            "ACCURACY",
            panel_x + 95.0,
            row_y,
            8.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );
        let accuracy_text = format!("{:.1}%", accuracy);
        crate::scene::ply_fonts::draw_body(
            &accuracy_text,
            panel_x + 95.0,
            row_y + 18.0,
            16.0,
            Self::COLOR_TERTIARY,
        );
    }

    /// Render song title and session config bar in top-center
    fn render_song_info(&self, mx: f32, my: f32, mouse_down: bool) {
        let sw = vw();
        let center_x = sw / 2.0;

        // Song title, then what is being played: the lesson rung in a lesson,
        // otherwise the mode. Both centred above the control bar.
        let title_y = 20.0;
        crate::scene::ply_fonts::draw_headline_centered(
            crate::scoring::run_summary::song_title(&self.song.file.name),
            center_x,
            title_y,
            18.0,
            Self::COLOR_ON_SURFACE,
        );

        let subtitle = self
            .lesson
            .as_ref()
            .map_or("MIDI Performance", |l| l.play.label.as_str());
        crate::scene::ply_fonts::draw_body_centered(
            subtitle,
            center_x,
            title_y + 16.0,
            11.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );

        let bar_y = title_y + 36.0;
        let bar_w = 420.0;
        let bar_h = 44.0;
        let bar_x = center_x - bar_w / 2.0;

        draw_rectangle(bar_x, bar_y, bar_w, bar_h, Self::COLOR_SURFACE_CONTAINER);
        draw_rectangle(
            bar_x,
            bar_y,
            bar_w,
            1.0,
            Color::new(0.282, 0.278, 0.302, 0.2),
        );
        draw_rectangle(
            bar_x,
            bar_y + bar_h - 1.0,
            bar_w,
            1.0,
            Color::new(0.282, 0.278, 0.302, 0.2),
        );

        let btn_h = 20.0;
        let btn_y = bar_y + (bar_h - btn_h) / 2.0;
        let mut cx = bar_x + 12.0;

        crate::scene::ply_fonts::draw_label(
            "SPEED",
            cx,
            bar_y + 8.0,
            7.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );

        draw_rectangle(cx, btn_y, btn_h, btn_h, Self::COLOR_SURFACE_VARIANT);
        crate::scene::ply_fonts::draw_body(
            "-",
            cx + 7.0,
            btn_y + 14.0,
            14.0,
            Self::COLOR_ON_SURFACE,
        );

        let speed = self.speed_multiplier();
        let speed_pct = (speed * 100.0).round() as i32;
        crate::scene::ply_fonts::draw_body(
            &format!("{}%", speed_pct),
            cx + 24.0,
            btn_y + 14.0,
            12.0,
            Self::COLOR_PRIMARY,
        );

        draw_rectangle(cx + 62.0, btn_y, btn_h, btn_h, Self::COLOR_SURFACE_VARIANT);
        crate::scene::ply_fonts::draw_body(
            "+",
            cx + 67.0,
            btn_y + 14.0,
            14.0,
            Self::COLOR_ON_SURFACE,
        );

        cx += 92.0;

        draw_rectangle(
            cx,
            bar_y + 6.0,
            1.0,
            bar_h - 12.0,
            Self::COLOR_OUTLINE_VARIANT,
        );
        cx += 8.0;

        let pause_r = 14.0;
        let pause_cx = cx + pause_r;
        let pause_cy = bar_y + bar_h / 2.0;
        draw_circle(pause_cx, pause_cy, pause_r, Self::COLOR_PRIMARY);
        if self.paused {
            let ts = 7.0;
            draw_line(
                pause_cx - ts / 2.0,
                pause_cy - ts / 2.0,
                pause_cx + ts / 2.0,
                pause_cy,
                2.0,
                Self::COLOR_SURFACE_CONTAINER,
            );
            draw_line(
                pause_cx + ts / 2.0,
                pause_cy,
                pause_cx - ts / 2.0,
                pause_cy + ts / 2.0,
                2.0,
                Self::COLOR_SURFACE_CONTAINER,
            );
            draw_line(
                pause_cx - ts / 2.0,
                pause_cy + ts / 2.0,
                pause_cx - ts / 2.0,
                pause_cy - ts / 2.0,
                2.0,
                Self::COLOR_SURFACE_CONTAINER,
            );
        } else {
            let bw = 2.5;
            let bh = 12.0;
            let bg = 4.0;
            draw_rectangle(
                pause_cx - bg - bw,
                pause_cy - bh / 2.0,
                bw,
                bh,
                Self::COLOR_SURFACE_CONTAINER,
            );
            draw_rectangle(
                pause_cx + bg,
                pause_cy - bh / 2.0,
                bw,
                bh,
                Self::COLOR_SURFACE_CONTAINER,
            );
        }

        cx += pause_r * 2.0 + 8.0;

        draw_rectangle(
            cx,
            bar_y + 6.0,
            1.0,
            bar_h - 12.0,
            Self::COLOR_OUTLINE_VARIANT,
        );
        cx += 8.0;

        let wait_w = 50.0;
        let wait_color = if self.wait_mode {
            Self::COLOR_PRIMARY
        } else {
            Self::COLOR_SURFACE_VARIANT
        };
        let wait_hover = mx >= cx && mx <= cx + wait_w && my >= bar_y && my <= bar_y + bar_h;
        let wait_bg = if wait_hover && mouse_down {
            Color::new(0.2, 0.2, 0.25, 1.0)
        } else if self.wait_mode {
            Color::new(0.145, 0.098, 0.2, 1.0)
        } else {
            wait_color
        };
        draw_rectangle(cx, bar_y + 4.0, wait_w, bar_h - 8.0, wait_bg);
        draw_rectangle(
            cx,
            bar_y + 4.0,
            wait_w,
            bar_h - 8.0,
            Color::new(wait_color.r, wait_color.g, wait_color.b, 0.5),
        );
        let wait_text_color = if self.wait_mode {
            Self::COLOR_ON_SURFACE
        } else {
            Self::COLOR_ON_SURFACE_VARIANT
        };
        crate::scene::ply_fonts::draw_label(
            "WAIT",
            cx + 13.0,
            bar_y + bar_h / 2.0 + 4.0,
            10.0,
            wait_text_color,
        );

        cx += wait_w + 6.0;

        let loop_w = 50.0;
        let loop_color = if self.looper_active {
            Self::COLOR_SECONDARY
        } else {
            Self::COLOR_SURFACE_VARIANT
        };
        let loop_hover = mx >= cx && mx <= cx + loop_w && my >= bar_y && my <= bar_y + bar_h;
        let loop_bg = if loop_hover && mouse_down {
            Color::new(0.2, 0.2, 0.25, 1.0)
        } else if self.looper_active {
            Color::new(0.098, 0.145, 0.2, 1.0)
        } else {
            loop_color
        };
        draw_rectangle(cx, bar_y + 4.0, loop_w, bar_h - 8.0, loop_bg);
        draw_rectangle(
            cx,
            bar_y + 4.0,
            loop_w,
            bar_h - 8.0,
            Color::new(loop_color.r, loop_color.g, loop_color.b, 0.5),
        );
        let loop_text_color = if self.looper_active {
            Self::COLOR_ON_SURFACE
        } else {
            Self::COLOR_ON_SURFACE_VARIANT
        };
        crate::scene::ply_fonts::draw_label(
            "LOOP",
            cx + 11.0,
            bar_y + bar_h / 2.0 + 4.0,
            10.0,
            loop_text_color,
        );

        cx += loop_w + 8.0;

        draw_rectangle(
            cx,
            bar_y + 6.0,
            1.0,
            bar_h - 12.0,
            Self::COLOR_OUTLINE_VARIANT,
        );
        cx += 8.0;

        let settings_r = 12.0;
        draw_circle(
            cx + settings_r,
            bar_y + bar_h / 2.0,
            settings_r,
            Self::COLOR_SURFACE_VARIANT,
        );
        crate::scene::ply_fonts::draw_body(
            "⚙",
            cx + settings_r - 6.0,
            bar_y + bar_h / 2.0 + 5.0,
            12.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );
    }

    /// Handle clicks on pause and settings buttons in the session config bar
    fn handle_song_info_click(
        &mut self,
        mx: f32,
        my: f32,
        mouse_just_pressed: bool,
        ctx: &mut Context,
    ) -> Option<NeothesiaEvent> {
        if !mouse_just_pressed {
            return None;
        }

        let sw = vw();
        let center_x = sw / 2.0;
        let title_y = 16.0;
        let bar_y = title_y + 40.0;
        let bar_w = 420.0;
        let bar_h = 44.0;
        let bar_x = center_x - bar_w / 2.0;

        if my < bar_y || my > bar_y + bar_h || mx < bar_x || mx > bar_x + bar_w {
            return None;
        }

        // A lesson rung fixes speed and mode: only pause and leave work in it.
        let locked = self.lesson.is_some();
        let btn_h = 20.0;
        let btn_y = bar_y + (bar_h - btn_h) / 2.0;
        let mut cx = bar_x + 12.0;

        if !locked && mx >= cx && mx <= cx + btn_h && my >= btn_y && my <= btn_y + btn_h {
            self.run_disturbed = true;
            self.speed_multiplier = logic::step_speed(self.speed_multiplier, -2);
            return None;
        }

        if !locked && mx >= cx + 62.0 && mx <= cx + 62.0 + btn_h && my >= btn_y && my <= btn_y + btn_h {
            self.run_disturbed = true;
            self.speed_multiplier = logic::step_speed(self.speed_multiplier, 2);
            return None;
        }

        cx += 92.0;
        cx += 8.0;

        let pause_r = 14.0;
        let pause_cx = cx + pause_r;
        let pause_cy = bar_y + bar_h / 2.0;
        let pause_dist = ((mx - pause_cx).powi(2) + (my - pause_cy).powi(2)).sqrt();
        if pause_dist <= pause_r {
            self.paused = !self.paused;
            return None;
        }

        cx += pause_r * 2.0 + 8.0;
        cx += 8.0;

        let wait_w = 50.0;
        if !locked && mx >= cx && mx <= cx + wait_w {
            self.run_disturbed = true;
            self.wait_mode = !self.wait_mode;
            self.song.config.wait_mode = self.wait_mode;
            if !self.wait_mode {
                self.waiting_for_notes.clear();
            }
            return None;
        }

        cx += wait_w + 6.0;

        let loop_w = 50.0;
        if !locked && mx >= cx && mx <= cx + loop_w {
            self.run_disturbed = true;
            self.looper_active = !self.looper_active;
            if self.looper_active {
                let start = if self.looper_start > 0.0 {
                    self.looper_start
                } else {
                    self.playback_time.max(0.0)
                };
                let end = if self.looper_end > self.looper_start {
                    self.looper_end
                } else {
                    (self.playback_time + 5.0).min(self.song_length)
                };
                self.looper_start = start;
                self.looper_end = end;
            }
            return None;
        }

        cx += loop_w + 8.0;
        cx += 8.0;

        let settings_r = 12.0;
        let settings_cx = cx + settings_r;
        let settings_cy = bar_y + bar_h / 2.0;
        let settings_dist = ((mx - settings_cx).powi(2) + (my - settings_cy).powi(2)).sqrt();
        if settings_dist <= settings_r {
            self.paused = true;
            if locked {
                // No resume bookkeeping: nothing of a rung may leak into a normal song.
                return Some(self.lesson_exit());
            }
            ctx.resume_playback_time = Some(self.playback_time);
            // Persist scene-local speed so new_resumed restores it (wait mode
            // travels in the song config clone below).
            ctx.session.speed = self.speed_multiplier;
            self.song.config.wait_mode = self.wait_mode;
            ctx.resume_song = Some(self.song.clone());
            return Some(NeothesiaEvent::ShowSettings);
        }

        None
    }

    /// Render vertical timeline progress bar on left side
    fn render_vertical_timeline(&self, mx: f32, my: f32, mouse_down: bool) {
        let screen_h = vh();
        let center_y = screen_h / 2.0;

        let timeline_x = 40.0;
        let timeline_top = center_y - 200.0;
        let timeline_bottom = center_y + 200.0;
        let timeline_h = timeline_bottom - timeline_top;

        let current_time = self.playback_time.max(0.0);
        let remaining_time = (self.song_length - self.playback_time).max(0.0);

        crate::scene::ply_fonts::draw_mono(
            &Self::format_time(remaining_time),
            timeline_x - 5.0,
            timeline_top - 14.0,
            10.0,
            Self::COLOR_ON_SURFACE_VARIANT,
        );

        crate::scene::ply_fonts::draw_mono(
            &Self::format_time(current_time),
            timeline_x - 5.0,
            timeline_bottom + 8.0,
            10.0,
            Self::COLOR_PRIMARY,
        );

        draw_rectangle(
            timeline_x - 2.0,
            timeline_top,
            4.0,
            timeline_h,
            Self::COLOR_SURFACE_CONTAINER_HIGHEST,
        );

        if self.looper_active {
            let loop_start_y =
                timeline_bottom - (self.looper_start / self.song_length) * timeline_h;
            let loop_end_y = timeline_bottom - (self.looper_end / self.song_length) * timeline_h;

            draw_rectangle(
                timeline_x - 4.0,
                loop_end_y,
                8.0,
                loop_start_y - loop_end_y,
                Color::new(0.373, 0.620, 1.0, 0.15),
            );

            let start_hover = (mx - timeline_x).abs() < 12.0 && (my - loop_start_y).abs() < 8.0;
            let start_r = if start_hover { 7.0 } else { 5.0 };
            draw_rectangle(
                timeline_x - 12.0,
                loop_start_y - 2.0,
                24.0,
                4.0,
                Self::COLOR_SECONDARY,
            );
            draw_circle(timeline_x, loop_start_y, start_r, Self::COLOR_SECONDARY);

            let end_hover = (mx - timeline_x).abs() < 12.0 && (my - loop_end_y).abs() < 8.0;
            let end_r = if end_hover { 7.0 } else { 5.0 };
            draw_rectangle(
                timeline_x - 12.0,
                loop_end_y - 2.0,
                24.0,
                4.0,
                Self::COLOR_SECONDARY,
            );
            draw_circle(timeline_x, loop_end_y, end_r, Self::COLOR_SECONDARY);
        }

        let progress = self.percentage();
        let fill_h = timeline_h * progress;
        draw_rectangle(
            timeline_x - 2.0,
            timeline_bottom - fill_h,
            4.0,
            fill_h,
            Self::COLOR_PRIMARY,
        );

        let thumb_y = timeline_bottom - fill_h;
        draw_circle(timeline_x, thumb_y, 8.0, Self::COLOR_PRIMARY);
        draw_circle(
            timeline_x,
            thumb_y,
            12.0,
            Color::new(0.859, 0.565, 1.0, 0.3),
        );
    }

    fn handle_vertical_timeline_click(
        &mut self,
        mx: f32,
        my: f32,
        mouse_down: bool,
        mouse_just_pressed: bool,
    ) {
        let screen_h = vh();
        let center_y = screen_h / 2.0;
        let timeline_x = 40.0;
        let timeline_top = center_y - 200.0;
        let timeline_bottom = center_y + 200.0;
        let timeline_h = timeline_bottom - timeline_top;

        if mx < timeline_x - 20.0 || mx > timeline_x + 20.0 {
            if !mouse_down {
                self.is_seeking = false;
                self.is_dragging_looper_start = false;
                self.is_dragging_looper_end = false;
            }
            return;
        }

        if my < timeline_top - 20.0 || my > timeline_bottom + 20.0 {
            if !mouse_down {
                self.is_seeking = false;
                self.is_dragging_looper_start = false;
                self.is_dragging_looper_end = false;
            }
            return;
        }

        let y_to_time = |y: f32| -> f32 {
            let p = ((timeline_bottom - y) / timeline_h).clamp(0.0, 1.0);
            p * self.song_length
        };

        if self.looper_active && mouse_just_pressed {
            let loop_start_y =
                timeline_bottom - (self.looper_start / self.song_length) * timeline_h;
            let loop_end_y = timeline_bottom - (self.looper_end / self.song_length) * timeline_h;

            if (my - loop_start_y).abs() < 10.0 {
                self.is_dragging_looper_start = true;
                self.is_seeking = false;
                return;
            }
            if (my - loop_end_y).abs() < 10.0 {
                self.is_dragging_looper_end = true;
                self.is_seeking = false;
                return;
            }
        }

        if self.is_dragging_looper_start && mouse_down {
            let new_start = y_to_time(my);
            if new_start > self.looper_end {
                self.looper_start = self.looper_end;
            } else {
                self.looper_start = new_start;
            }
            return;
        }

        if self.is_dragging_looper_end && mouse_down {
            let new_end = y_to_time(my);
            if new_end < self.looper_start {
                self.looper_end = self.looper_start;
            } else {
                self.looper_end = new_end;
            }
            return;
        }

        if mouse_just_pressed {
            self.is_seeking = true;
        }

        if self.is_seeking && mouse_down {
            let p = ((timeline_bottom - my) / timeline_h).clamp(0.0, 1.0);
            self.set_percentage(p);
            if let Some(waterfall) = &mut self.waterfall {
                waterfall.update(self.playback_time);
            }
        }

        if !mouse_down {
            self.is_seeking = false;
            self.is_dragging_looper_start = false;
            self.is_dragging_looper_end = false;
        }
    }

    /// Render latest timing quality feedback on top-right
    fn render_timing_feedback(&self) {
        if let Some(quality) = &self.last_timing_quality {
            let (text, color) = match quality {
                TimingQuality::Perfect => ("PERFECT", Color::new(1.0, 0.843, 0.0, 1.0)), // Gold
                TimingQuality::Good => ("GOOD", Color::new(0.0, 1.0, 0.0, 1.0)),         // Green
                TimingQuality::Okay => ("OKAY", Color::new(0.0, 0.533, 1.0, 1.0)),       // Blue
                TimingQuality::Miss => ("MISS", Color::new(1.0, 0.0, 0.0, 1.0)),         // Red
            };

            let screen_w = vw();
            let panel_y = 32.0;
            let panel_x = screen_w - 200.0;
            let panel_w = 160.0;
            let panel_h = 80.0;

            // Background panel
            draw_rectangle(
                panel_x,
                panel_y,
                panel_w,
                panel_h,
                Color::new(0.098, 0.098, 0.122, 0.85), // surface_container at 85% opacity
            );

            // Right accent border (colored by quality)
            draw_rectangle(panel_x + panel_w - 3.0, panel_y, 3.0, panel_h, color);

            // "LAST NOTE" label
            crate::scene::ply_fonts::draw_label(
                "LAST NOTE",
                panel_x + 12.0,
                panel_y + 20.0,
                10.0,
                Self::COLOR_ON_SURFACE_VARIANT,
            );

            // Quality text (large, colored)
            crate::scene::ply_fonts::draw_headline(
                text,
                panel_x + 12.0,
                panel_y + 55.0,
                28.0,
                color,
            );
        }
    }

    /// Render MIDI log overlay on right side
    fn render_midi_log(&self) {
        // Only show if there are recent MIDI events (placeholder for now)
        let screen_w = vw();
        let screen_h = vh();

        let log_x = screen_w - 180.0;
        let log_y = screen_h / 2.0 - 80.0;
        let log_w = 160.0;
        let log_h = 160.0;

        // Sample MIDI events (in real implementation, these would come from actual MIDI input)
        let events = [
            ("NOTE_ON 64 VEL:98", Self::COLOR_PRIMARY),
            ("NOTE_ON 67 VEL:102", Self::COLOR_SECONDARY),
            ("NOTE_OFF 64 VEL:0", Self::COLOR_PRIMARY),
            ("CC_SUSTAIN 127", Self::COLOR_TERTIARY),
        ];

        for (i, (text, color)) in events.iter().enumerate() {
            let event_y = log_y + (i as f32) * 35.0;
            let opacity = 0.9 - (i as f32) * 0.15;

            // Event background
            draw_rectangle(
                log_x,
                event_y,
                log_w,
                28.0,
                Color::new(0.0, 0.0, 0.0, 0.6 * opacity),
            );

            // Right accent border
            draw_rectangle(
                log_x + log_w - 2.0,
                event_y,
                2.0,
                28.0,
                Color::new(color.r, color.g, color.b, opacity),
            );

            // Event text
            crate::scene::ply_fonts::draw_mono(
                text,
                log_x + 8.0,
                event_y + 18.0,
                9.0,
                Color::new(color.r, color.g, color.b, opacity),
            );
        }
    }

    /// Render close button in top-right corner
    fn render_close_button(&self, mx: f32, my: f32, mouse_down: bool) {
        let screen_w = vw();
        let btn_x = screen_w - 60.0;
        let btn_y = 32.0;
        let btn_size = 40.0;

        // Button background (surface_container_highest)
        draw_rectangle(
            btn_x,
            btn_y,
            btn_size,
            btn_size,
            Self::COLOR_SURFACE_CONTAINER_HIGHEST,
        );

        // Hover effect
        if mx >= btn_x && mx <= btn_x + btn_size && my >= btn_y && my <= btn_y + btn_size {
            draw_rectangle(
                btn_x,
                btn_y,
                btn_size,
                btn_size,
                Color::new(1.0, 0.431, 0.502, 0.2),
            );
        }

        // X icon
        let icon_size = 14.0;
        let icon_x = btn_x + (btn_size - icon_size) / 2.0;
        let icon_y = btn_y + (btn_size - icon_size) / 2.0;

        draw_line(
            icon_x,
            icon_y,
            icon_x + icon_size,
            icon_y + icon_size,
            2.0,
            Self::COLOR_ON_SURFACE,
        );
        draw_line(
            icon_x + icon_size,
            icon_y,
            icon_x,
            icon_y + icon_size,
            2.0,
            Self::COLOR_ON_SURFACE,
        );
    }

    /// Handle close button click
    fn handle_close_button_click(&self, mx: f32, my: f32) -> Option<NeothesiaEvent> {
        let screen_w = vw();
        let btn_x = screen_w - 60.0;
        let btn_y = 32.0;
        let btn_size = 40.0;

        if mx >= btn_x && mx <= btn_x + btn_size && my >= btn_y && my <= btn_y + btn_size {
            Some(NeothesiaEvent::Back)
        } else {
            None
        }
    }

    fn handle_top_bar_click(
        &mut self,
        ctx: &mut Context,
        mx: f32,
        my: f32,
    ) -> Option<NeothesiaEvent> {
        let sw = vw();
        let btn_size = Self::TOP_BAR_H;

        // ── Back button ──
        if mx >= 0.0 && mx <= btn_size && my >= 0.0 && my <= btn_size {
            return Some(NeothesiaEvent::Back);
        }

        // ── Speed controls ──
        let group_w = 170.0;
        let gap = 20.0;
        let total_w = group_w * 2.0 + gap;
        let start_x = (sw - total_w) / 2.0;
        let speed_x = start_x;

        if mx >= speed_x + 50.0 && mx <= speed_x + 85.0 && my >= 3.0 && my <= 27.0 {
            self.run_disturbed = true;
            self.speed_multiplier = logic::step_speed(self.speed_multiplier, -2);
        }
        if mx >= speed_x + 135.0 && mx <= speed_x + 170.0 && my >= 3.0 && my <= 27.0 {
            self.run_disturbed = true;
            self.speed_multiplier = logic::step_speed(self.speed_multiplier, 2);
        }

        // ── Gain controls ──
        let gain_x = start_x + group_w + gap;
        if mx >= gain_x + 50.0 && mx <= gain_x + 85.0 && my >= 3.0 && my <= 27.0 {
            self.runtime_gain = (self.runtime_gain - 0.1).max(0.0);
            ctx.output_manager.connection().set_gain(self.runtime_gain);
        }
        if mx >= gain_x + 135.0 && mx <= gain_x + 170.0 && my >= 3.0 && my <= 27.0 {
            self.runtime_gain += 0.1;
            ctx.output_manager.connection().set_gain(self.runtime_gain);
        }

        // ── Right buttons ──
        let mut rx = sw;

        // Play / Pause
        rx -= btn_size;
        if mx >= rx && mx <= rx + btn_size && my >= 0.0 && my <= btn_size {
            self.paused = !self.paused;
        }

        // Looper toggle
        rx -= btn_size;
        if mx >= rx && mx <= rx + btn_size && my >= 0.0 && my <= btn_size {
            self.run_disturbed = true;
            self.looper_active = !self.looper_active;
            if self.looper_active && self.looper_start == 0.0 && self.looper_end == 0.0 {
                self.looper_start = self.playback_time.max(0.0);
                self.looper_end = (self.playback_time + 5.0).min(self.song_length);
            }
        }

        // Wait mode toggle
        rx -= btn_size;
        if mx >= rx && mx <= rx + btn_size && my >= 0.0 && my <= btn_size {
            self.run_disturbed = true;
            self.wait_mode = !self.wait_mode;
            self.song.config.wait_mode = self.wait_mode;
        }

        None
    }

    fn handle_progress_bar_click(
        &mut self,
        mx: f32,
        my: f32,
        mouse_down: bool,
        mouse_just_pressed: bool,
    ) {
        let sw = vw();
        let bar_y = Self::TOP_BAR_H;
        let bar_h = Self::PROGRESS_BAR_H;

        if !mouse_down {
            self.is_seeking = false;
            self.is_dragging_looper_start = false;
            self.is_dragging_looper_end = false;
            return;
        }

        // Check looper handle dragging
        if self.looper_active && self.song_length > 0.0 {
            let loop_start_x = (self.looper_start / self.song_length) * sw;
            let loop_end_x = (self.looper_end / self.song_length) * sw;

            if self.is_dragging_looper_start {
                let p = (mx / sw).clamp(0.0, 1.0);
                let new_time = p * self.song_length;
                if new_time < self.looper_end - 0.5 {
                    self.looper_start = new_time;
                }
                return;
            }

            if self.is_dragging_looper_end {
                let p = (mx / sw).clamp(0.0, 1.0);
                let new_time = p * self.song_length;
                if new_time > self.looper_start + 0.5 {
                    self.looper_end = new_time;
                }
                return;
            }

            // Start dragging on mouse press near handles
            if mouse_just_pressed {
                if (loop_start_x - mx).abs() < 10.0 {
                    self.is_dragging_looper_start = true;
                    return;
                }
                if (loop_end_x - mx).abs() < 10.0 {
                    self.is_dragging_looper_end = true;
                    return;
                }
            }
        }

        // Regular seek
        if my >= bar_y && my <= bar_y + bar_h {
            if mouse_just_pressed {
                self.is_seeking = true;
            }
            if self.is_seeking {
                let p = (mx / sw).clamp(0.0, 1.0);
                self.set_percentage(p);
                if let Some(waterfall) = &mut self.waterfall {
                    waterfall.update(self.playback_time);
                }
            }
        }
    }
}

impl PlyPlayingScene {
    fn update_inner(&mut self, ctx: &mut Context, delta: Duration) -> Option<NeothesiaEvent> {
        use midi_file::midly::{num::u7, MidiMessage};

        let dt = delta.as_secs_f32();
        let (mouse_x, mouse_y) = vmouse();
        let mouse_down = is_mouse_button_down(MouseButton::Left);
        let mouse_just_pressed = is_mouse_button_pressed(MouseButton::Left);

        if self.waterfall.is_none() {
            self.initialize_waterfall(ctx);
        }

        // ── Keyboard shortcuts and HUD actions ──
        let rung_locked = self.lesson.is_some();
        let mut hud = std::mem::take(&mut self.hud);
        let actions = hud.update(dt, &self.hud_view());
        self.hud = hud;
        for action in actions {
            if let Some(event) = self.apply_action(ctx, action) {
                return Some(event);
            }
        }

        // ── Close button click handling ──
        if mouse_just_pressed {
            if let Some(event) = self.handle_close_button_click(mouse_x, mouse_y) {
                if self.lesson.is_some() {
                    return Some(self.lesson_exit());
                }
                self.paused = true;
                return Some(event);
            }
        }

        // ── Song info button click handling (pause, settings) ──
        if mouse_just_pressed {
            if let Some(event) =
                self.handle_song_info_click(mouse_x, mouse_y, mouse_just_pressed, ctx)
            {
                if self.lesson.is_some() && !matches!(event, NeothesiaEvent::MidiInput { .. }) {
                    return Some(self.lesson_exit());
                }
                return Some(event);
            }
        }

        // ── Vertical timeline seek interaction ──
        if !rung_locked && (mouse_just_pressed || mouse_down) {
            self.handle_vertical_timeline_click(mouse_x, mouse_y, mouse_down, mouse_just_pressed);
        }

        // ── Playback advancement ──
        self.lumi_excuse_range = if ctx.lumi_excuse { ctx.lumi.range() } else { None };
        let excuse_range = self.lumi_excuse_range;
        let excused_range = move |n: u8| excuse_range.is_some_and(|(lo, hi)| n < lo || n > hi);
        // Notes that became out of range after a shift no longer block wait mode.
        self.waiting_for_notes.retain(|n| !excused_range(*n));
        if !self.paused && !self.is_seeking {
            let speed = self.speed_multiplier;

            // Wait mode: don't advance if we're waiting for notes
            let blocked_by_wait = if self.wait_mode {
                if let Some(waterfall) = &self.waterfall {
                    let active = match &self.lesson {
                        // Only the active hand's notes hold the song back in a lesson.
                        Some(l) => waterfall.get_active_notes_where(|n| l.play.is_scored(n)),
                        None => waterfall.get_active_notes(),
                    };
                    for (note, _) in &active {
                        if !self.waiting_for_notes.contains(note) && !excused_range(*note) {
                            self.waiting_for_notes.insert(*note);
                        }
                    }
                    !self.waiting_for_notes.is_empty()
                } else {
                    false
                }
            } else {
                false
            };

            if !blocked_by_wait {
                let effective_dt = dt * speed;
                self.playback_time += effective_dt;
            }

            // Looper: wrap around
            if self.looper_active
                && self.playback_time > self.looper_end
                && self.looper_end > self.looper_start
            {
                self.run_disturbed = true;
                self.playback_time = self.looper_start;
            }
        }


        let lesson_auto_notes = self.lesson.as_ref().map(|l| self.auto_hand_active_notes(l));
        if let Some(waterfall) = &mut self.waterfall {
            waterfall.update(self.playback_time);

            // Waterfall audio and learn mode
            if !self.paused && !self.is_seeking {
                // In a lesson the game plays only the hand the player is not playing.
                let active_notes = match lesson_auto_notes {
                    Some(auto) => auto,
                    None => waterfall.get_active_notes(),
                };
                let mut current_notes = std::collections::HashSet::new();

                // Trigger NoteOn for new active notes
                for (note, velocity) in &active_notes {
                    current_notes.insert(*note);
                    if !self.active_waterfall_notes.contains(note) {
                        self.piano_keyboard.handle_note_event(*note, *velocity);
                        let message = MidiMessage::NoteOn {
                            key: u7::new(*note),
                            vel: u7::new(*velocity),
                        };
                        ctx.output_manager
                            .connection()
                            .midi_event(0u8.into(), message);
                    }
                }

                for note in self.active_waterfall_notes.drain() {
                    if !current_notes.contains(&note) {
                        self.piano_keyboard.handle_note_event(note, 0);
                        let message = MidiMessage::NoteOff {
                            key: u7::new(note),
                            vel: u7::new(0),
                        };
                        ctx.output_manager
                            .connection()
                            .midi_event(0u8.into(), message);
                    }
                }

                self.active_waterfall_notes = current_notes;

                // Learn mode: highlight upcoming notes
                let upcoming_notes = waterfall.get_upcoming_notes(0.5);
                for note in upcoming_notes {
                    self.piano_keyboard.highlight_key(note, true);
                }
            } else {
                // Paused or seeking: the notes the game was playing must not ring on.
                Self::release_notes(&mut self.active_waterfall_notes, &mut self.piano_keyboard, ctx);
            }
        }

        self.piano_keyboard
            .set_pressure_sensitive(ctx.config.velocity_enabled());
        self.piano_keyboard.update(dt);

        // ── Piano keyboard mouse input ──
        let keyboard_y_start = vh() - 150.0;
        let is_over_keyboard = mouse_y >= keyboard_y_start;

        if is_over_keyboard {
            if mouse_down && !self.mouse_was_pressed {
                if let Some(notes) = self.piano_keyboard.handle_mouse_input(
                    Vec2::new(mouse_x, mouse_y),
                    MouseButton::Left,
                    true,
                ) {
                    for note in notes {
                        self.process_note_hit(note, 0.0);
                        let message = MidiMessage::NoteOn {
                            key: u7::new(note),
                            vel: u7::new(100),
                        };
                        ctx.output_manager
                            .play_player_note(ctx.config.touch(), 0, message);
                    }
                }
            } else if !mouse_down && self.mouse_was_pressed {
                if let Some(notes) = self.piano_keyboard.handle_mouse_input(
                    Vec2::new(mouse_x, mouse_y),
                    MouseButton::Left,
                    false,
                ) {
                    for note in notes {
                        let message = MidiMessage::NoteOff {
                            key: u7::new(note),
                            vel: u7::new(0),
                        };
                        ctx.output_manager
                            .play_player_note(ctx.config.touch(), 0, message);
                    }
                }
            } else if mouse_down && self.mouse_was_pressed {
                if let Some(notes) = self
                    .piano_keyboard
                    .handle_mouse_drag(Vec2::new(mouse_x, mouse_y))
                {
                    for note in notes {
                        let message = MidiMessage::NoteOn {
                            key: u7::new(note),
                            vel: u7::new(100),
                        };
                        ctx.output_manager
                            .play_player_note(ctx.config.touch(), 0, message);
                    }
                }
            }
        }

        self.mouse_was_pressed = mouse_down;

        self.effects.update(delta);
        self.feed_lumi(ctx);

        if !self.paused && !self.looper_active && self.playback_time >= self.song_length {
            let run = self.save_run(ctx);
            if let Some(lesson) = &self.lesson {
                let all: Vec<midi_file::MidiNote> = self
                    .song
                    .file
                    .tracks
                    .iter()
                    .flat_map(|t| t.notes.iter().cloned())
                    .collect();
                let expected = crate::scene::courses::scored_notes(
                    &all,
                    lesson.play.active,
                    lesson.play.rh_track,
                    lesson.play.lh_track,
                );
                let accuracy = crate::scene::courses::rung_accuracy(&expected, &lesson.hits, lesson.play.speed);
                return Some(NeothesiaEvent::LessonRungDone { accuracy });
            }
            let mut score_data = self.create_score_data();
            if let Some(run) = &run {
                score_data.summary = crate::scoring::run_summary::RunSummary::from_run(
                    run,
                    self.song_length,
                    self.activity.active_secs(),
                    self.settings_label(&ctx.session),
                );
            }
            return Some(NeothesiaEvent::ShowScore {
                song: self.song.clone(),
                score_data,
            });
        }

        None
    }

    /// Devices that took part in the run, for the "used" achievements.
    fn run_devices(&self, ctx: &Context) -> Vec<crate::progress::events::Feature> {
        use crate::progress::events::Feature;
        let mut v = Vec::new();
        if ctx.lumi.lights_available() {
            v.push(Feature::Lumi);
        }
        let mic = ctx
            .midi_input
            .devices()
            .iter()
            .any(|(info, settings, present)| info.id.0 == devices::MIC_ID && settings.enabled && *present);
        if mic && !self.presses.is_empty() {
            v.push(Feature::Microphone);
        }
        v
    }

    /// A run left before its end: report what was played if it was at least 30 s.
    fn report_early_exit(&mut self, ctx: &mut Context) {
        if self.run_reported {
            return;
        }
        self.run_reported = true;
        if !crate::progress::xp::counts_as_play(self.activity.active_secs()) {
            return;
        }
        let key = match (&self.lesson, &self.song.path) {
            (Some(l), _) => l.play.song_key.clone(),
            (None, Some(path)) => path.to_string_lossy().into_owned(),
            (None, None) => return,
        };
        let score = self.live_score.to_score_data();
        let hit = score.total_notes.saturating_sub(score.miss_count);
        let timed = crate::coach::recorder::run_timed(self.wait_mode, self.run_disturbed);
        let ev = crate::progress::events::partial_run_event(
            &key,
            timed,
            self.speed_multiplier,
            self.activity.active_secs(),
            score.total_notes,
            hit,
            score.max_streak,
            self.run_devices(ctx),
        );
        if let Some(ev) = crate::progress::events::report_if_played(ev) {
            ctx.progress_event(ev);
        }
    }
}

impl PlyScene for PlyPlayingScene {
    fn update(&mut self, ctx: &mut Context, delta: Duration) -> Option<NeothesiaEvent> {
        // A long stall (window drag, debugger) is not play time.
        self.activity.tick(delta.as_secs_f32().min(0.5), self.paused);
        let event = self.update_inner(ctx, delta);
        if matches!(&event, Some(e) if !matches!(e, NeothesiaEvent::MidiInput { .. })) {
            self.report_early_exit(ctx);
        }
        event
    }

    fn handle_midi_event(&mut self, channel: u8, message: &midi_file::midly::MidiMessage) {
        self.handle_midi_event_at(channel, message, 0.0);
    }

    fn handle_midi_event_at(
        &mut self,
        _channel: u8,
        message: &midi_file::midly::MidiMessage,
        time_offset_secs: f64,
    ) {
        use midi_file::midly::MidiMessage;

        log::debug!("[SCENE-MIDI] PlayingScene got: {:?}", message);

        match message {
            MidiMessage::NoteOn { key, vel } => {
                let note = key.as_int();
                self.process_note_hit(note, time_offset_secs);
                self.piano_keyboard.handle_note_event(note, vel.as_int());
            }
            MidiMessage::NoteOff { key, .. } => {
                self.piano_keyboard.handle_note_event(key.as_int(), 0);
            }
            MidiMessage::ChannelAftertouch { vel } => {
                let pressure = vel.as_int() as f32 / 127.0;
                self.piano_keyboard.set_all_keys_pressure(pressure);
            }
            MidiMessage::Aftertouch { key, vel } => {
                let pressure = vel.as_int() as f32 / 127.0;
                self.piano_keyboard.set_key_pressure(key.as_int(), pressure);
            }
            _ => {}
        }
    }

    fn render(&mut self, _ctx: &mut Context) {
        clear_background(Self::COLOR_BACKGROUND);

        let (mx, my) = vmouse();
        let mouse_down = is_mouse_button_down(MouseButton::Left);

        if let Some(waterfall) = &mut self.waterfall {
            let sw = vw();
            let sh = vh();
            waterfall.render_ply(0.0, 0.0, sw, sh);
        }
        self.piano_keyboard.render();
        let (range, shift, hint) = self.lumi_overlay;
        self.piano_keyboard.render_lumi_range(range, shift, hint);

        self.render_score_panel();
        self.render_timing_feedback();
        self.render_song_info(mx, my, mouse_down);
        self.render_vertical_timeline(mx, my, mouse_down);
        self.render_close_button(mx, my, mouse_down);
        let view = self.hud_view();
        self.hud.render(&view);
    }
}

/// PLY Freeplay Scene
pub struct PlyFreeplayScene {
    song: Option<Song>,
    piano_keyboard: PianoKeyboardRenderer,
    mouse_was_pressed: bool,
    banks: Vec<crate::sound::bank::BankEntry>,
    preset_cache: crate::sound::catalog::PresetCache,
    /// Bank file and preset that sound now.
    selected: Option<(std::path::PathBuf, (u16, u16))>,
    audio_gain: f32,
    header: Header,
    pending_nav_event: Option<NeothesiaEvent>,
    sidebar_prev_hover: bool,
    sidebar_next_hover: bool,
    sidebar_dec_hover: bool,
    sidebar_inc_hover: bool,
    sidebar_btn_y: f32,
    /// Seconds spent in Freeplay, reported to progression on leaving.
    active_secs: f32,
}

impl PlyFreeplayScene {
    pub fn new(song: Option<Song>, ctx: &mut Context) -> Self {
        let config = Config::new();
        let range = config.piano_range();
        let keyboard_range = piano_layout::KeyboardRange::new(range.clone());
        let sizing = piano_layout::Sizing::new(40.0, 120.0);
        let layout = KeyboardLayout::from_range(sizing, keyboard_range);

        let piano_keyboard = PianoKeyboardRenderer::new(layout, &config);

        let banks = crate::sound::bank::list_banks(
            crate::utils::resources::default_sf2().as_deref(),
            &crate::sound::bank::imported_dir(),
            ctx.config.synth_config.soundfont_folders(),
        );
        // Preset headers are read on workers; Previous/Next wait for them.
        let mut preset_cache = crate::sound::catalog::PresetCache::new();
        for b in &banks {
            preset_cache.request(&b.path);
        }
        let selected = ctx
            .config
            .bank_selection()
            .map(|s| (s.path.clone(), (s.bank, s.program)));
        let audio_gain = ctx.config.synth_config.audio_gain();

        Self {
            song,
            piano_keyboard,
            mouse_was_pressed: false,
            banks,
            preset_cache,
            selected,
            audio_gain,
            header: Header::for_page(NavItem::FreePlay),
            pending_nav_event: None,
            active_secs: 0.0,
            sidebar_prev_hover: false,
            sidebar_next_hover: false,
            sidebar_dec_hover: false,
            sidebar_inc_hover: false,
            sidebar_btn_y: 0.0,
        }
    }

    fn current_soundfont_name(&self) -> String {
        let Some((path, (bank, program))) = &self.selected else {
            return "Bundled piano".to_string();
        };
        let file = path
            .file_stem()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Unknown".to_string());
        let preset = match self.preset_cache.get(path) {
            Some(Ok(all)) => all
                .iter()
                .find(|p| p.bank == *bank && p.program == *program)
                .map(|p| p.name.clone()),
            _ => None,
        };
        let list = crate::sound::catalog::freeplay_list(&self.banks, &self.preset_cache);
        let pos = list.iter().position(|(p, _)| p == path);
        match (preset, pos) {
            (Some(p), Some(i)) => format!("{file}: {p} ({} of {})", i + 1, list.len()),
            (Some(p), None) => format!("{file}: {p}"),
            _ => file,
        }
    }

    fn step_soundfont(&mut self, delta: i32, ctx: &mut Context) {
        let list = crate::sound::catalog::freeplay_list(&self.banks, &self.preset_cache);
        let current = self.selected.as_ref().map(|(p, _)| p.as_path());
        let Some((path, (bank, program))) = crate::sound::catalog::walk_banks(&list, current, delta)
        else {
            return;
        };
        if !ctx.output_manager.is_synth_output() {
            log::warn!("Sound bank switching only available with synth output");
            return;
        }
        ctx.config
            .set_bank_selection(neothesia_core::config::BankSelectionV1 {
                path: path.clone(),
                bank,
                program,
            });
        let _ = ctx.config.save();
        ctx.output_manager.sync_from_config(&ctx.config);
        self.selected = Some((path, (bank, program)));
    }

    fn previous_soundfont(&mut self, ctx: &mut Context) {
        self.step_soundfont(-1, ctx);
    }

    fn next_soundfont(&mut self, ctx: &mut Context) {
        self.step_soundfont(1, ctx);
    }

    fn decrease_audio_gain(&mut self, ctx: &mut Context) {
        self.audio_gain = (self.audio_gain - 0.1).max(0.0);
        ctx.config.synth_config.set_audio_gain(self.audio_gain);
        ctx.output_manager.connection().set_gain(self.audio_gain);
        let _ = ctx.config.save();
    }

    fn increase_audio_gain(&mut self, ctx: &mut Context) {
        self.audio_gain = self.audio_gain + 0.1;
        ctx.config.synth_config.set_audio_gain(self.audio_gain);
        ctx.output_manager.connection().set_gain(self.audio_gain);
        let _ = ctx.config.save();
    }

    fn render_freeplay_sidebar(&mut self, mx: f32, my: f32, mouse_pressed: bool) {
        let screen_h = vh();
        let sidebar_w = SIDEBAR_WIDTH;
        let top_offset = self.header.height;
        let (bg_r, bg_g, bg_b) = colors::to_normalized(colors::SURFACE_CONTAINER_LOW);
        draw_rectangle(
            0.0,
            top_offset,
            sidebar_w,
            screen_h - top_offset,
            Color::new(bg_r, bg_g, bg_b, 1.0),
        );
        let (border_r, border_g, border_b) = colors::to_normalized(colors::OUTLINE_VARIANT);
        draw_rectangle(
            sidebar_w - 1.0,
            top_offset,
            1.0,
            screen_h - top_offset,
            Color::new(border_r, border_g, border_b, 0.1),
        );
        use crate::scene::ply_fonts;
        let cx = spacing::LG;
        let mut cy = top_offset + spacing::XL + 20.0;
        let (title_r, title_g, title_b) = colors::to_normalized(colors::ON_SURFACE);
        ply_fonts::draw_headline(
            "Free Play",
            cx,
            cy,
            18.0,
            Color::new(title_r, title_g, title_b, 1.0),
        );
        cy += 24.0;
        if let Some(ref song) = self.song {
            let (sub_r, sub_g, sub_b) = colors::to_normalized(colors::ON_SURFACE_VARIANT);
            let name = &song.file.name;
            let display = if name.len() > 24 {
                format!("{}...", &name[..21])
            } else {
                name.clone()
            };
            ply_fonts::draw_body(&display, cx, cy, 12.0, Color::new(sub_r, sub_g, sub_b, 1.0));
        }
        cy += 28.0;
        let (div_r, div_g, div_b) = colors::to_normalized(colors::OUTLINE_VARIANT);
        draw_rectangle(
            spacing::SM,
            cy,
            sidebar_w - spacing::LG,
            1.0,
            Color::new(div_r, div_g, div_b, 0.2),
        );
        cy += spacing::LG;
        let (sec_r, sec_g, sec_b) = colors::to_normalized(colors::ON_SURFACE_VARIANT);
        ply_fonts::draw_label(
            "SOUNDFONT",
            cx,
            cy,
            10.0,
            Color::new(sec_r, sec_g, sec_b, 0.7),
        );
        cy += 20.0;
        let sf_name = self.current_soundfont_name();
        let (val_r, val_g, val_b) = colors::to_normalized(colors::ON_SURFACE);
        ply_fonts::draw_body(&sf_name, cx, cy, 12.0, Color::new(val_r, val_g, val_b, 1.0));
        cy += 24.0;
        let btn_w = 100.0;
        let btn_h = 28.0;
        let btn_gap = 8.0;
        let (btn_r, btn_g, btn_b) = colors::to_normalized(colors::SURFACE_CONTAINER_HIGHEST);
        let prev_x = cx;
        let prev_hover = mx >= prev_x && mx <= prev_x + btn_w && my >= cy && my <= cy + btn_h;
        draw_rectangle(
            prev_x,
            cy,
            btn_w,
            btn_h,
            Color::new(btn_r, btn_g, btn_b, if prev_hover { 1.0 } else { 0.7 }),
        );
        let (pbtn_r, pbtn_g, pbtn_b) = colors::to_normalized(colors::ON_SURFACE);
        let prev_label = "\u{25C0} Prev";
        let prev_tw = measure_text(prev_label, ply_fonts::body_font(), 11, 1.0).width;
        ply_fonts::draw_body(
            prev_label,
            prev_x + (btn_w - prev_tw) / 2.0,
            cy + 19.0,
            11.0,
            Color::new(pbtn_r, pbtn_g, pbtn_b, 1.0),
        );
        let next_x = cx + btn_w + btn_gap;
        let next_hover = mx >= next_x && mx <= next_x + btn_w && my >= cy && my <= cy + btn_h;
        draw_rectangle(
            next_x,
            cy,
            btn_w,
            btn_h,
            Color::new(btn_r, btn_g, btn_b, if next_hover { 1.0 } else { 0.7 }),
        );
        let next_label = "Next \u{25B6}";
        let next_tw = measure_text(next_label, ply_fonts::body_font(), 11, 1.0).width;
        ply_fonts::draw_body(
            next_label,
            next_x + (btn_w - next_tw) / 2.0,
            cy + 19.0,
            11.0,
            Color::new(pbtn_r, pbtn_g, pbtn_b, 1.0),
        );
        cy += btn_h + spacing::LG;
        draw_rectangle(
            spacing::SM,
            cy,
            sidebar_w - spacing::LG,
            1.0,
            Color::new(div_r, div_g, div_b, 0.2),
        );
        cy += spacing::LG;
        ply_fonts::draw_label(
            "AUDIO GAIN",
            cx,
            cy,
            10.0,
            Color::new(sec_r, sec_g, sec_b, 0.7),
        );
        cy += 20.0;
        let gain_text = format!("{:.0}%", self.audio_gain * 100.0);
        ply_fonts::draw_headline(
            &gain_text,
            cx,
            cy,
            24.0,
            Color::new(val_r, val_g, val_b, 1.0),
        );
        cy += 32.0;
        let gain_btn_w = 100.0;
        let dec_x = cx;
        let dec_hover = mx >= dec_x && mx <= dec_x + gain_btn_w && my >= cy && my <= cy + btn_h;
        draw_rectangle(
            dec_x,
            cy,
            gain_btn_w,
            btn_h,
            Color::new(btn_r, btn_g, btn_b, if dec_hover { 1.0 } else { 0.7 }),
        );
        let dec_label = "\u{2212} Volume";
        let dec_tw = measure_text(dec_label, ply_fonts::body_font(), 11, 1.0).width;
        ply_fonts::draw_body(
            dec_label,
            dec_x + (gain_btn_w - dec_tw) / 2.0,
            cy + 19.0,
            11.0,
            Color::new(pbtn_r, pbtn_g, pbtn_b, 1.0),
        );
        let inc_x = cx + gain_btn_w + btn_gap;
        let inc_hover = mx >= inc_x && mx <= inc_x + gain_btn_w && my >= cy && my <= cy + btn_h;
        draw_rectangle(
            inc_x,
            cy,
            gain_btn_w,
            btn_h,
            Color::new(btn_r, btn_g, btn_b, if inc_hover { 1.0 } else { 0.7 }),
        );
        let inc_label = "+ Volume";
        let inc_tw = measure_text(inc_label, ply_fonts::body_font(), 11, 1.0).width;
        ply_fonts::draw_body(
            inc_label,
            inc_x + (gain_btn_w - inc_tw) / 2.0,
            cy + 19.0,
            11.0,
            Color::new(pbtn_r, pbtn_g, pbtn_b, 1.0),
        );
        self.sidebar_prev_hover = prev_hover;
        self.sidebar_next_hover = next_hover;
        self.sidebar_dec_hover = dec_hover;
        self.sidebar_inc_hover = inc_hover;
        self.sidebar_btn_y = cy;
    }
}
impl PlyFreeplayScene {
    fn update_inner(&mut self, ctx: &mut Context, delta: Duration) -> Option<NeothesiaEvent> {
        use midi_file::midly::MidiMessage;

        self.preset_cache.poll();

        if let Some(event) = self.pending_nav_event.take() {
            return Some(event);
        }

        let dt = delta.as_secs_f32();
        let (mouse_x, mouse_y) = vmouse();
        let mouse_down = is_mouse_button_down(MouseButton::Left);
        let mouse_just_pressed = is_mouse_button_pressed(MouseButton::Left);

        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::Back);
        }

        if mouse_just_pressed {
            if self.sidebar_prev_hover {
                self.previous_soundfont(ctx);
            }
            if self.sidebar_next_hover {
                self.next_soundfont(ctx);
            }
            if self.sidebar_dec_hover {
                self.decrease_audio_gain(ctx);
            }
            if self.sidebar_inc_hover {
                self.increase_audio_gain(ctx);
            }
        }

        let content_x = SIDEBAR_WIDTH;
        let is_over_keyboard = mouse_x >= content_x && mouse_y >= self.header.height;

        if is_over_keyboard {
            if mouse_down && !self.mouse_was_pressed {
                if let Some(notes) = self.piano_keyboard.handle_mouse_input(
                    Vec2::new(mouse_x, mouse_y),
                    MouseButton::Left,
                    true,
                ) {
                    for note in notes {
                        let message = MidiMessage::NoteOn {
                            key: midi_file::midly::num::u7::new(note),
                            vel: midi_file::midly::num::u7::new(100),
                        };
                        ctx.output_manager
                            .play_player_note(ctx.config.touch(), 0, message);
                    }
                }
            } else if !mouse_down && self.mouse_was_pressed {
                if let Some(notes) = self.piano_keyboard.handle_mouse_input(
                    Vec2::new(mouse_x, mouse_y),
                    MouseButton::Left,
                    false,
                ) {
                    for note in notes {
                        let message = MidiMessage::NoteOff {
                            key: midi_file::midly::num::u7::new(note),
                            vel: midi_file::midly::num::u7::new(0),
                        };
                        ctx.output_manager
                            .play_player_note(ctx.config.touch(), 0, message);
                    }
                }
            } else if mouse_down && self.mouse_was_pressed {
                if let Some(notes) = self
                    .piano_keyboard
                    .handle_mouse_drag(Vec2::new(mouse_x, mouse_y))
                {
                    for note in notes {
                        let message = MidiMessage::NoteOn {
                            key: midi_file::midly::num::u7::new(note),
                            vel: midi_file::midly::num::u7::new(100),
                        };
                        ctx.output_manager
                            .play_player_note(ctx.config.touch(), 0, message);
                    }
                }
            }
        }

        self.mouse_was_pressed = mouse_down;
        self.piano_keyboard
            .set_pressure_sensitive(ctx.config.velocity_enabled());
        self.piano_keyboard.update(dt);
        None
    }

    /// Shows the player's keys on the on-screen keyboard. Called by the `PlyScene`
    /// impl below; it must stay wired there or Free Play ignores the keyboard.
    fn on_midi(&mut self, message: &midi_file::midly::MidiMessage) {
        use midi_file::midly::MidiMessage;
        log::debug!("[SCENE-MIDI] FreeplayScene got: {:?}", message);
        match message {
            MidiMessage::NoteOn { key, vel } => {
                self.piano_keyboard
                    .handle_note_event(key.as_int(), vel.as_int());
            }
            MidiMessage::NoteOff { key, .. } => {
                self.piano_keyboard.handle_note_event(key.as_int(), 0);
            }
            MidiMessage::ChannelAftertouch { vel } => {
                let pressure = vel.as_int() as f32 / 127.0;
                self.piano_keyboard.set_all_keys_pressure(pressure);
            }
            MidiMessage::Aftertouch { key, vel } => {
                let pressure = vel.as_int() as f32 / 127.0;
                self.piano_keyboard.set_key_pressure(key.as_int(), pressure);
            }
            _ => {}
        }
    }
}

impl PlyScene for PlyFreeplayScene {
    fn route(&self) -> Option<crate::nav::Route> {
        Some(crate::nav::Route::FreePlay(self.song.clone().map(Box::new)))
    }

    fn handle_midi_event(&mut self, _channel: u8, message: &midi_file::midly::MidiMessage) {
        self.on_midi(message);
    }

    fn update(&mut self, ctx: &mut Context, delta: Duration) -> Option<NeothesiaEvent> {
        self.active_secs += delta.as_secs_f32().min(0.5);
        let event = self.update_inner(ctx, delta);
        if matches!(&event, Some(e) if !matches!(e, NeothesiaEvent::MidiInput { .. }))
            && self.active_secs >= 1.0
        {
            let secs = std::mem::take(&mut self.active_secs);
            ctx.progress_event(crate::progress::events::ProgressEvent::Used {
                feature: crate::progress::events::Feature::Freeplay,
                secs,
            });
        }
        event
    }

    fn render(&mut self, _ctx: &mut Context) {
        clear_background(Color::new(0.055, 0.055, 0.075, 1.0));
        let screen_w = vw();
        let screen_h = vh();
        let (mx, my) = vmouse();
        let mouse_pressed = is_mouse_button_pressed(MouseButton::Left);
        let header_h = 64.0;
        let content_x = SIDEBAR_WIDTH;
        let content_w = screen_w - SIDEBAR_WIDTH;
        let content_h = screen_h - header_h;
        let kb_h = content_h * 0.2;
        let kb_y = header_h + content_h - kb_h - 20.0;
        let kb_w = content_w * 0.95;
        let kb_x = content_x + (content_w - kb_w) / 2.0;
        self.piano_keyboard
            .set_position_and_size(kb_x, kb_y, kb_w, kb_h);
        self.piano_keyboard.render();
        self.render_freeplay_sidebar(mx, my, mouse_pressed);
        if let Some(event) = self.header.render_nav(mx, my, mouse_pressed, self.song.clone()) {
            self.pending_nav_event = Some(event);
        }
    }
}

fn format_score_display(score: u64) -> String {
    let s = score.to_string();
    let mut result = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            result.push(',');
        }
        result.push(c);
    }
    format!("Score: {}", result.chars().rev().collect::<String>())
}

/// PLY Score Scene
pub struct PlyScoreScene {
    song: Song,
    score_data: crate::scoring_data::ScoreData,
    /// Coach advice, computed once on the first frame; `None` hides the panel.
    panel: Option<crate::scene::coach_panel::CoachPanel>,
    panel_loaded: bool,
    pending: Option<NeothesiaEvent>,
    /// XP earned by the run (label, xp) and the progression notes worth a line (challenges,
    /// level-ups, achievements).
    xp_lines: Vec<(String, u32)>,
    progress_notes: Vec<String>,
    /// Level, XP into the level, level cost.
    level_bar: Option<(u32, u32, u32)>,
    header: Header,
    /// Comparison with the best earlier score of this song.
    vs_best: crate::scoring::run_summary::VsBest,
}

impl PlyScoreScene {
    pub fn new(song: Song, score_data: crate::scoring_data::ScoreData) -> Self {
        Self {
            song,
            score_data,
            panel: None,
            panel_loaded: false,
            pending: None,
            xp_lines: Vec::new(),
            progress_notes: Vec::new(),
            level_bar: None,
            header: Header::with_back(NavItem::Library),
            vs_best: crate::scoring::run_summary::VsBest::FirstRun,
        }
    }

    /// The best earlier score of this song (`None`: first run).
    pub fn set_previous_best(&mut self, best: Option<u64>) {
        self.vs_best = crate::scoring::run_summary::VsBest::new(self.score_data.score, best);
    }

    /// Top of the score content, below the shared header.
    const TOP: f32 = 124.0;

    /// Show what progression awarded for the run that just ended.
    pub fn set_progress(
        &mut self,
        rewards: Vec<crate::progress::engine::Reward>,
        snapshot: Option<crate::progress::engine::ProfileSnapshot>,
    ) {
        use crate::progress::engine::Reward;
        for r in &rewards {
            match r {
                Reward::Xp(line) => match self.xp_lines.iter_mut().find(|(l, _)| *l == line.label) {
                    Some((_, xp)) => *xp += line.xp,
                    None => self.xp_lines.push((line.label.clone(), line.xp)),
                },
                other => {
                    if let Some(text) = crate::progress::toasts::toast_text(other) {
                        self.progress_notes.push(text);
                    }
                }
            }
        }
        self.level_bar = snapshot.map(|s| (s.level, s.xp_into_level, s.level_cost));
    }

    /// Build the coach panel from the recorded runs (once).
    fn load_coach_panel(&mut self, ctx: &mut Context) {
        self.panel_loaded = true;
        let Some(path) = self.song.path.clone() else {
            return;
        };
        let bars = crate::coach::bars::BarMap::from_file(&self.song.file);
        let key = path.to_string_lossy().into_owned();
        let courses = crate::scene::courses::load_all_courses();
        let advice = crate::coach::advice::song_advice(&ctx.song_library_db, &key, &bars, &courses);
        self.report_analysis(ctx, &key, &bars, &advice);
        self.panel = crate::scene::coach_panel::CoachPanel::new(&advice, &courses);
    }

    /// Tell progression what the analysis found: the weak techniques (for "no longer weak"),
    /// the flagged passages, and any flagged passage that has since improved.
    fn report_analysis(
        &self,
        ctx: &mut Context,
        key: &str,
        bars: &crate::coach::bars::BarMap,
        advice: &crate::coach::advice::Advice,
    ) {
        let now = crate::progress::clock_now().0;
        let Some(engine) = ctx.progress.as_mut() else {
            return;
        };
        let tags: Vec<String> = advice.techniques.iter().map(|t| t.tag.tag.to_string()).collect();
        let rewards = engine.record_weak_tags(&tags, self.score_data.total_notes as u32, now);
        for s in &advice.sections {
            engine.flag_section(key, (s.first_bar, s.last_bar), s.error_rate);
        }
        let flagged = engine.flagged_sections(key);
        let mut improved = Vec::new();
        if !flagged.is_empty() {
            let runs = ctx.song_library_db.recent_runs(key, 20).unwrap_or_default();
            for (section, first_rate) in flagged {
                let trend = crate::coach::analysis::section_trend(&runs, bars, section);
                if crate::progress::events::section_improved(first_rate, &trend) {
                    engine.clear_flag(key, section);
                    improved.push(section);
                }
            }
        }
        ctx.take_rewards(rewards);
        for section in improved {
            ctx.progress_event(crate::progress::events::ProgressEvent::SectionImproved {
                song_key: key.to_string(),
                section,
            });
        }
    }

    pub fn from_live_score(song: Song, live_score: &crate::scoring::LiveScoreTracker) -> Self {
        let result = live_score.to_score_data();

        Self {
            song,
            panel: None,
            panel_loaded: false,
            pending: None,
            xp_lines: Vec::new(),
            progress_notes: Vec::new(),
            level_bar: None,
            header: Header::with_back(NavItem::Library),
            vs_best: crate::scoring::run_summary::VsBest::FirstRun,
            score_data: crate::scoring_data::ScoreData {
                total_notes: result.total_notes as usize,
                correct_notes: (result.total_notes - result.miss_count) as usize,
                missed_notes: result.miss_count as usize,
                too_early: 0,
                too_late: 0,
                on_time: (result.perfect_count + result.good_count + result.okay_count) as usize,
                accuracy: result.accuracy,
                grade: result.grade().to_string(),
                stars: result.stars.count(),
                max_streak: result.max_streak,
                score: result.score,
                perfect_count: result.perfect_count,
                good_count: result.good_count,
                okay_count: result.okay_count,
                summary: Default::default(),
            },
        }
    }

    /// Draw text with headline font (Space Grotesk) - delegates to shared module
    fn draw_headline(&self, text: &str, x: f32, y: f32, size: f32, color: Color) {
        crate::scene::ply_fonts::draw_headline(text, x, y, size, color);
    }

    /// Draw text with body font (Inter) - delegates to shared module
    fn draw_body(&self, text: &str, x: f32, y: f32, size: f32, color: Color) {
        crate::scene::ply_fonts::draw_body(text, x, y, size, color);
    }

    /// Calculate grade from accuracy
    fn grade(&self) -> &str {
        &self.score_data.grade
    }

    /// Get grade color (purple for high grades)
    fn grade_color(&self) -> Color {
        match self.score_data.grade.as_str() {
            "S" => Color::from_rgba(219, 144, 255, 255), // primary #db90ff
            "A" | "A+" => Color::from_rgba(219, 144, 255, 255),
            "B" => Color::from_rgba(95, 158, 255, 255), // secondary
            "C" => Color::from_rgba(100, 200, 120, 255),
            "D" => Color::from_rgba(220, 160, 80, 255),
            _ => Color::from_rgba(255, 110, 128, 255), // tertiary
        }
    }

    /// Draw a glassmorphism-style card with rounded corners
    fn draw_glass_card(x: f32, y: f32, w: f32, h: f32, color: &Color) {
        use crate::gfx::prelude::*;

        let border_radius = 12.0;

        // Draw rounded rectangle background
        draw_rectangle(x + border_radius, y, w - 2.0 * border_radius, h, *color);
        draw_rectangle(x, y + border_radius, w, h - 2.0 * border_radius, *color);

        // Draw corner circles to complete rounded shape
        draw_circle(x + border_radius, y + border_radius, border_radius, *color);
        draw_circle(
            x + w - border_radius,
            y + border_radius,
            border_radius,
            *color,
        );
        draw_circle(
            x + border_radius,
            y + h - border_radius,
            border_radius,
            *color,
        );
        draw_circle(
            x + w - border_radius,
            y + h - border_radius,
            border_radius,
            *color,
        );
    }

    /// Draw an accuracy progress bar
    fn draw_accuracy_bar(x: f32, y: f32, w: f32, h: f32, pct: f32, color: &Color) {
        // Background
        draw_rectangle(x, y, w, h, Color::from_rgba(37, 37, 44, 255));
        // Fill
        draw_rectangle(x, y, w * pct.min(1.0), h, *color);
    }

    /// Check if mouse is in a rectangle
    fn is_mouse_in_rect(x: f32, y: f32, w: f32, h: f32) -> bool {
        let (mx, my) = vmouse();
        mx >= x && mx <= x + w && my >= y && my <= y + h
    }
}

impl PlyScene for PlyScoreScene {
    fn update(&mut self, ctx: &mut Context, _delta: Duration) -> Option<NeothesiaEvent> {
        use crate::gfx::prelude::*;

        if !self.panel_loaded {
            self.load_coach_panel(ctx);
        }
        if let Some(event) = self.pending.take() {
            return Some(event);
        }

        // Keyboard shortcuts
        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::Back);
        }
        if is_key_pressed(KeyCode::Enter) {
            return Some(NeothesiaEvent::ShowSongLibrary(None));
        }

        if is_key_pressed(KeyCode::R) {
            return Some(NeothesiaEvent::StartSession {
                song: self.song.clone(),
                config: ctx.session.clone(),
            });
        }

        // Mouse click handling
        if is_mouse_button_pressed(MouseButton::Left) {
            let screen_w = vw();
            let margin = 40.0;
            let content_w = (screen_w - margin * 2.0).min(1200.0);
            let content_x = (screen_w - content_w) / 2.0;

            // Right column buttons
            let right_col_w = content_w * 0.25;
            let right_x = content_x + content_w * 0.35 + 16.0 + content_w * 0.40 + 16.0;

            let main_y = Self::TOP + 140.0; // header_y + 140.0
            let timeline_h = 200.0;
            let btn_y = main_y + timeline_h + 16.0;
            let btn_h = 48.0;
            let btn_gap = 12.0;

            // PLAY AGAIN button
            if Self::is_mouse_in_rect(right_x, btn_y, right_col_w, btn_h) {
                return Some(NeothesiaEvent::StartSession {
                    song: self.song.clone(),
                    config: ctx.session.clone(),
                });
            }

            // NEXT SONG button
            let next_y = btn_y + btn_h + btn_gap;
            if Self::is_mouse_in_rect(right_x, next_y, right_col_w, btn_h) {
                return Some(NeothesiaEvent::ShowSongLibrary(None));
            }

            // VIEW REPLAY button (same as PLAY AGAIN)
            let replay_y = next_y + btn_h + btn_gap;
            if Self::is_mouse_in_rect(right_x, replay_y, right_col_w, 40.0) {
                return Some(NeothesiaEvent::StartSession {
                    song: self.song.clone(),
                    config: ctx.session.clone(),
                });
            }
        }

        None
    }

    fn render(&mut self, _ctx: &mut Context) {
        use crate::gfx::prelude::*;

        // Sonic Obsidian Design System Colors
        let bg_color = Color::from_rgba(14, 14, 19, 255); // #0e0e13
        let surface_low = Color::from_rgba(19, 19, 24, 255); // #131318
        let surface = Color::from_rgba(25, 25, 31, 255); // #19191f
        let surface_high = Color::from_rgba(37, 37, 44, 255); // #25252c
        let surface_bright = Color::from_rgba(44, 43, 51, 255); // #2c2b33

        let primary = Color::from_rgba(219, 144, 255, 255); // #db90ff
        let primary_dim = Color::from_rgba(210, 119, 255, 255); // #d277ff
        let secondary = Color::from_rgba(95, 158, 255, 255); // #5f9eff
        let tertiary = Color::from_rgba(255, 110, 128, 255); // #ff6e80

        let on_surface = Color::from_rgba(248, 245, 253, 255); // #f8f5fd
        let on_surface_var = Color::from_rgba(172, 170, 177, 255); // #acaab1
        let error = Color::from_rgba(255, 110, 132, 255); // #ff6e84

        clear_background(bg_color);

        let screen_w = vw();
        let screen_h = vh();

        // Layout constants
        let margin = 40.0;
        let card_gap = 16.0;
        let content_w = (screen_w - margin * 2.0).min(1200.0);
        let content_x = (screen_w - content_w) / 2.0;

        // Header section
        let header_y = Self::TOP;

        // "PERFORMANCE COMPLETE" label (Space Grotesk - headline)
        self.draw_body(
            "PERFORMANCE COMPLETE",
            content_x + content_w / 2.0 - 130.0,
            header_y,
            14.0,
            primary,
        );

        // Song title and the session it was played with
        let title = crate::scoring::run_summary::song_title(&self.song.file.name);
        crate::scene::ply_fonts::draw_headline_centered(title, content_x + content_w / 2.0, header_y + 50.0, 48.0, on_surface);
        crate::scene::ply_fonts::draw_body_centered(
            &self.score_data.summary.settings,
            content_x + content_w / 2.0,
            header_y + 90.0,
            18.0,
            on_surface_var,
        );

        // Main content area starts here
        let main_y = header_y + 140.0;
        let card_h = 200.0;

        // === LEFT COLUMN: Grade Card + VS Personal Best ===
        let left_col_w = content_w * 0.35;
        let left_x = content_x;

        // Grade Card
        Self::draw_glass_card(left_x, main_y, left_col_w, card_h, &surface_high);

        // Grade display (A+) - Space Grotesk headline
        let grade_color = self.grade_color();
        crate::scene::ply_fonts::draw_headline_centered(
            self.grade(),
            left_x + left_col_w / 2.0,
            main_y + 60.0,
            64.0,
            grade_color,
        );

        // Score - Space Grotesk headline
        let score_str = format_score_display(self.score_data.score);
        self.draw_headline(
            &score_str,
            left_x + left_col_w / 2.0 - (score_str.len() as f32 * 8.0),
            main_y + 110.0,
            28.0,
            on_surface,
        );
        // TOTAL SCORE - Inter body (uppercase label)
        self.draw_body(
            "TOTAL SCORE",
            left_x + left_col_w / 2.0 - 50.0,
            main_y + 135.0,
            12.0,
            on_surface_var,
        );

        // NEW PERSONAL BEST badge
        if self.vs_best.is_new_best(self.score_data.score) {
            let badge_w = 160.0;
            let badge_x = left_x + left_col_w / 2.0 - badge_w / 2.0;
            let badge_y = main_y + 155.0;
            draw_rectangle(
                badge_x,
                badge_y,
                badge_w,
                24.0,
                Color::from_rgba(219, 144, 255, 40),
            );
            draw_rectangle_lines(
                badge_x,
                badge_y,
                badge_w,
                24.0,
                1.0,
                Color::from_rgba(219, 144, 255, 80),
            );
            self.draw_body(
                "NEW PERSONAL BEST!",
                badge_x + 12.0,
                badge_y + 16.0,
                10.0,
                primary,
            );
        }

        // VS Personal Best Card
        let vs_card_y = main_y + card_h + card_gap;
        let vs_card_h = 80.0;
        Self::draw_glass_card(left_x, vs_card_y, left_col_w, vs_card_h, &surface_high);

        self.draw_body(
            "VS PERSONAL BEST",
            left_x + 20.0,
            vs_card_y + 25.0,
            10.0,
            on_surface_var,
        );
        let vs_color = match self.vs_best {
            crate::scoring::run_summary::VsBest::Delta(d) if d < 0 => error,
            _ => secondary,
        };
        self.draw_headline(&self.vs_best.text(), left_x + 20.0, vs_card_y + 55.0, 20.0, vs_color);

        // XP earned this run
        if !self.xp_lines.is_empty() || !self.progress_notes.is_empty() {
            let xp_y = vs_card_y + vs_card_h + card_gap;
            let xp_h = (screen_h - xp_y - 20.0).max(60.0);
            Self::draw_glass_card(left_x, xp_y, left_col_w, xp_h, &surface_high);
            let total: u32 = self.xp_lines.iter().map(|(_, xp)| xp).sum();
            self.draw_body("XP EARNED", left_x + 20.0, xp_y + 22.0, 10.0, on_surface_var);
            self.draw_headline(&format!("+{total} XP"), left_x + left_col_w - 130.0, xp_y + 26.0, 20.0, primary);
            let mut ly = xp_y + 46.0;
            for (label, xp) in self.xp_lines.iter().take(4) {
                self.draw_body(&format!("{label}  +{xp}"), left_x + 20.0, ly, 12.0, on_surface);
                ly += 16.0;
            }
            for note in self.progress_notes.iter().take(3) {
                self.draw_body(note, left_x + 20.0, ly, 12.0, secondary);
                ly += 16.0;
            }
            if let Some((level, into, cost)) = self.level_bar {
                let bar_y = (xp_y + xp_h - 22.0).max(ly);
                draw_rectangle(left_x + 20.0, bar_y, left_col_w - 40.0, 6.0, Color::from_rgba(37, 37, 44, 255));
                draw_rectangle(
                    left_x + 20.0,
                    bar_y,
                    (left_col_w - 40.0) * (into as f32 / cost.max(1) as f32).clamp(0.0, 1.0),
                    6.0,
                    primary,
                );
                self.draw_body(&format!("Level {level}"), left_x + 20.0, bar_y - 6.0, 10.0, on_surface_var);
            }
        }

        // === CENTER COLUMN: Accuracy Breakdown + Stats ===
        let center_col_w = content_w * 0.40;
        let center_x = left_x + left_col_w + card_gap;

        // Accuracy Breakdown Card
        let acc_card_h = 200.0;
        Self::draw_glass_card(center_x, main_y, center_col_w, acc_card_h, &surface_high);

        self.draw_body(
            "ACCURACY BREAKDOWN",
            center_x + 20.0,
            main_y + 25.0,
            10.0,
            on_surface_var,
        );

        // Progress bars for accuracy categories
        let bar_start_y = main_y + 50.0;
        let bar_h = 8.0;
        let bar_gap = 35.0;
        let total = self.score_data.total_notes as f32;

        let perfect_pct = if total > 0.0 {
            self.score_data.perfect_count as f32 / total
        } else {
            0.0
        };
        let good_pct = if total > 0.0 {
            self.score_data.good_count as f32 / total
        } else {
            0.0
        };
        let okay_pct = if total > 0.0 {
            self.score_data.okay_count as f32 / total
        } else {
            0.0
        };
        let miss_pct = if total > 0.0 {
            self.score_data.missed_notes as f32 / total
        } else {
            0.0
        };

        // Perfect bar
        Self::draw_accuracy_bar(
            center_x + 20.0,
            bar_start_y,
            center_col_w - 120.0,
            bar_h,
            perfect_pct,
            &primary,
        );
        self.draw_body(
            "Perfect",
            center_x + center_col_w - 90.0,
            bar_start_y + 8.0,
            12.0,
            on_surface,
        );
        self.draw_headline(
            &self.score_data.perfect_count.to_string(),
            center_x + center_col_w - 30.0,
            bar_start_y + 8.0,
            12.0,
            primary,
        );

        // Great/Good bar
        Self::draw_accuracy_bar(
            center_x + 20.0,
            bar_start_y + bar_gap,
            center_col_w - 120.0,
            bar_h,
            good_pct,
            &secondary,
        );
        self.draw_body(
            "Great",
            center_x + center_col_w - 90.0,
            bar_start_y + bar_gap + 8.0,
            12.0,
            on_surface,
        );
        self.draw_headline(
            &self.score_data.good_count.to_string(),
            center_x + center_col_w - 30.0,
            bar_start_y + bar_gap + 8.0,
            12.0,
            secondary,
        );

        // Good/Okay bar
        Self::draw_accuracy_bar(
            center_x + 20.0,
            bar_start_y + bar_gap * 2.0,
            center_col_w - 120.0,
            bar_h,
            okay_pct,
            &on_surface_var,
        );
        self.draw_body(
            "Good",
            center_x + center_col_w - 90.0,
            bar_start_y + bar_gap * 2.0 + 8.0,
            12.0,
            on_surface,
        );
        self.draw_headline(
            &self.score_data.okay_count.to_string(),
            center_x + center_col_w - 30.0,
            bar_start_y + bar_gap * 2.0 + 8.0,
            12.0,
            on_surface_var,
        );

        // Miss bar
        Self::draw_accuracy_bar(
            center_x + 20.0,
            bar_start_y + bar_gap * 3.0,
            center_col_w - 120.0,
            bar_h,
            miss_pct,
            &error,
        );
        self.draw_body(
            "Miss",
            center_x + center_col_w - 90.0,
            bar_start_y + bar_gap * 3.0 + 8.0,
            12.0,
            on_surface,
        );
        self.draw_headline(
            &self.score_data.missed_notes.to_string(),
            center_x + center_col_w - 30.0,
            bar_start_y + bar_gap * 3.0 + 8.0,
            12.0,
            error,
        );

        // Stats row (MAX STREAK + MAX COMBO)
        let stats_y = main_y + acc_card_h + card_gap;
        let stats_h = 80.0;
        let stats_half_w = (center_col_w - card_gap) / 2.0;

        // MAX STREAK card
        Self::draw_glass_card(center_x, stats_y, stats_half_w, stats_h, &surface_high);
        self.draw_body(
            "MAX STREAK",
            center_x + stats_half_w / 2.0 - 45.0,
            stats_y + 25.0,
            10.0,
            on_surface_var,
        );
        self.draw_headline(
            &format!("x{}", self.score_data.max_streak),
            center_x + stats_half_w / 2.0 - 25.0,
            stats_y + 60.0,
            24.0,
            primary,
        );

        // MAX COMBO card
        Self::draw_glass_card(
            center_x + stats_half_w + card_gap,
            stats_y,
            stats_half_w,
            stats_h,
            &surface_high,
        );
        let acc_cx = center_x + stats_half_w + card_gap + stats_half_w / 2.0;
        crate::scene::ply_fonts::draw_body_centered("ACCURACY", acc_cx, stats_y + 25.0, 10.0, on_surface_var);
        crate::scene::ply_fonts::draw_headline_centered(
            &format!("{:.0} %", self.score_data.accuracy),
            acc_cx,
            stats_y + 60.0,
            24.0,
            tertiary,
        );

        // === RIGHT COLUMN: Timeline + Actions ===
        let right_col_w = content_w * 0.25;
        let right_x = center_x + center_col_w + card_gap;

        // Accuracy Timeline Card
        let timeline_h = 200.0;
        Self::draw_glass_card(right_x, main_y, right_col_w, timeline_h, &surface_high);

        self.draw_body(
            "ACCURACY TIMELINE",
            right_x + 20.0,
            main_y + 25.0,
            10.0,
            on_surface_var,
        );

        // Draw bar chart for timeline
        let chart_start_y = main_y + 50.0;
        let chart_h = 120.0;
        let timeline = &self.score_data.summary.timeline;
        let bar_count = timeline.len().max(1);
        let chart_bar_w = (right_col_w - 40.0) / bar_count as f32 - 2.0;

        // Hit fraction per slice of the song; weak slices in red, slices without notes faint.
        for (i, slice) in timeline.iter().enumerate() {
            let bar_x = right_x + 20.0 + i as f32 * (chart_bar_w + 2.0);
            let (h, bar_color) = match slice {
                Some(acc) => (
                    (chart_h * acc).max(2.0),
                    if *acc < 0.6 { error } else { Color::from_rgba(219, 144, 255, 160) },
                ),
                None => (2.0, Color::from_rgba(172, 170, 177, 60)),
            };
            draw_rectangle(
                bar_x,
                chart_start_y + chart_h - h,
                chart_bar_w,
                h,
                bar_color,
            );
        }

        self.draw_body(
            "START",
            right_x + 20.0,
            chart_start_y + chart_h + 15.0,
            8.0,
            on_surface_var,
        );
        self.draw_body(
            &crate::scoring::run_summary::mmss(self.score_data.summary.song_secs),
            right_x + right_col_w - 50.0,
            chart_start_y + chart_h + 15.0,
            8.0,
            on_surface_var,
        );

        // Action buttons
        let btn_y = main_y + timeline_h + card_gap;
        let btn_h = 48.0;
        let btn_gap = 12.0;

        // PLAY AGAIN button (gradient style)
        let play_again_hover = Self::is_mouse_in_rect(right_x, btn_y, right_col_w, btn_h);
        let play_again_color = if play_again_hover {
            Color::from_rgba(211, 123, 255, 255) // brighter on hover
        } else {
            primary
        };
        draw_rectangle(right_x, btn_y, right_col_w, btn_h, play_again_color);
        self.draw_headline(
            "PLAY AGAIN",
            right_x + right_col_w / 2.0 - 45.0,
            btn_y + 30.0,
            14.0,
            bg_color,
        );

        // NEXT SONG button (outlined style)
        let next_y = btn_y + btn_h + btn_gap;
        let next_hover = Self::is_mouse_in_rect(right_x, next_y, right_col_w, btn_h);
        let next_bg = if next_hover {
            surface_bright
        } else {
            surface_high
        };
        draw_rectangle(right_x, next_y, right_col_w, btn_h, next_bg);
        draw_rectangle_lines(
            right_x,
            next_y,
            right_col_w,
            btn_h,
            1.0,
            Color::from_rgba(72, 71, 77, 50),
        );
        self.draw_headline(
            "NEXT SONG",
            right_x + right_col_w / 2.0 - 42.0,
            next_y + 30.0,
            14.0,
            on_surface,
        );

        // VIEW REPLAY button (text only)
        let replay_y = next_y + btn_h + btn_gap;
        let replay_hover = Self::is_mouse_in_rect(right_x, replay_y, right_col_w, 40.0);
        let replay_color = if replay_hover { primary } else { primary_dim };
        self.draw_body(
            "VIEW REPLAY",
            right_x + right_col_w / 2.0 - 48.0,
            replay_y + 20.0,
            12.0,
            replay_color,
        );

        // === FOOTER STATS ===
        let footer_y = screen_h - 60.0;
        let footer_w = content_w;

        // Coach panel (only when there is advice)
        if let Some(panel) = &self.panel {
            let py = (footer_y - panel.height() - 12.0).max(stats_y + stats_h + card_gap);
            let (mx, my) = vmouse();
            let input = (mx, my, is_mouse_button_pressed(MouseButton::Left));
            match panel.render(content_x, py, content_w, input) {
                Some(crate::scene::coach_panel::CoachAction::Drill(section)) => {
                    if let Some(path) = self.song.path.clone() {
                        self.pending = Some(NeothesiaEvent::StartDrill { song_path: path, section });
                    }
                }
                Some(crate::scene::coach_panel::CoachAction::Lesson(course_id, lesson_id)) => {
                    self.pending = Some(NeothesiaEvent::StartLesson { course_id, lesson_id });
                }
                None => {}
            }
        }
        let stat_w = footer_w / 4.0;

        // Time Played
        self.draw_body(
            "TIME PLAYED",
            content_x + 10.0,
            footer_y,
            8.0,
            on_surface_var,
        );
        self.draw_headline(
            &crate::scoring::run_summary::mmss(self.score_data.summary.played_secs),
            content_x + 10.0,
            footer_y + 20.0,
            16.0,
            on_surface,
        );

        // Average Offset
        self.draw_body(
            "AVERAGE OFFSET",
            content_x + stat_w + 10.0,
            footer_y,
            8.0,
            on_surface_var,
        );
        self.draw_headline(
            &crate::scoring::run_summary::offset_text(self.score_data.summary.avg_offset_ms),
            content_x + stat_w + 10.0,
            footer_y + 20.0,
            16.0,
            on_surface,
        );

        // Difficulty
        self.draw_body(
            "STARS",
            content_x + stat_w * 2.0 + 10.0,
            footer_y,
            8.0,
            on_surface_var,
        );
        self.draw_headline(
            &crate::scene::courses::ui::stars_text(self.score_data.stars.min(3) as u8),
            content_x + stat_w * 2.0 + 10.0,
            footer_y + 20.0,
            16.0,
            tertiary,
        );

        // Notes Processed
        self.draw_body(
            "NOTES PROCESSED",
            content_x + stat_w * 3.0 + 10.0,
            footer_y,
            8.0,
            on_surface_var,
        );
        self.draw_headline(
            &format!(
                "{} / {}",
                self.score_data.correct_notes, self.score_data.total_notes
            ),
            content_x + stat_w * 3.0 + 10.0,
            footer_y + 20.0,
            16.0,
            on_surface,
        );

        // Keyboard hints
        self.draw_body(
            "ENTER: Library | R: Replay | ESC: Back",
            screen_w / 2.0 - 150.0,
            screen_h - 15.0,
            10.0,
            on_surface_var,
        );

        let (mx, my) = vmouse();
        if let Some(event) =
            self.header.render_nav(mx, my, is_mouse_button_pressed(MouseButton::Left), None)
        {
            self.pending = Some(event);
        }
    }
}
