use crate::{context::Context, settings::SettingsPage, NeothesiaEvent};
use std::time::Duration;

use crate::gfx::prelude::*;
use neothesia_core::design::{colors, spacing};

use super::PlyScene;
use crate::ui::components::{Header, NavItem, Sidebar, SidebarSection};
use crate::virtual_resolution::{vh, vmouse, vw};

pub struct PlySettingsScene {
    pending_nav_event: Option<NeothesiaEvent>,
    header: Header,
    sidebar: Sidebar,
    settings_nav: crate::settings::SettingsNav,
    general_page: crate::settings::pages::GeneralPage,
    devices_page: crate::settings::pages::DevicesPage,
    midi_page: crate::settings::pages::MidiPage,
    audio_page: crate::settings::pages::AudioPage,
    piano_sound_page: crate::settings::pages::PianoSoundPage,
    /// Result of a bank import running on a worker thread.
    import_rx: Option<std::sync::mpsc::Receiver<Result<std::path::PathBuf, String>>>,
    themes_page: crate::settings::pages::ThemesPage,
    folders_page: crate::settings::pages::FoldersPage,
    community_page: crate::settings::pages::CommunityPage,
}

impl PlySettingsScene {
    pub fn new() -> Self {
        let header = Header::for_page(NavItem::Settings);

        let mut sidebar = Sidebar::new();
        sidebar.set_active_section(SidebarSection::MidiLibrary);

        Self {
            pending_nav_event: None,
            header,
            sidebar,
            settings_nav: crate::settings::SettingsNav::new(),
            general_page: crate::settings::pages::GeneralPage::new(),
            devices_page: crate::settings::pages::DevicesPage::new(),
            midi_page: crate::settings::pages::MidiPage::new(),
            audio_page: crate::settings::pages::AudioPage::new(),
            piano_sound_page: crate::settings::pages::PianoSoundPage::new(),
            import_rx: None,
            themes_page: crate::settings::pages::ThemesPage::new(),
            folders_page: crate::settings::pages::FoldersPage::new(),
            community_page: crate::settings::pages::CommunityPage::new(),
        }
    }

    pub fn initialize(&mut self, ctx: &mut Context) {
        let folders = ctx.config.synth_config.soundfont_folders().to_vec();
        log::info!(
            "Initializing settings with {} soundfont folders",
            folders.len()
        );
    }

