//! Macroquad-based Neothesia main entry point
//!
//! This file replaces the winit+WGPU system with macroquad for full PLY rendering integration.

use macroquad::prelude::*;
use std::time::Duration;

/// Create the Macroquad configuration with anti-aliasing enabled
fn create_conf() -> Conf {
    Conf {
        window_title: "Neothesia".to_string(),
        window_width: 1280,
        window_height: 720,
        sample_count: 4,
        ..Default::default()
    }
}

// Use existing modules from crate root
use crate::context_macroquad::MacroquadContext;
use crate::song::Song;
use crate::scene::{PlyScene, PlyMenuScene, PlyPlayingScene, PlyFreeplayScene, PlyScoreScene, PlySettingsScene, PlySongLibraryScene, PlySongSelectedScene};
use crate::NeothesiaEvent;

struct MacroquadNeothesia {
    context: MacroquadContext,
    current_scene: Box<dyn PlyScene>,
    event_queue: Vec<NeothesiaEvent>,
    /// Set by the `Exit` event (menu Exit button, Esc); the main loop then shuts down.
    exit_requested: bool,
    /// Drops microphone notes the game itself is sounding.
    mic_guard: crate::mic_filter::MicGuard,
    /// A song scene is the current scene (celebrations wait while this is true).
    song_playing: bool,
}

/// The app quits when a scene asked for it or the window was closed.
fn should_exit(exit_requested: bool, window_quit_requested: bool) -> bool {
    exit_requested || window_quit_requested
}

impl MacroquadNeothesia {
    fn new() -> Self {
        let mut context = MacroquadContext::new();
        let song = Song::from_env_macroquad(&context);
        
        let mut scene = PlySongLibraryScene::new(song);
        scene.load_songs(&mut context);
        let current_scene = Box::new(scene) as Box<dyn PlyScene>;

        Self {
            context,
            current_scene,
            event_queue: Vec::new(),
            exit_requested: false,
            mic_guard: Default::default(),
            song_playing: false,
        }
    }

    fn update(&mut self, delta: Duration) {
        self.context.ply_input_handler.update();
        self.context.window_state.update();
        self.context.toast.update();
        self.context.output_manager.update();

        let scan_result = self.context.library_scan.as_mut().and_then(|s| s.poll());
        match scan_result {
            Some(Ok(n)) => {
                self.context.library_scan = None;
                self.current_scene.on_library_updated(&mut self.context);
                self.context.toast.show(format!("Library: {n} songs"));
            }
            Some(Err(e)) => {
                self.context.library_scan = None;
                log::warn!("Song library scan failed: {e}");
                self.context.toast.show("Library scan failed".to_string());
            }
            None => {}
        }

        if let Some(event) = self.current_scene.update(&mut self.context, delta) {
            self.event_queue.push(event);
        }

        // Poll all enabled devices and route their events
        let events = self.context.midi_input.poll();
        if !events.is_empty() {
            let mic_latency_ms = self.context.midi_input.mic_latency_ms();
            for event in &events {
                if matches!(event, devices::DeviceEvent::Disconnected(id) if id.0 == devices::MIC_ID)
                {
                    self.mic_guard.reset();
                }
                let routed = crate::device_routing::route(
                    event,
                    self.context.midi_input.settings(),
                    mic_latency_ms,
                );
                // Feedback guard: the microphone must not score what the game itself sounds.
                if routed.from_mic
                    && let Some((_, message)) = &routed.to_scene
                {
                    let now = crate::mic_filter::now_secs();
                    let keep = crate::mic_filter::with_sounding(|s| {
                        self.mic_guard.keep(s, message, now, mic_latency_ms)
                    });
                    if !keep {
                        continue;
                    }
                }
                if let Some((channel, message)) = routed.to_scene {
                    self.current_scene.handle_midi_event_at(
                        channel,
                        &message,
                        routed.time_offset_secs,
                    );
                }
                if let Some((channel, message)) = routed.to_synth {
                    if !routed.from_mic && matches!(message, midi_file::midly::MidiMessage::NoteOn { .. }) {
                        // Any player key ends the preview.
                        self.context.output_manager.cancel_preview();
                    }
                    let message = if routed.from_mic {
                        message
                    } else {
                        crate::device_routing::touch_adjusted(self.context.config.touch(), message)
                    };
                    let conn = self.context.output_manager.connection();
                    if routed.from_mic {
                        conn.midi_event_untracked(channel.into(), message);
                    } else {
                        conn.midi_event(channel.into(), message);
                    }
                }
                if let Some(toast) = routed.toast {
                    self.context.toast.show(toast);
                }
                if routed.to_lumi {
                    self.context.lumi.on_device_event(event);
                    if !matches!(event, devices::DeviceEvent::SysEx { .. }) {
                        let devices = self.context.midi_input.devices();
                        self.context.lumi.sync(&devices);
                        self.context.lumi_excuse =
                            crate::lumi_driver::excuse_out_of_range(&devices);
                    }
                }
            }
        }
        if self.context.celebration.poll(self.song_playing) {
            self.context.lumi.celebrate(std::time::Instant::now());
        }
        self.pump_lumi();
        self.context
            .midi_input
            .persist_new_devices(&mut self.context.config);

        // Process events
        while let Some(event) = self.event_queue.pop() {
            self.handle_event(event);
        }
    }
    
