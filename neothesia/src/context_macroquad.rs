//! Macroquad-based context for PLY rendering
//!
//! This replaces the WGPU-dependent Context with a macroquad-based version.

use crate::{
    midi_input_macroquad::MacroquadMidiInputManager,
    output_manager::OutputManager,
    song_library::{SongLibraryDatabase, SongRepository},
    ui::toast::ToastManager,
};

use neothesia_core::config::Config;

/// Simplified PLY input handler for macroquad (doesn't use winit)
pub struct MacroquadPlyInputHandler {
    // For now, this is a placeholder
    // In the future, we'll integrate macroquad's input system here
}

impl MacroquadPlyInputHandler {
    pub fn new() -> Self {
        log::info!("🎯 PLY Input Handler initialized (Macroquad version)");
        Self {}
    }

    pub fn update(&mut self) {
        // Update input state using macroquad's input system
        // For now, this is a placeholder
    }
}

/// Macroquad-based context, replacing WGPU with macroquad rendering
pub struct MacroquadContext {
    /// Window state (adapted for macroquad)
    pub window_state: MacroquadWindowState,

    /// Output manager (audio/MIDI)
    pub output_manager: OutputManager,

    /// PLY input handler (macroquad version)
    pub ply_input_handler: MacroquadPlyInputHandler,

    /// Application configuration
    pub config: Config,

    /// Song library database
    pub song_library_db: SongLibraryDatabase,

    /// Last frame timestamp
    pub frame_timestamp: std::time::Instant,

    pub midi_input: MacroquadMidiInputManager,

    /// Drives the first connected LUMI (key lights during songs).
    pub lumi: crate::lumi_driver::LumiDriver,
    /// Set by the playing scene each frame; consumed by the main loop.
    pub lumi_view: Option<crate::lumi_driver::SongView>,
    /// Every enabled device is a LUMI: notes outside its range are not held against the player.
    pub lumi_excuse: bool,

    pub resume_playback_time: Option<f32>,

    /// Song to resume when returning from settings
    pub resume_song: Option<crate::Song>,

    pub toast: ToastManager,

    /// Mode chosen for the current play session (used for retry/resume)
    pub session: crate::common::SessionConfig,

    /// Lesson being played (ladder state), if any.
    pub lesson: Option<crate::scene::courses::LessonSession>,

    /// Lessons still to run in Today's practice: (course id, lesson id).
    pub practice_queue: Vec<(String, String)>,

    /// Progression engine (XP, streak, challenges, achievements); `None` if its storage
    /// could not be opened.
    pub progress: Option<crate::progress::engine::Engine>,
    pub progress_toasts: crate::progress::toasts::ToastQueue,
    pub celebration: crate::progress::toasts::CelebrationGate,
    /// Rewards earned since the score screen last took them.
    pub run_rewards: Vec<crate::progress::engine::Reward>,
    /// Today's practice is being played through (set by its Start button).
    pub practice_run: bool,
    /// At least one part of today's practice was played to completion with a star.
    pub practice_passed: bool,

    /// Background song-folder scan started at launch
    pub library_scan: Option<crate::song_library::BackgroundScan>,

    #[cfg(debug_assertions)]
    pub fps_ticker: MacroquadFpsTicker,
}

impl Drop for MacroquadContext {
    fn drop(&mut self) {
        self.config.save();
    }
}

impl MacroquadContext {
    pub fn new() -> Self {
        let config = Config::new();

        let song_library_db = SongLibraryDatabase::with_default_path().unwrap_or_else(|e| {
            log::error!(
                "Failed to initialize song library: {}. Song library features will be disabled.",
                e
            );
            SongLibraryDatabase::new(std::path::PathBuf::from(
                "/tmp/neothesia_song_library_disabled.db",
            ))
            .unwrap_or_else(|_| {
                log::error!("Completely unable to initialize any song library database");
                std::process::exit(1);
            })
        });

        let window_state = MacroquadWindowState::new();
        let ply_input_handler = MacroquadPlyInputHandler::new();

        let mut output_manager: OutputManager = Default::default();

        #[cfg(feature = "synth")]
        {
            use crate::output_manager::OutputDescriptor;
            output_manager.sync_from_config(&config);
            output_manager.connect(OutputDescriptor::Synth(None));
            output_manager.connection().set_gain(config.audio_gain());
            output_manager.set_keyboard_gain(config.keyboard_gain());
            log::info!("Connected to synth output");
        }

        let midi_input = MacroquadMidiInputManager::new(&config);

        let mut lumi = crate::lumi_driver::LumiDriver::new();
        for d in config.known_devices() {
            if d.lumi.is_some() {
                lumi.set_config(&::devices::DeviceId(d.id.clone()), d.lumi.clone());
            }
        }

        let mut ctx = Self {
            window_state,
            output_manager,
            ply_input_handler,
            config,
            song_library_db,
            frame_timestamp: std::time::Instant::now(),
            midi_input,
            lumi,
            lumi_view: None,
            lumi_excuse: false,
            resume_playback_time: None,
            resume_song: None,
            toast: ToastManager::new(),
            session: crate::common::SessionConfig::default(),
            lesson: None,
            practice_queue: Vec::new(),
            progress: None,
            progress_toasts: Default::default(),
            celebration: Default::default(),
            run_rewards: Vec::new(),
            practice_run: false,
            practice_passed: false,
            library_scan: None,

            #[cfg(debug_assertions)]
            fps_ticker: MacroquadFpsTicker::new(),
        };

        let (now, offset) = crate::progress::clock_now();
        ctx.progress = match ctx.song_library_db.connection() {
            Ok(c) => crate::progress::engine::Engine::open(c, now, offset)
                .map_err(|e| log::warn!("Progression disabled: {e}"))
                .ok(),
            Err(e) => {
                log::warn!("Progression disabled: {e}");
                None
            }
        };

        ctx.library_scan = Some(crate::song_library::BackgroundScan::start(
            ctx.song_library_db.path().to_path_buf(),
            ctx.config.song_directories().to_vec(),
        ));

        ctx
    }