    fn handle_settings_interaction(
        &mut self,
        ctx: &mut Context,
        interaction: crate::settings::SettingsInteraction,
    ) {
        use crate::settings::SettingsInteraction;

        match interaction {
            SettingsInteraction::None => {}
            SettingsInteraction::ThemeSelected(theme_id) => {
                ctx.config.set_piano_theme_name(theme_id);
                ctx.config.save();
            }
            SettingsInteraction::AddSongDirectory => {
                self.pick_song_directory(ctx);
            }
            SettingsInteraction::RemoveSongDirectory(idx) => {
                ctx.config.remove_song_directory(idx);
                ctx.config.save();
            }
            SettingsInteraction::AddSoundFontFolder => {
                self.pick_soundfont_folder(ctx);
                self.piano_sound_page.mark_needs_refresh();
            }
            SettingsInteraction::RemoveSoundFontFolder(idx) => {
                ctx.config.synth_config.remove_soundfont_folder(idx);
                ctx.config.save();
                self.piano_sound_page.mark_needs_refresh();
            }
            SettingsInteraction::PianoSoundSelect { path, bank, program } => {
                ctx.config
                    .set_bank_selection(neothesia_core::config::BankSelectionV1 {
                        path,
                        bank,
                        program,
                    });
                ctx.config.save();
                ctx.output_manager.sync_from_config(&ctx.config);
            }
            SettingsInteraction::PianoSoundTone(tone) => {
                let path = self.ensure_selection(ctx);
                if let Some(path) = path {
                    ctx.config.set_tone_for(&path, tone);
                    ctx.config.save();
                    let tone = ctx.config.tone_for(&path);
                    ctx.output_manager.apply_tone(&tone);
                }
            }
            SettingsInteraction::PianoSoundShowAll(show) => {
                ctx.config.set_show_all_instruments(show);
                ctx.config.save();
            }
            SettingsInteraction::PianoSoundPreview { path, preset } => {
                if ctx.output_manager.is_previewing() {
                    ctx.output_manager.cancel_preview();
                } else if ctx.resume_song.is_none() {
                    ctx.output_manager.preview(path, preset);
                }
            }
            SettingsInteraction::PianoSoundImport => self.start_import(),
            SettingsInteraction::PianoSoundRemove(path) => {
                let banks = crate::sound::bank::list_banks(
                    None,
                    &crate::sound::bank::imported_dir(),
                    &[],
                );
                if let Some(entry) = banks.iter().find(|b| b.path == path) {
                    if let Err(e) = crate::sound::bank::remove_bank(entry) {
                        ctx.toast.show(format!("Could not remove: {e}"));
                    }
                }
                self.piano_sound_page.mark_needs_refresh();
                ctx.output_manager.sync_from_config(&ctx.config);
            }
            SettingsInteraction::DeviceSettingsChanged(id, settings) => {
                if id.0 == ::devices::MIC_ID
                    && settings.enabled
                    && ctx.config.mic_settings(&id.0).is_none()
                {
                    // First time: remember it and suggest headphones.
                    ctx.config.set_mic_settings(&id.0, Default::default());
                    ctx.toast
                        .show("Tip: use headphones so the microphone only hears your piano".to_string());
                }
                ctx.midi_input
                    .set_device_settings(&id, settings, &mut ctx.config);
            }
            SettingsInteraction::LumiSettingsChanged(id, settings) => {
                ctx.config.set_lumi_settings(&id.0, settings);
                ctx.config.save();
                // Pushed to the LUMI by the main loop's next driver update.
                ctx.lumi
                    .set_config(&id, ctx.config.lumi_settings(&id.0).cloned());
            }
            SettingsInteraction::MicrophoneSettingsChanged(settings) => {
                let enabled = ctx
                    .midi_input
                    .settings()
                    .get(&::devices::DeviceId(::devices::MIC_ID.into()))
                    .is_some_and(|s| s.enabled);
                ctx.midi_input.set_microphone(enabled, settings, &mut ctx.config);
            }
            SettingsInteraction::MicrophoneSensitivityChanged(settings) => {
                ctx.midi_input
                    .set_microphone_sensitivity(settings, &mut ctx.config);
            }
            SettingsInteraction::MicrophoneSensitivityCommitted => ctx.config.save(),
            SettingsInteraction::CalibrateMicrophone => {
                self.pending_nav_event = Some(NeothesiaEvent::ShowMicCalibration);
            }
            SettingsInteraction::OutputDeviceSelected(device) => {
                log::info!("Output device selected: {}", device);
                let outputs = ctx.output_manager.outputs();
                if let Some(desc) = outputs.into_iter().find(|o| o.to_string() == device) {
                    ctx.output_manager.connect(desc);
                }
                ctx.config.set_output(Some(device));
                ctx.config.save();
            }
            SettingsInteraction::AudioGainChanged(gain) => {
                ctx.config.set_audio_gain(gain);
                ctx.config.save();
            }
            SettingsInteraction::PlaybackGainChanged(gain) => {
                ctx.config.set_playback_gain(gain);
                ctx.config.save();
            }
            SettingsInteraction::PianoRangeStartChanged(start) => {
                ctx.config.set_piano_range_start(start);
                ctx.config.save();
            }
            SettingsInteraction::PianoRangeEndChanged(end) => {
                ctx.config.set_piano_range_end(end);
                ctx.config.save();
            }
            SettingsInteraction::VerticalGuidelinesToggled(enabled) => {
                ctx.config.set_vertical_guidelines(enabled);
                ctx.config.save();
            }
            SettingsInteraction::HorizontalGuidelinesToggled(enabled) => {
                ctx.config.set_horizontal_guidelines(enabled);
                ctx.config.save();
            }
            SettingsInteraction::GlowToggled(enabled) => {
                ctx.config.set_glow(enabled);
                ctx.config.save();
            }
            SettingsInteraction::NoteLabelsToggled(enabled) => {
                ctx.config.set_note_labels(enabled);
                ctx.config.save();
            }
            SettingsInteraction::SeparateChannelsToggled(enabled) => {
                ctx.config.set_separate_channels(enabled);
                ctx.config.save();
            }
            SettingsInteraction::VelocityEnabledToggled(enabled) => {
                ctx.config.set_velocity_enabled(enabled);
                ctx.config.save();
            }
            SettingsInteraction::VelocityMinChanged(val) => {
                ctx.config.set_velocity_min(val);
                ctx.config.save();
            }
            SettingsInteraction::VelocityMaxChanged(val) => {
                ctx.config.set_velocity_max(val);
                ctx.config.save();
            }
            SettingsInteraction::PressureSensitivityChanged(val) => {
                ctx.config.set_pressure_sensitivity(val);
                ctx.config.save();
            }
            SettingsInteraction::SaveChanges => {
                ctx.config.save();
            }
            SettingsInteraction::OpenPopup(popup_type) => match popup_type.as_str() {
                "output" => {
                    self.cycle_output_device(ctx);
                }
                "goto_devices" => {
                    self.settings_nav.current_tab = crate::settings::SettingsTab::Devices;
                }
                "goto_midi" => {
                    self.settings_nav.current_tab = crate::settings::SettingsTab::Midi;
                }
                "goto_audio" => {
                    self.settings_nav.current_tab = crate::settings::SettingsTab::Audio;
                }
                "goto_piano_sound" => {
                    self.settings_nav.current_tab = crate::settings::SettingsTab::PianoSound;
                }
                "goto_themes" => {
                    self.settings_nav.current_tab = crate::settings::SettingsTab::Themes;
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn pick_song_directory(&mut self, ctx: &mut Context) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            log::info!("Selected song directory: {:?}", folder);
            ctx.config.add_song_directory(folder);
            ctx.config.save();
        }
    }

    fn pick_soundfont_folder(&mut self, ctx: &mut Context) {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            log::info!("Selected soundfont folder: {:?}", folder);
            ctx.config.synth_config.add_soundfont_folder(folder);
            ctx.config.save();
        }
    }

    /// Makes sure a bank is selected so tone edits have a bank to belong to.
    fn ensure_selection(&mut self, ctx: &mut Context) -> Option<std::path::PathBuf> {
        if let Some(sel) = ctx.config.bank_selection() {
            return Some(sel.path.clone());
        }
        let path = crate::utils::resources::default_sf2()?;
        ctx.config
            .set_bank_selection(neothesia_core::config::BankSelectionV1 {
                path: path.clone(),
                bank: 0,
                program: 0,
            });
        Some(path)
    }

    /// Asks for a file, then copies it into the banks folder on a worker thread.
    fn start_import(&mut self) {
        let Some(src) = rfd::FileDialog::new()
            .add_filter("Sound bank", &["sf2", "sf3", "SF2", "SF3"])
            .pick_file()
        else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.import_rx = Some(rx);
        let spawned = std::thread::Builder::new()
            .name("bank-import".into())
            .spawn(move || {
                let dir = crate::sound::bank::imported_dir();
                tx.send(crate::sound::bank::import_bank(&src, &dir)).ok();
            });
        if spawned.is_err() {
            self.import_rx = None;
        }
    }

    fn poll_import(&mut self, ctx: &mut Context) {
        let Some(rx) = &self.import_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(path)) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                ctx.toast.show(format!("Imported {name}"));
                ctx.progress_event(crate::progress::events::ProgressEvent::Used {
                    feature: crate::progress::events::Feature::ImportedBank,
                    secs: 0.0,
                });
                self.piano_sound_page.mark_needs_refresh();
                self.import_rx = None;
            }
            Ok(Err(e)) => {
                ctx.toast.show(format!("Import failed: {e}"));
                self.import_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.import_rx = None,
        }
    }

    fn cycle_output_device(&mut self, ctx: &mut Context) {
        let outputs = ctx.output_manager.outputs();
        if outputs.is_empty() {
            log::info!("No MIDI output devices available");
            return;
        }

        let current = ctx.config.output().unwrap_or("");
        let output_names: Vec<String> = outputs.iter().map(|o| o.to_string()).collect();

        let next = if let Some(idx) = output_names.iter().position(|n| n == current) {
            output_names[(idx + 1) % output_names.len()].clone()
        } else {
            output_names[0].clone()
        };

        log::info!("Switching output device to: {}", next);

        let descriptor = outputs.into_iter().find(|o| o.to_string() == next).unwrap();

        ctx.output_manager.connect(descriptor);
        ctx.config.set_output(Some(next));
        ctx.config.save();
    }
}