    /// Run the LUMI driver once and send what it produced.
    fn pump_lumi(&mut self) {
        let now = std::time::Instant::now();
        let view = match self.context.lumi_view.take() {
            Some(view) => view,
            None => self.context.lumi.celebration_view(now).unwrap_or_default(),
        };
        let out = self.context.lumi.update(now, &view);
        for (id, bytes) in out {
            if let Err(e) = self.context.midi_input.send(&id, &bytes) {
                log::debug!("[LUMI] send to {id} failed: {e}");
            }
        }
        if let Some(notice) = self.context.lumi.take_notice() {
            self.context.toast.show(notice);
        }
    }

    /// Leave API mode before the app exits.
    fn shutdown(&mut self) {
        self.context.lumi.end_song(std::time::Instant::now());
        self.context.lumi_view = None;
        self.pump_lumi();
    }

    /// Song scenes light the LUMI; every other scene releases it.
    fn sync_lumi_lifecycle(&mut self, event: &NeothesiaEvent) {
        let starts_song = matches!(
            event,
            NeothesiaEvent::StartSession { .. }
                | NeothesiaEvent::ResumePlay(..)
                | NeothesiaEvent::ResumeFromSettings
                | NeothesiaEvent::StartLessonRung { .. }
        );
        if matches!(event, NeothesiaEvent::MidiInput { .. }) {
            return;
        }
        self.song_playing = starts_song;
        let now = std::time::Instant::now();
        if starts_song {
            let devices = self.context.midi_input.devices();
            self.context.lumi_excuse = crate::lumi_driver::excuse_out_of_range(&devices);
            self.context.lumi.sync(&devices);
            self.context.lumi.begin_song(now);
        } else {
            self.context.lumi.end_song(now);
        }
    }

