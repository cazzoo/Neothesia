//! The app: pages, navigation, devices and the LUMI, run as an eframe app.

use std::time::Duration;

use crate::gfx::prelude::*;

// Use existing modules from crate root
use crate::context::Context;
use crate::song::Song;
use crate::nav::{History, Route, RouteKey};
use crate::scene::{PlyScene, PlyPlayingScene, PlyFreeplayScene, PlyScoreScene, PlySettingsScene, PlySongLibraryScene, PlySongSelectedScene};
use crate::NeothesiaEvent;

struct Sonicthesia {
    context: Context,
    current_scene: Box<dyn PlyScene>,
    event_queue: Vec<NeothesiaEvent>,
    /// Pages the player left, for Back.
    history: History<Route>,
    /// Drops microphone notes the game itself is sounding.
    mic_guard: crate::mic_filter::MicGuard,
    /// A song scene is the current scene (celebrations wait while this is true).
    song_playing: bool,
}

/// Where a navigation event leads: `Some(Some(page))` opens a page, `Some(None)` a screen
/// that is not a page (playing, score, lesson cards), `None` is not a navigation.
fn destination(event: &NeothesiaEvent) -> Option<Option<RouteKey>> {
    use NeothesiaEvent as E;
    Some(match event {
        E::ShowSongLibrary(_) => Some(RouteKey::Library),
        E::ShowSongSelected { song, .. } => Some(RouteKey::Song(crate::nav::song_key(song))),
        E::ShowCourses => Some(RouteKey::Courses(None)),
        E::StartPractice => Some(RouteKey::Practice),
        E::ShowProfile => Some(RouteKey::Profile),
        E::ShowCommunity | E::ShareToCommunity(_) => Some(RouteKey::Community),
        E::ShowSettings => Some(RouteKey::Settings),
        E::FreePlay(_) => Some(RouteKey::FreePlay),
        E::StartSession { .. }
        | E::StartLesson { .. }
        | E::StartDrill { .. }
        | E::StartLessonRung { .. }
        | E::LessonRungDone { .. }
        | E::ShowMicCalibration
        | E::ShowScore { .. } => None,
        E::Back | E::ResumeFromSettings | E::MidiInput { .. } => return None,
    })
}