    /// Feed a game event to the progression engine; toasts and the celebration are queued,
    /// and the rewards are kept for the score screen. Never affects play.
    pub fn progress_event(&mut self, ev: crate::progress::events::ProgressEvent) {
        let (now, _) = crate::progress::clock_now();
        let rewards = match self.progress.as_mut() {
            Some(engine) => engine.handle(ev, now),
            None => return,
        };
        self.take_rewards(rewards);
    }

    /// Day rollover check; call on scene changes.
    pub fn progress_touch(&mut self) {
        let (now, _) = crate::progress::clock_now();
        let rewards = match self.progress.as_mut() {
            Some(engine) => engine.touch(now),
            None => return,
        };
        self.take_rewards(rewards);
    }

    pub fn take_rewards(&mut self, rewards: Vec<crate::progress::engine::Reward>) {
        if rewards.is_empty() {
            return;
        }
        self.progress_toasts.push_all(&rewards);
        if crate::progress::toasts::wants_celebration(&rewards) {
            self.celebration.request();
        }
        self.run_rewards.extend(rewards);
    }

    pub fn resize(&mut self) {
        // Macroquad handles window resizing automatically
        // Just update our state tracking
        self.window_state.update();
    }

    pub fn load_song_from_library(&mut self, song_id: i64) -> Option<crate::Song> {
        use crate::song_library::SongRepository;

        let entry = self.song_library_db.get_song(song_id).ok()??;

        let midi = midi_file::MidiFile::new(&entry.file_path).ok()?;

        self.config
            .set_last_opened_song(Some(entry.file_path.clone()));
        self.config.save();

        let mut song = crate::Song::new(midi);
        song.song_id = Some(song_id);
        song.path = Some(entry.file_path.clone());
        Some(song)
    }
}

/// Window state adapted for macroquad
pub struct MacroquadWindowState {
    pub logical_size: macroquad::math::Vec2,
    pub physical_size: macroquad::math::Vec2,
    pub scale_factor: f32,
}

impl MacroquadWindowState {
    pub fn new() -> Self {
        Self {
            logical_size: macroquad::math::Vec2::new(1280.0, 720.0),
            physical_size: macroquad::math::Vec2::new(1280.0, 720.0),
            scale_factor: 1.0,
        }
    }

    pub fn update(&mut self) {
        // Macroquad handles screen size automatically
        // We'll update our tracking
        let width = macroquad::prelude::screen_width();
        let height = macroquad::prelude::screen_height();
        self.logical_size = macroquad::math::Vec2::new(width, height);
        self.physical_size = macroquad::math::Vec2::new(width, height);
    }

    pub fn width(&self) -> f32 {
        self.logical_size.x
    }

    pub fn height(&self) -> f32 {
        self.logical_size.y
    }
}

/// FPS ticker for debug builds
#[cfg(debug_assertions)]
pub struct MacroquadFpsTicker {
    fps: f32,
}

#[cfg(debug_assertions)]
impl MacroquadFpsTicker {
    pub fn new() -> Self {
        Self { fps: 60.0 }
    }

    pub fn tick(&mut self) {
        // get_fps() returns i32, convert to f32
        self.fps = macroquad::prelude::get_fps() as f32;
    }

    pub fn avg(&self) -> f32 {
        self.fps
    }
}

/// Wrapper to make MacroquadContext compatible with Scene trait
pub struct MacroquadContextWrapper<'a>(&'a mut MacroquadContext);

impl<'a> MacroquadContextWrapper<'a> {
    // This wrapper provides a compatibility layer
    // For now, scenes will need to be updated to work with MacroquadContext directly
    // This is a transitional type during the migration
}