    fn handle_event(&mut self, event: NeothesiaEvent) {
        self.sync_lumi_lifecycle(&event);
        if !matches!(event, NeothesiaEvent::MidiInput { .. }) {
            // Day rollover: streak evaluation and new daily challenges.
            self.context.progress_touch();
        }
        match event {
            NeothesiaEvent::StartSession { song, config } => {
                self.context.run_rewards.clear();
                log::info!("🎯 EVENT: StartSession '{}'", song.file.name);
                self.context.resume_playback_time = None;
                self.context.session = config;
                self.current_scene = Box::new(PlyPlayingScene::new(song, &self.context.session)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ResumePlay(song, resume_time) => {
                log::info!("🎯 EVENT: ResumePlay song '{}' at {:.1}s", song.file.name, resume_time);
                self.current_scene = Box::new(PlyPlayingScene::new_resumed(song, resume_time, &self.context.session)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::FreePlay(song) => {
                log::info!("🎯 EVENT: FreePlay with song: {:?}", song.as_ref().map(|s| &s.file.name));
                self.context.resume_playback_time = None;
                self.current_scene = Box::new(PlyFreeplayScene::new(song, &mut self.context)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::MainMenu(song) => {
                log::info!("🎯 EVENT: MainMenu with song: {:?}", song.as_ref().map(|s| &s.file.name));
                let playback_gain = self.context.config.playback_gain();
                self.context.output_manager.connection().set_gain(playback_gain);
                self.current_scene = Box::new(PlyMenuScene::new(song)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ShowSettings => {
                let mut scene = PlySettingsScene::new();
                scene.initialize(&mut self.context);
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ShowCourses => {
                let scene = crate::scene::courses::CoursesScene::new(&mut self.context);
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::StartPractice => {
                let scene = crate::scene::courses::PracticeScene::new(&mut self.context);
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::StartLesson { course_id, lesson_id } => {
                match crate::scene::courses::LessonScene::begin(&mut self.context, &course_id, &lesson_id) {
                    Some(scene) => self.current_scene = Box::new(scene) as Box<dyn PlyScene>,
                    None => self.event_queue.push(NeothesiaEvent::ShowCourses),
                }
            }
            NeothesiaEvent::StartDrill { song_path, section } => {
                match crate::scene::courses::LessonScene::begin_drill(&mut self.context, &song_path, &section) {
                    Some(scene) => self.current_scene = Box::new(scene) as Box<dyn PlyScene>,
                    None => self.event_queue.push(NeothesiaEvent::ShowSongLibrary(None)),
                }
            }
            NeothesiaEvent::StartLessonRung { song, play } => {
                self.context.resume_playback_time = None;
                self.current_scene = Box::new(PlyPlayingScene::new_lesson(song, play)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::LessonRungDone { accuracy } => {
                match crate::scene::courses::LessonScene::after_rung(&mut self.context, accuracy) {
                    Some(scene) => self.current_scene = Box::new(scene) as Box<dyn PlyScene>,
                    None => self.event_queue.push(NeothesiaEvent::ShowCourses),
                }
            }
            NeothesiaEvent::ShowProfile => {
                let scene = crate::scene::ProfileScene::new(&mut self.context);
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ShowMicCalibration => {
                self.current_scene =
                    Box::new(crate::scene::MicCalibrationScene::new(&self.context)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ResumeFromSettings => {
                // Return directly to playing scene with resume state
                let playback_gain = self.context.config.playback_gain();
                self.context.output_manager.connection().set_gain(playback_gain);
                
                if let (Some(song), Some(resume_time)) = 
                    (self.context.resume_song.take(), self.context.resume_playback_time.take()) {
                    log::info!("🎯 EVENT: ResumeFromSettings to play at {:.1}s", resume_time);
                    self.current_scene = Box::new(PlyPlayingScene::new_resumed(song, resume_time, &self.context.session)) as Box<dyn PlyScene>;
                } else {
                    // Fallback to menu if no resume state
                    log::warn!("🎯 EVENT: ResumeFromSettings but no resume state, going to menu");
                    self.current_scene = Box::new(PlyMenuScene::new(None)) as Box<dyn PlyScene>;
                }
            }
            NeothesiaEvent::ShowSongLibrary(song) => {
                let mut scene = PlySongLibraryScene::new(song);
                scene.load_songs(&mut self.context);
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ShowSongSelected { song, entry: _ } => {
                let scene = PlySongSelectedScene::new(song);
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::ShowScore { song, score_data } => {
                self.context.resume_playback_time = None;
                let repo = &self.context.song_library_db;
                let id = match (song.song_id, song.path.as_deref()) {
                    (Some(id), _) => Some(id),
                    (None, Some(path)) => crate::song_library::results::resolve_song_id(repo, path)
                        .map_err(|e| log::warn!("Could not resolve song in library: {e}"))
                        .ok(),
                    (None, None) => {
                        log::info!("Song has no file path; score not saved");
                        None
                    }
                };
                if let Some((id, Err(e))) =
                    id.map(|id| (id, crate::song_library::results::record_result(repo, id, &score_data)))
                {
                    log::warn!("Failed to save score for song {id}: {e}");
                }
                let mut scene = PlyScoreScene::new(song, score_data);
                scene.set_progress(
                    std::mem::take(&mut self.context.run_rewards),
                    self.context.progress.as_ref().map(|e| e.snapshot()),
                );
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::MidiInput { channel, message } => {
                self.current_scene.handle_midi_event(channel, &message);
            }
            NeothesiaEvent::Exit => {
                self.exit_requested = true;
            }
        }
    }

    fn render(&mut self) {
        clear_background(Color::new(0.0, 0.0, 0.0, 1.0));
        crate::virtual_resolution::setup_camera();

        self.current_scene.render(&mut self.context);
        self.context.toast.render();
        let now = get_time();
        if let Some(toast) = self.context.progress_toasts.update(now).cloned() {
            crate::progress::toasts::draw(&toast, now);
        }

        set_default_camera();
        crate::virtual_resolution::clear_letterbox();
    }
}

#[macroquad::main(create_conf)]
pub async fn main() {
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("info"),
    )
    .init();

    crate::lumi_driver::panic_hook::install();

    // Initialize custom fonts for Sonic Obsidian design
    crate::scene::ply_fonts::init_fonts().await;

    // Window close must not kill the process before `app.shutdown()` ends LUMI API mode.
    prevent_quit();

    let mut app = MacroquadNeothesia::new();
    let mut last_frame_time = std::time::Instant::now();
    let mut frame_count: u32 = 0;
    let mut stats = crate::frame_stats::FrameStats::default();
    let log_every = crate::frame_stats::log_interval_from_env();
    let mut last_log = get_time();

    loop {
        let delta = last_frame_time.elapsed();
        last_frame_time = std::time::Instant::now();

        // Log window and input state periodically
        frame_count += 1;
        if frame_count % 60 == 0 {
            // Every 60 frames (~1 second at 60fps)
            let screen_w = screen_width();
            let screen_h = screen_height();
            let (mouse_x, mouse_y) = mouse_position();
            let mouse_left = is_mouse_button_pressed(MouseButton::Left);
            let mouse_down = is_mouse_button_down(MouseButton::Left);
            
            log::info!(
                "[MAIN] Frame {}: Screen={:.0}x{:.0}, Mouse=({:.1},{:.1}), Left: pressed={} down={}",
                frame_count, screen_w, screen_h, mouse_x, mouse_y, mouse_left, mouse_down
            );
        }

        // `Exit` is handled inside `update` (it sets `exit_requested`); a window close
        // is held back by `prevent_quit` so the LUMI can be released before we leave.
        if should_exit(app.exit_requested, is_quit_requested()) {
            break;
        }

        if is_key_pressed(KeyCode::F3) {
            stats.visible = !stats.visible;
        }

        let t0 = std::time::Instant::now();
        app.update(delta);
        let t1 = std::time::Instant::now();
        app.render();
        stats.draw();
        let t2 = std::time::Instant::now();
        stats.push(crate::frame_stats::Frame {
            total: delta,
            update: t1 - t0,
            render: t2 - t1,
        });

        if let Some(every) = log_every
            && get_time() - last_log >= every
        {
            last_log = get_time();
            eprintln!(
                "[FRAME] t={:.0}s scene={} {} rss={}MB",
                last_log,
                app.current_scene.debug_name(),
                stats.label(),
                crate::frame_stats::rss_mb().map_or("?".into(), |m| format!("{m:.0}"))
            );
        }

        next_frame().await;
    }

    app.shutdown();
}

#[cfg(test)]
mod tests {
    use super::should_exit;

    #[test]
    fn exits_on_scene_request_or_window_close() {
        assert!(!should_exit(false, false));
        assert!(should_exit(true, false), "menu Exit / Esc");
        assert!(should_exit(false, true), "window close");
    }
}