impl Sonicthesia {
    fn new() -> Self {
        let context = Context::new();
        // A song file given on the command line opens its page (Back leads to the Library);
        // otherwise the app starts on the Library.
        let song = if std::env::args().len() > 1 {
            Song::from_env(&context)
        } else {
            None
        };
        let mut app = Self {
            context,
            current_scene: Box::new(PlySongLibraryScene::new()),
            event_queue: Vec::new(),
            history: History::default(),
            mic_guard: Default::default(),
            song_playing: false,
        };
        match song {
            Some(song) => {
                app.history.leave(Some(Route::Library), None);
                app.open(Route::Song(Box::new(song)));
            }
            None => app.open(Route::Library),
        }
        app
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

    /// Build the scene for a page.
    fn open(&mut self, route: Route) {
        let ctx = &mut self.context;
        self.current_scene = match route {
            Route::Library => {
                let mut scene = PlySongLibraryScene::new();
                scene.load_songs(ctx);
                Box::new(scene)
            }
            Route::Song(song) => Box::new(PlySongSelectedScene::new(*song)),
            Route::Courses { course } => {
                let mut scene = crate::scene::courses::CoursesScene::new(ctx);
                if let Some(id) = course {
                    scene.open_course(&id);
                }
                Box::new(scene)
            }
            Route::Practice => Box::new(crate::scene::courses::PracticeScene::new(ctx)),
            Route::Profile => Box::new(crate::scene::ProfileScene::new(ctx)),
            Route::Community => Box::new(crate::scene::community::CommunityScene::new(ctx, None)),
            Route::Settings => {
                let mut scene = PlySettingsScene::new();
                scene.initialize(ctx);
                Box::new(scene)
            }
            Route::FreePlay(song) => Box::new(PlyFreeplayScene::new(song.map(|s| *s), ctx)),
        };
    }

    /// Remember the page being left; false when the event would reopen the current page.
    fn record_navigation(&mut self, event: &NeothesiaEvent) -> bool {
        let Some(to) = destination(event) else {
            return true;
        };
        let from = self.current_scene.route();
        if to.is_some() && from.as_ref().map(Route::key) == to {
            return false;
        }
        if !matches!(to, Some(RouteKey::Settings)) {
            // Leaving a paused song for anything but Settings: it will not be resumed.
            self.context.resume_song = None;
            self.context.resume_playback_time = None;
        }
        log::debug!("nav: leave {:?} for {:?}", from.as_ref().map(Route::key), to);
        self.history.leave(from, to.as_ref());
        true
    }

    fn handle_event(&mut self, event: NeothesiaEvent) {
        if !self.record_navigation(&event) {
            return;
        }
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
            NeothesiaEvent::FreePlay(song) => {
                log::info!("🎯 EVENT: FreePlay with song: {:?}", song.as_ref().map(|s| &s.file.name));
                self.open(Route::FreePlay(song.map(Box::new)));
            }
            NeothesiaEvent::Back => {
                // Back from a song or lesson: the song's own MIDI gain no longer applies.
                let playback_gain = self.context.config.playback_gain();
                self.context.output_manager.connection().set_gain(playback_gain);
                let current = self.current_scene.route().map(|r| r.key());
                let route = self.history.back(current.as_ref()).unwrap_or(Route::Library);
                log::debug!("nav: back from {:?} to {:?}", current, route.key());
                if current != Some(route.key()) {
                    self.open(route);
                }
            }
            NeothesiaEvent::ShowSettings => self.open(Route::Settings),
            NeothesiaEvent::ShowCourses => self.open(Route::Courses { course: None }),
            NeothesiaEvent::StartPractice => self.open(Route::Practice),
            NeothesiaEvent::StartLesson { course_id, lesson_id } => {
                match crate::scene::courses::LessonScene::begin(&mut self.context, &course_id, &lesson_id) {
                    Some(scene) => self.current_scene = Box::new(scene) as Box<dyn PlyScene>,
                    None => self.event_queue.push(NeothesiaEvent::Back),
                }
            }
            NeothesiaEvent::StartDrill { song_path, section } => {
                match crate::scene::courses::LessonScene::begin_drill(&mut self.context, &song_path, &section) {
                    Some(scene) => self.current_scene = Box::new(scene) as Box<dyn PlyScene>,
                    None => self.event_queue.push(NeothesiaEvent::Back),
                }
            }
            NeothesiaEvent::StartLessonRung { song, play } => {
                self.context.resume_playback_time = None;
                self.current_scene = Box::new(PlyPlayingScene::new_lesson(song, play)) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::LessonRungDone { accuracy } => {
                match crate::scene::courses::LessonScene::after_rung(&mut self.context, accuracy) {
                    Some(scene) => self.current_scene = Box::new(scene) as Box<dyn PlyScene>,
                    None => self.event_queue.push(NeothesiaEvent::Back),
                }
            }
            NeothesiaEvent::ShowProfile => self.open(Route::Profile),
            NeothesiaEvent::ShowCommunity => self.open(Route::Community),
            NeothesiaEvent::ShareToCommunity(target) => {
                self.current_scene = Box::new(crate::scene::community::CommunityScene::new(
                    &mut self.context,
                    Some(target),
                )) as Box<dyn PlyScene>;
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
                    // Settings was not opened from a paused song: plain Back.
                    self.event_queue.push(NeothesiaEvent::Back);
                }
            }
            NeothesiaEvent::ShowSongLibrary(_) => self.open(Route::Library),
            NeothesiaEvent::ShowSongSelected { song, entry: _ } => {
                self.open(Route::Song(Box::new(song)));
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
                // Read the best earlier score before this run is saved.
                let previous_best = id
                    .and_then(|id| crate::song_library::SongRepository::get_best_score(repo, id).ok().flatten())
                    .map(|best| best.score);
                if let Some((id, Err(e))) =
                    id.map(|id| (id, crate::song_library::results::record_result(repo, id, &score_data)))
                {
                    log::warn!("Failed to save score for song {id}: {e}");
                }
                let mut scene = PlyScoreScene::new(song, score_data);
                scene.set_previous_best(previous_best);
                scene.set_progress(
                    std::mem::take(&mut self.context.run_rewards),
                    self.context.progress.as_ref().map(|e| e.snapshot()),
                );
                self.current_scene = Box::new(scene) as Box<dyn PlyScene>;
            }
            NeothesiaEvent::MidiInput { channel, message } => {
                self.current_scene.handle_midi_event(channel, &message);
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

/// Runs [`Sonicthesia`] inside eframe and keeps the frame statistics.
struct EguiApp {
    app: Sonicthesia,
    stats: crate::frame_stats::FrameStats,
    log_every: Option<f64>,
    last_log: f64,
    last_frame: std::time::Instant,
    shut_down: bool,
}

impl EguiApp {
    fn frame(&mut self, cpu: Duration) {
        let delta = self.last_frame.elapsed();
        self.last_frame = std::time::Instant::now();

        if is_key_pressed(KeyCode::F3) {
            self.stats.visible = !self.stats.visible;
        }

        let t0 = std::time::Instant::now();
        self.app.update(delta);
        let t1 = std::time::Instant::now();
        self.app.render();
        self.stats.draw();
        let t2 = std::time::Instant::now();
        self.stats.push(crate::frame_stats::Frame {
            total: delta,
            update: t1 - t0,
            render: t2 - t1,
            cpu,
        });

        if let Some(every) = self.log_every
            && get_time() - self.last_log >= every
        {
            self.last_log = get_time();
            eprintln!(
                "[FRAME] t={:.0}s scene={} {} rss={}MB",
                self.last_log,
                self.app.current_scene.debug_name(),
                self.stats.label(),
                crate::frame_stats::rss_mb().map_or("?".into(), |m| format!("{m:.0}"))
            );
        }
    }

    /// Leave LUMI API mode once, however the app ends.
    fn shutdown(&mut self) {
        if !std::mem::replace(&mut self.shut_down, true) {
            self.app.shutdown();
        }
    }
}

impl eframe::App for EguiApp {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        crate::gfx::begin_frame(&ctx);
        // CPU time of the previous frame, egui's own work included.
        let cpu = Duration::from_secs_f32(frame.info().cpu_usage.unwrap_or(0.0));
        self.frame(cpu);
        crate::gfx::end_frame();

        if ctx.input(|i| i.viewport().close_requested()) {
            self.shutdown();
        }
        // The game animates every frame; vsync paces it.
        ctx.request_repaint();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 1.0]
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.shutdown();
    }
}

/// OpenGL by default; `SONICTHESIA_RENDERER=wgpu` uses wgpu (Vulkan, Metal, DX12).
fn renderer() -> eframe::Renderer {
    match std::env::var("SONICTHESIA_RENDERER").as_deref() {
        Ok("wgpu") => eframe::Renderer::Wgpu,
        _ => eframe::Renderer::Glow,
    }
}

pub fn main() {
    // Warnings and errors only by default; RUST_LOG (e.g. RUST_LOG=info) still overrides.
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn"),
    )
    .init();

    crate::lumi_driver::panic_hook::install();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Neothesia")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([640.0, 360.0]),
        renderer: renderer(),
        ..Default::default()
    };