impl PlyScene for PlySettingsScene {
    fn route(&self) -> Option<crate::nav::Route> {
        Some(crate::nav::Route::Settings)
    }

    fn update(&mut self, ctx: &mut Context, _delta: Duration) -> Option<NeothesiaEvent> {
        self.poll_import(ctx);

        if let Some(nav_event) = self.pending_nav_event.take() {
            return Some(nav_event);
        }

        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::ResumeFromSettings);
        }

        None
    }

    fn render(&mut self, ctx: &mut Context) {
        clear_background(Color::new(0.055, 0.055, 0.075, 1.0));

        let screen_w = vw();
        let screen_h = vh();

        let (mouse_x, mouse_y) = vmouse();
        let mouse_pressed = is_mouse_button_pressed(MouseButton::Left);
        let mouse_down = is_mouse_button_down(MouseButton::Left);

        let content_x = self.sidebar.width;
        let content_y = self.header.height;
        let content_w = screen_w - self.sidebar.width;
        let content_h = screen_h - self.header.height;

        let interaction = match self.settings_nav.current_tab {
            crate::settings::SettingsTab::General => self.general_page.render(
                content_x,
                content_y,
                content_w,
                content_h,
                &ctx.config,
                mouse_x,
                mouse_y,
                mouse_pressed,
                mouse_down,
            ),
            crate::settings::SettingsTab::Devices => {
                self.devices_page.devices = ctx.midi_input.devices();
                self.devices_page.mic_status = ctx.midi_input.microphone_status();
                self.devices_page.mic_level_db = ctx.midi_input.microphone_level_db();
                self.devices_page.mic_inputs = ctx.midi_input.microphone_inputs();
                self.devices_page.render(
                    content_x,
                    content_y,
                    content_w,
                    content_h,
                    &ctx.config,
                    mouse_x,
                    mouse_y,
                    mouse_pressed,
                    mouse_down,
                )
            }
            crate::settings::SettingsTab::Midi => {
                self.midi_page.output_devices = ctx
                    .output_manager
                    .outputs()
                    .iter()
                    .map(|o| o.to_string())
                    .collect();
                self.midi_page.pressure_history = ctx.midi_input.pressure_history().to_vec();
                self.midi_page.active_pressure = ctx.midi_input.active_note_pressure();
                self.midi_page.render(
                    content_x,
                    content_y,
                    content_w,
                    content_h,
                    &ctx.config,
                    mouse_x,
                    mouse_y,
                    mouse_pressed,
                    mouse_down,
                )
            }
            crate::settings::SettingsTab::Audio => self.audio_page.render(
                content_x,
                content_y,
                content_w,
                content_h,
                &ctx.config,
                mouse_x,
                mouse_y,
                mouse_pressed,
                mouse_down,
            ),
            crate::settings::SettingsTab::PianoSound => {
                #[cfg(feature = "synth")]
                {
                    self.piano_sound_page.status = ctx.output_manager.bank_status().clone();
                    self.piano_sound_page.previewing = ctx.output_manager.is_previewing();
                }
                // Preview stays off while a song is playing or paused.
                self.piano_sound_page.can_preview =
                    ctx.resume_song.is_none() && ctx.output_manager.is_synth_output();
                self.piano_sound_page.importing = self.import_rx.is_some();
                self.piano_sound_page.render(
                    content_x,
                    content_y,
                    content_w,
                    content_h,
                    &ctx.config,
                    mouse_x,
                    mouse_y,
                    mouse_pressed,
                    mouse_down,
                )
            }
            crate::settings::SettingsTab::Themes => self.themes_page.render(
                content_x,
                content_y,
                content_w,
                content_h,
                &ctx.config,
                mouse_x,
                mouse_y,
                mouse_pressed,
                mouse_down,
            ),
            crate::settings::SettingsTab::Folders => self.folders_page.render(
                content_x,
                content_y,
                content_w,
                content_h,
                &ctx.config,
                mouse_x,
                mouse_y,
                mouse_pressed,
                mouse_down,
            ),
            crate::settings::SettingsTab::Community => {
                for response in ctx.community.poll() {
                    self.community_page.apply(&response);
                }
                let clicked = mouse_pressed && mouse_y > content_y;
                self.community_page
                    .render(ctx, content_x, content_y, (mouse_x, mouse_y, clicked));
                crate::settings::SettingsInteraction::None
            }
        };

        self.handle_settings_interaction(ctx, interaction);

        let mouse_wheel = mouse_wheel();
        if mouse_wheel.1 != 0.0
            && !self.sidebar.contains_point(mouse_x, mouse_y)
            && !self.header.contains_point(mouse_x, mouse_y)
        {
            match self.settings_nav.current_tab {
                crate::settings::SettingsTab::General => {
                    self.general_page.handle_scroll(mouse_wheel.1)
                }
                crate::settings::SettingsTab::Devices => {
                    self.devices_page.handle_scroll(mouse_wheel.1)
                }
                crate::settings::SettingsTab::Midi => self.midi_page.handle_scroll(mouse_wheel.1),
                crate::settings::SettingsTab::Audio => self.audio_page.handle_scroll(mouse_wheel.1),
                crate::settings::SettingsTab::PianoSound => {
                    self.piano_sound_page.handle_scroll(mouse_wheel.1)
                }
                crate::settings::SettingsTab::Themes => {
                    self.themes_page.handle_scroll(mouse_wheel.1)
                }
                crate::settings::SettingsTab::Folders => {
                    self.folders_page.handle_scroll(mouse_wheel.1)
                }
                crate::settings::SettingsTab::Community => {}
            }
        }

        match self.header.render(mouse_x, mouse_y, mouse_pressed) {
            // Back resumes a song paused into Settings, like Escape.
            Some(NavItem::Back) => self.pending_nav_event = Some(NeothesiaEvent::ResumeFromSettings),
            Some(NavItem::Settings) | None => {}
            Some(nav) => self.pending_nav_event = Some(nav.event(None)),
        }

        self.render_settings_sidebar(mouse_x, mouse_y, mouse_pressed);
    }
}

