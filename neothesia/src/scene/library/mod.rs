//! Song library and song-selected scenes.

pub mod list_page;
pub mod selected_page;

use crate::{
    context_macroquad::MacroquadContext,
    scene::ply_scene::PlyScene,
    song_library::SongRepository,
    song::Song,
    virtual_resolution::vmouse,
    NeothesiaEvent,
};
use macroquad::prelude::*;
use std::time::Duration;

pub struct PlySongLibraryScene {
    page: self::list_page::SongLibraryPage,
    pending_event: Option<NeothesiaEvent>,
    /// The song list was read from the database (it may be empty).
    loaded: bool,
}

impl PlySongLibraryScene {
    pub fn new() -> Self {
        Self {
            page: self::list_page::SongLibraryPage::new(),
            pending_event: None,
            loaded: false,
        }
    }

    pub fn load_songs(&mut self, ctx: &mut MacroquadContext) {
        use crate::song_library::{FilterState, SortPreference};
        // Once per scene (and again after a library scan), even when the library is empty:
        // an empty library used to be re-queried, and logged, on every frame.
        self.loaded = true;
        match ctx
            .song_library_db
            .list_songs(&SortPreference::default(), &FilterState::default())
        {
            Ok(entries) => {
                log::debug!("Song library: {} songs", entries.len());
                self.page.load_songs(entries);
            }
            Err(e) => log::warn!("Could not read the song library: {e}"),
        }
    }
}

impl PlyScene for PlySongLibraryScene {
    fn on_library_updated(&mut self, ctx: &mut MacroquadContext) {
        self.load_songs(ctx);
    }

    fn update(&mut self, ctx: &mut MacroquadContext, _delta: Duration) -> Option<NeothesiaEvent> {
        use macroquad::prelude::*;

        if !self.loaded {
            self.load_songs(ctx);
        }

        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::Back);
        }

        self.pending_event.take()
    }

    fn route(&self) -> Option<crate::nav::Route> {
        Some(crate::nav::Route::Library)
    }

    fn render(&mut self, _ctx: &mut MacroquadContext) {
        let (mx, my) = vmouse();
        let mouse_pressed = is_mouse_button_pressed(MouseButton::Left);
        let mouse_down = is_mouse_button_down(MouseButton::Left);

        use self::list_page::SongLibraryInteraction;

        match self.page.render(mx, my, mouse_pressed, mouse_down) {
            SongLibraryInteraction::SelectSong(entry) => {
                match midi_file::MidiFile::new(&entry.file_path) {
                    Ok(midi_file) => {
                        let mut song = Song::new(midi_file);
                        song.song_id = Some(entry.id);
                        song.path = Some(entry.file_path.clone());
                        self.pending_event = Some(NeothesiaEvent::ShowSongSelected { song, entry });
                    }
                    Err(e) => {
                        log::error!("Failed to load song from {:?}: {}", entry.file_path, e);
                    }
                }
            }
            SongLibraryInteraction::Navigate(ev) => {
                self.pending_event = Some(ev);
            }
            SongLibraryInteraction::None => {}
        }
    }
}

/// PLY Song Selected Scene
pub struct PlySongSelectedScene {
    song: Option<Song>,
    page: Option<self::selected_page::SongSelectedPage>,
    pending_event: Option<NeothesiaEvent>,
    progress_loaded: bool,
}

impl PlySongSelectedScene {
    pub fn new(song: Song) -> Self {
        let entry = crate::song_library::SongEntry {
            id: song.song_id.unwrap_or(0),
            file_path: std::path::PathBuf::from(&song.file.name),
            name: song.file.name.clone(),
            difficulty: 5,
            duration_secs: 300,
            track_count: song.file.tracks.len(),
            play_count: 0,
            last_score: None,
            best_score: None,
            last_played_at: None,
            created_at: chrono::Utc::now(),
            genre: Some("Classical".to_string()),
            labels: Vec::new(),
        };

        Self {
            song: Some(song),
            page: Some(self::selected_page::SongSelectedPage::new(entry)),
            pending_event: None,
            progress_loaded: false,
        }
    }
}

impl PlyScene for PlySongSelectedScene {
    fn update(&mut self, ctx: &mut MacroquadContext, _delta: Duration) -> Option<NeothesiaEvent> {
        use macroquad::prelude::*;

        if !self.progress_loaded {
            self.progress_loaded = true;
            if let (Some(song), Some(page)) = (&self.song, &mut self.page) {
                if let Some(path) = &song.path {
                    let bars = crate::coach::bars::BarMap::from_file(&song.file);
                    page.progress = crate::coach::advice::progress_trend(
                        &ctx.song_library_db,
                        &path.to_string_lossy(),
                        &bars,
                    );
                }
            }
        }

        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::Back);
        }

        self.pending_event.take()
    }

    fn route(&self) -> Option<crate::nav::Route> {
        self.song.clone().map(|s| crate::nav::Route::Song(Box::new(s)))
    }

    fn render(&mut self, _ctx: &mut MacroquadContext) {
        if let Some(page) = &mut self.page {
            let (mx, my) = vmouse();
            let mouse_pressed = is_mouse_button_pressed(MouseButton::Left);
            let mouse_down = is_mouse_button_down(MouseButton::Left);

            use self::selected_page::SongSelectedInteraction;

            match page.render(mx, my, mouse_pressed, mouse_down) {
                SongSelectedInteraction::NavigateBack => {
                    self.pending_event = Some(NeothesiaEvent::Back);
                }
                SongSelectedInteraction::NavigateToFreePlay => {
                    self.pending_event = Some(NeothesiaEvent::FreePlay(self.song.clone()));
                }
                SongSelectedInteraction::Navigate(ev) => {
                    self.pending_event = Some(ev);
                }
                SongSelectedInteraction::ModeSelected(mode) => {
                    log::info!("Mode selected: {:?}", mode);
                }
                SongSelectedInteraction::StartSession { config } => {
                    if let Some(song) = self.song.clone() {
                        self.pending_event = Some(NeothesiaEvent::StartSession { song, config });
                    }
                }
                SongSelectedInteraction::None => {}
            }
        }
    }
}