    let result = eframe::run_native(
        "Neothesia",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_fonts(crate::gfx::font_definitions());
            Ok(Box::new(EguiApp {
                app: Sonicthesia::new(),
                stats: crate::frame_stats::FrameStats::default(),
                log_every: crate::frame_stats::log_interval_from_env(),
                last_log: get_time(),
                last_frame: std::time::Instant::now(),
                shut_down: false,
            }))
        }),
    );
    if let Err(e) = result {
        log::error!("The window could not be opened: {e}");
        eprintln!("The window could not be opened: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::destination;
    use crate::NeothesiaEvent as E;
    use crate::nav::RouteKey;

    #[test]
    fn pages_and_screens() {
        assert_eq!(destination(&E::ShowCourses), Some(Some(RouteKey::Courses(None))));
        assert_eq!(destination(&E::ShowSongLibrary(None)), Some(Some(RouteKey::Library)));
        assert_eq!(destination(&E::StartPractice), Some(Some(RouteKey::Practice)));
        assert_eq!(destination(&E::ShowMicCalibration), Some(None), "not a page");
        assert_eq!(destination(&E::LessonRungDone { accuracy: 1.0 }), Some(None));
        assert_eq!(destination(&E::Back), None, "Back is resolved by the history");
        assert_eq!(destination(&E::ResumeFromSettings), None);
    }
}