impl PlySettingsScene {
    fn render_settings_sidebar(&mut self, mx: f32, my: f32, mouse_pressed: bool) {
        let screen_h = vh();
        let sidebar_w = self.sidebar.width;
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

        let content_x = spacing::LG;
        let mut current_y = top_offset + spacing::XL + 20.0;

        let (title_r, title_g, title_b) = colors::to_normalized(colors::ON_SURFACE);
        ply_fonts::draw_headline(
            "Settings",
            content_x,
            current_y,
            18.0,
            Color::new(title_r, title_g, title_b, 1.0),
        );

        current_y += 24.0;
        let (sub_r, sub_g, sub_b) = colors::to_normalized(colors::ON_SURFACE_VARIANT);
        ply_fonts::draw_body(
            "Configure Neothesia",
            content_x,
            current_y,
            12.0,
            Color::new(sub_r, sub_g, sub_b, 1.0),
        );

        current_y += 36.0;

        use crate::settings::SettingsTab;
        for tab in SettingsTab::all() {
            let is_active = self.settings_nav.current_tab == tab;
            let is_hovered =
                mx >= 0.0 && mx <= sidebar_w && my >= current_y && my <= current_y + 44.0;

            if is_active {
                let (active_bg_r, active_bg_g, active_bg_b) =
                    colors::to_normalized(colors::SURFACE_CONTAINER_HIGHEST);
                draw_rectangle(
                    spacing::SM,
                    current_y,
                    sidebar_w - spacing::LG,
                    44.0,
                    Color::new(active_bg_r, active_bg_g, active_bg_b, 1.0),
                );

                let (accent_r, accent_g, accent_b) = colors::to_normalized(colors::TERTIARY);
                draw_rectangle(
                    0.0,
                    current_y,
                    3.0,
                    44.0,
                    Color::new(accent_r, accent_g, accent_b, 1.0),
                );
            } else if is_hovered {
                let (hover_r, hover_g, hover_b) = colors::to_normalized(colors::SURFACE_CONTAINER);
                draw_rectangle(
                    spacing::SM,
                    current_y,
                    sidebar_w - spacing::LG,
                    44.0,
                    Color::new(hover_r, hover_g, hover_b, 0.5),
                );
            }

            let text_color = if is_active {
                colors::PRIMARY
            } else if is_hovered {
                colors::ON_SURFACE
            } else {
                colors::ON_SURFACE_VARIANT
            };
            let (text_r, text_g, text_b) = colors::to_normalized(text_color);

            let icon_x = content_x + spacing::SM;
            let icon_y = current_y + 28.0;
            ply_fonts::draw_body(
                tab.icon(),
                icon_x,
                icon_y,
                16.0,
                Color::new(text_r, text_g, text_b, 1.0),
            );

            let label_x = icon_x + 28.0;
            ply_fonts::draw_body(
                tab.label(),
                label_x,
                icon_y,
                14.0,
                Color::new(text_r, text_g, text_b, 1.0),
            );

            if is_hovered && mouse_pressed {
                self.settings_nav.current_tab = tab;
            }

            current_y += 48.0;
        }
    }
}
