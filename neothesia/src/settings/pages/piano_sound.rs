use crate::output_manager::BankStatus;
use crate::scene::ply_fonts;
use crate::settings::interaction::SettingsInteraction;
use crate::settings::page::SettingsPage;
use crate::sound::bank::{
    imported_dir, list_banks, piano_presets, BankEntry, BankFormat, BankSource, PresetInfo,
};
use crate::sound::catalog::PresetCache;
use crate::ui::components::GlassPanel;
use crate::gfx::prelude::*;
use neothesia_core::config::{Config, RoomV1, ToneV1, TouchV1};
use neothesia_core::design::{colors, spacing};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankRowState {
    Normal,
    Loading,
    Unreadable,
    Missing,
}

pub fn bank_row_label(entry: &BankEntry, state: BankRowState) -> String {
    match state {
        BankRowState::Normal => entry.name.clone(),
        BankRowState::Loading => format!("{} · Loading…", entry.name),
        BankRowState::Unreadable => format!("Unreadable: {}", entry.name),
        BankRowState::Missing => format!("Missing: {}", entry.name),
    }
}

pub fn room_label(room: RoomV1) -> &'static str {
    match room {
        RoomV1::Dry => "Dry",
        RoomV1::SmallRoom => "Small room",
        RoomV1::Hall => "Hall",
    }
}

pub fn touch_label(touch: TouchV1) -> &'static str {
    match touch {
        TouchV1::Soft => "Soft",
        TouchV1::Normal => "Normal",
        TouchV1::Hard => "Hard",
        TouchV1::Fixed => "Fixed",
    }
}

pub fn next_room(room: RoomV1) -> RoomV1 {
    match room {
        RoomV1::Dry => RoomV1::SmallRoom,
        RoomV1::SmallRoom => RoomV1::Hall,
        RoomV1::Hall => RoomV1::Dry,
    }
}

pub fn next_touch(touch: TouchV1) -> TouchV1 {
    match touch {
        TouchV1::Soft => TouchV1::Normal,
        TouchV1::Normal => TouchV1::Hard,
        TouchV1::Hard => TouchV1::Fixed,
        TouchV1::Fixed => TouchV1::Soft,
    }
}

fn source_tag(source: BankSource) -> &'static str {
    match source {
        BankSource::Bundled => "Bundled",
        BankSource::Imported => "Imported",
        BankSource::Folder => "Folder",
    }
}

const ROW_H: f32 = 32.0;
const PRESET_ROWS: usize = 10;

fn inside(mx: f32, my: f32, x: f32, y: f32, w: f32, h: f32) -> bool {
    mx >= x && mx <= x + w && my >= y && my <= y + h
}

fn text_color(c: (u8, u8, u8), a: f32) -> Color {
    let (r, g, b) = colors::to_normalized(c);
    Color::new(r, g, b, a)
}

fn shorten(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let head: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{head}…")
    }
}

pub struct PianoSoundPage {
    scroll_offset: f32,
    banks: Vec<BankEntry>,
    needs_refresh: bool,
    cache: PresetCache,
    highlighted: Option<PathBuf>,
    preset_scroll: usize,
    confirm_remove: Option<PathBuf>,
    last_mouse: (f32, f32),
    /// Set by the scene every frame.
    pub status: BankStatus,
    pub can_preview: bool,
    pub previewing: bool,
    pub importing: bool,
    pub notice: Option<String>,
}

impl PianoSoundPage {
    pub fn new() -> Self {
        Self {
            scroll_offset: 0.0,
            banks: Vec::new(),
            needs_refresh: true,
            cache: PresetCache::new(),
            highlighted: None,
            preset_scroll: 0,
            confirm_remove: None,
            last_mouse: (0.0, 0.0),
            status: BankStatus::Idle,
            can_preview: true,
            previewing: false,
            importing: false,
            notice: None,
        }
    }

    pub fn mark_needs_refresh(&mut self) {
        self.needs_refresh = true;
    }

    /// Lists bank files (directory listing only) and starts reading their presets on workers.
    fn refresh(&mut self, config: &Config) {
        let bundled = crate::utils::resources::default_sf2();
        let mut banks = list_banks(
            bundled.as_deref(),
            &imported_dir(),
            config.synth_config.soundfont_folders(),
        );
        // A selected file that vanished stays visible so the user sees why the default plays.
        if let Some(sel) = config.bank_selection()
            && !sel.path.exists()
            && !banks.iter().any(|b| b.path == sel.path)
        {
            banks.insert(
                0,
                BankEntry {
                    path: sel.path.clone(),
                    name: sel
                        .path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    source: BankSource::Folder,
                    format: BankFormat::Sf2,
                },
            );
        }
        for b in &banks {
            self.cache.forget(&b.path);
            if b.path.exists() {
                self.cache.request(&b.path);
            }
        }
        if self
            .highlighted
            .as_ref()
            .is_none_or(|h| !banks.iter().any(|b| &b.path == h))
        {
            self.highlighted = config
                .bank_selection()
                .map(|s| s.path.clone())
                .filter(|p| banks.iter().any(|b| &b.path == p))
                .or_else(|| banks.first().map(|b| b.path.clone()));
        }
        self.banks = banks;
        self.needs_refresh = false;
    }

    fn row_state(&self, entry: &BankEntry) -> BankRowState {
        if !entry.path.exists() {
            return BankRowState::Missing;
        }
        if matches!(&self.status, BankStatus::Failed(p, _) if p == &entry.path) {
            return BankRowState::Unreadable;
        }
        match self.cache.get(&entry.path) {
            None => BankRowState::Loading,
            Some(Err(_)) => BankRowState::Unreadable,
            Some(Ok(_)) => {
                if matches!(&self.status, BankStatus::Loading(p) if p == &entry.path) {
                    BankRowState::Loading
                } else {
                    BankRowState::Normal
                }
            }
        }
    }

    fn render_header(&self, x: f32, y: f32, width: f32) -> f32 {
        ply_fonts::draw_headline("Piano sound", x, y + 28.0, 24.0, text_color(colors::ON_SURFACE, 1.0));
        draw_rectangle(
            x + 130.0,
            y + 22.0,
            width - 130.0,
            1.0,
            text_color(colors::OUTLINE_VARIANT, 0.2),
        );
        y + 56.0
    }

    #[allow(clippy::too_many_arguments)]
    fn button(
        &self,
        label: &str,
        x: f32,
        y: f32,
        w: f32,
        enabled: bool,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
    ) -> bool {
        let h = 34.0;
        let hovered = enabled && inside(mx, my, x, y, w, h);
        let bg = if hovered { colors::PRIMARY } else { colors::SURFACE_CONTAINER_HIGH };
        draw_rectangle(x, y, w, h, text_color(bg, if hovered { 0.8 } else { 0.5 }));
        draw_rectangle_lines(x, y, w, h, 1.0, text_color(bg, 0.6));
        let fg = if !enabled {
            text_color(colors::ON_SURFACE_VARIANT, 0.4)
        } else if hovered {
            text_color(colors::BLACK, 1.0)
        } else {
            text_color(colors::ON_SURFACE, 1.0)
        };
        ply_fonts::draw_body(label, x + spacing::MD, y + 23.0, 14.0, fg);
        hovered && mouse_pressed
    }

    #[allow(clippy::too_many_arguments)]
    fn selector_row(
        &self,
        label: &str,
        value: &str,
        x: f32,
        y: f32,
        w: f32,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
    ) -> bool {
        let h = 44.0;
        let hovered = inside(mx, my, x, y, w, h);
        draw_rectangle(
            x,
            y,
            w,
            h,
            text_color(colors::SURFACE_CONTAINER_HIGH, if hovered { 0.8 } else { 0.4 }),
        );
        ply_fonts::draw_body(label, x + spacing::MD, y + 27.0, 14.0, text_color(colors::ON_SURFACE, 1.0));
        ply_fonts::draw_body(
            &format!("{value}  ▶"),
            x + w - 160.0,
            y + 27.0,
            14.0,
            text_color(colors::SECONDARY, 1.0),
        );
        hovered && mouse_pressed
    }

    /// Horizontal slider over `min..=max`; returns the new value while dragging.
    #[allow(clippy::too_many_arguments)]
    fn slider(
        &self,
        label: &str,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        x: f32,
        y: f32,
        w: f32,
        mx: f32,
        my: f32,
        mouse_down: bool,
    ) -> Option<f32> {
        ply_fonts::draw_body(label, x, y, 13.0, text_color(colors::ON_SURFACE, 1.0));
        let track_y = y + 20.0;
        let track_h = 6.0;
        draw_rectangle(x, track_y, w, track_h, text_color(colors::SURFACE_CONTAINER_HIGHEST, 1.0));
        let frac = ((value - min) / (max - min)).clamp(0.0, 1.0);
        draw_rectangle(x, track_y, frac * w, track_h, text_color(colors::SECONDARY, 1.0));
        draw_circle(x + frac * w, track_y + track_h / 2.0, 8.0, text_color(colors::SECONDARY, 1.0));
        if mouse_down && inside(mx, my, x - 8.0, track_y - 12.0, w + 16.0, track_h + 24.0) {
            let raw = min + ((mx - x) / w).clamp(0.0, 1.0) * (max - min);
            let snapped = ((raw / step).round() * step).clamp(min, max);
            if (snapped - value).abs() > f32::EPSILON {
                return Some(snapped);
            }
        }
        None
    }

    /// Bank and preset the Preview button plays: the highlighted bank with the selected
    /// preset when it is the selected bank, else its first listed instrument.
    fn preview_target(&self, config: &Config) -> Option<(PathBuf, (u16, u16))> {
        let path = self.highlighted.clone()?;
        let entry = self.banks.iter().find(|b| b.path == path)?;
        if self.row_state(entry) != BankRowState::Normal {
            return None;
        }
        if let Some(sel) = config.bank_selection().filter(|s| s.path == path) {
            return Some((path, (sel.bank, sel.program)));
        }
        let (presets, _) = self.preset_rows(entry, config.sound().show_all_instruments)?;
        let first = presets.first()?;
        Some((path, (first.bank, first.program)))
    }

    fn preset_rows(&self, entry: &BankEntry, show_all: bool) -> Option<(Vec<PresetInfo>, bool)> {
        match self.cache.get(&entry.path) {
            Some(Ok(all)) => Some(piano_presets(all, show_all)),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_banks_panel(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        config: &Config,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
    ) -> (f32, SettingsInteraction) {
        let mut interaction = SettingsInteraction::None;
        let col_w = (width - spacing::XL * 3.0) / 2.0;
        let left_x = x + spacing::XL;
        let right_x = left_x + col_w + spacing::XL;
        let folders = config.synth_config.soundfont_folders().clone();

        let left_h = 70.0
            + self.banks.len().max(1) as f32 * (ROW_H + 4.0)
            + 50.0
            + 30.0
            + folders.len().max(1) as f32 * 30.0;
        let right_h = 70.0 + PRESET_ROWS as f32 * (ROW_H - 2.0) + 60.0;
        let panel_h = left_h.max(right_h) + spacing::XL;
        GlassPanel::new(x, y, width, panel_h).render();

        // ---- left column: banks
        ply_fonts::draw_headline(
            "Sound banks",
            left_x,
            y + spacing::XL + 16.0,
            20.0,
            text_color(colors::PRIMARY, 1.0),
        );
        let selected = config.bank_selection().map(|s| s.path.clone());
        let mut row_y = y + 60.0;
        let tag_x = left_x + col_w - 90.0;
        if self.banks.is_empty() {
            ply_fonts::draw_body(
                "No sound banks found",
                left_x,
                row_y + 20.0,
                13.0,
                text_color(colors::ON_SURFACE_VARIANT, 0.7),
            );
            row_y += ROW_H + 4.0;
        }
        let banks = self.banks.clone();
        for entry in &banks {
            let state = self.row_state(entry);
            let hovered = inside(mx, my, left_x, row_y, col_w, ROW_H);
            let is_high = self.highlighted.as_ref() == Some(&entry.path);
            let is_sel = selected.as_ref() == Some(&entry.path) && state != BankRowState::Missing;
            let bg = if is_high { colors::SECONDARY } else { colors::SURFACE_CONTAINER };
            draw_rectangle(
                left_x,
                row_y,
                col_w,
                ROW_H,
                text_color(bg, if is_high { 0.25 } else if hovered { 0.6 } else { 0.3 }),
            );
            let label = bank_row_label(entry, state);
            let dim = matches!(state, BankRowState::Unreadable | BankRowState::Missing);
            ply_fonts::draw_body(
                &format!("{}{}", if is_sel { "● " } else { "" }, shorten(&label, 34)),
                left_x + spacing::SM,
                row_y + 21.0,
                13.0,
                text_color(
                    if dim { colors::ERROR } else { colors::ON_SURFACE },
                    if hovered || is_high { 1.0 } else { 0.8 },
                ),
            );
            ply_fonts::draw_body(
                source_tag(entry.source),
                tag_x,
                row_y + 21.0,
                11.0,
                text_color(colors::ON_SURFACE_VARIANT, 0.8),
            );

            if entry.source == BankSource::Imported {
                if self.confirm_remove.as_ref() == Some(&entry.path) {
                    let yes_x = left_x + col_w - 150.0;
                    draw_rectangle(yes_x - 4.0, row_y, 150.0 + 4.0, ROW_H, text_color(colors::SURFACE_CONTAINER_HIGHEST, 0.95));
                    ply_fonts::draw_body("Remove?", yes_x, row_y + 21.0, 12.0, text_color(colors::ON_SURFACE, 1.0));
                    let yes = inside(mx, my, yes_x + 60.0, row_y, 40.0, ROW_H);
                    let no = inside(mx, my, yes_x + 104.0, row_y, 40.0, ROW_H);
                    ply_fonts::draw_body("Yes", yes_x + 62.0, row_y + 21.0, 12.0, text_color(colors::ERROR, if yes { 1.0 } else { 0.7 }));
                    ply_fonts::draw_body("No", yes_x + 108.0, row_y + 21.0, 12.0, text_color(colors::ON_SURFACE, if no { 1.0 } else { 0.7 }));
                    if mouse_pressed {
                        if yes {
                            interaction = SettingsInteraction::PianoSoundRemove(entry.path.clone());
                            self.confirm_remove = None;
                        } else if no {
                            self.confirm_remove = None;
                        }
                    }
                    row_y += ROW_H + 4.0;
                    continue;
                } else if hovered {
                    let del_x = tag_x - 24.0;
                    let del_hot = inside(mx, my, del_x, row_y, 22.0, ROW_H);
                    ply_fonts::draw_body("×", del_x + 4.0, row_y + 22.0, 16.0, text_color(colors::ERROR, if del_hot { 1.0 } else { 0.5 }));
                    if del_hot && mouse_pressed {
                        self.confirm_remove = Some(entry.path.clone());
                        row_y += ROW_H + 4.0;
                        continue;
                    }
                }
            }

            if hovered && mouse_pressed {
                self.highlighted = Some(entry.path.clone());
                self.preset_scroll = 0;
            }
            row_y += ROW_H + 4.0;
        }

        row_y += spacing::SM;
        if self.button(
            if self.importing { "Importing…" } else { "Import…" },
            left_x,
            row_y,
            110.0,
            !self.importing,
            mx,
            my,
            mouse_pressed,
        ) {
            interaction = SettingsInteraction::PianoSoundImport;
        }
        if self.button("+ Add folder", left_x + 122.0, row_y, 130.0, true, mx, my, mouse_pressed) {
            interaction = SettingsInteraction::AddSoundFontFolder;
        }
        row_y += 34.0 + spacing::LG;

        ply_fonts::draw_body("Bank folders", left_x, row_y, 13.0, text_color(colors::ON_SURFACE_VARIANT, 1.0));
        row_y += 8.0;
        if folders.is_empty() {
            ply_fonts::draw_body("No folders configured", left_x, row_y + 18.0, 12.0, text_color(colors::ON_SURFACE_VARIANT, 0.5));
        }
        for (idx, folder) in folders.iter().enumerate() {
            let hovered = inside(mx, my, left_x, row_y, col_w, 26.0);
            draw_rectangle(left_x, row_y, col_w, 26.0, text_color(colors::SURFACE_CONTAINER, if hovered { 0.6 } else { 0.3 }));
            let s = folder.to_string_lossy();
            let tail: String = if s.chars().count() > 44 {
                format!("…{}", s.chars().skip(s.chars().count() - 43).collect::<String>())
            } else {
                s.to_string()
            };
            ply_fonts::draw_body(&tail, left_x + spacing::SM, row_y + 18.0, 11.0, text_color(colors::ON_SURFACE, 0.8));
            if hovered {
                let del_x = left_x + col_w - 24.0;
                let del_hot = inside(mx, my, del_x, row_y, 22.0, 26.0);
                ply_fonts::draw_body("×", del_x + 4.0, row_y + 19.0, 16.0, text_color(colors::ERROR, if del_hot { 1.0 } else { 0.5 }));
                if del_hot && mouse_pressed {
                    interaction = SettingsInteraction::RemoveSoundFontFolder(idx);
                }
            }
            row_y += 30.0;
        }

        // ---- right column: presets of the highlighted bank
        let high = self
            .highlighted
            .as_ref()
            .and_then(|h| banks.iter().find(|b| &b.path == h))
            .cloned();
        ply_fonts::draw_headline(
            "Instrument",
            right_x,
            y + spacing::XL + 16.0,
            20.0,
            text_color(colors::PRIMARY, 1.0),
        );
        let show_all = config.sound().show_all_instruments;
        let mut py = y + 60.0;
        if let Some(entry) = high {
            let state = self.row_state(&entry);
            match (state, self.preset_rows(&entry, show_all)) {
                (BankRowState::Missing, _) => {
                    ply_fonts::draw_body(
                        "This file is gone; the bundled bank plays instead.",
                        right_x,
                        py + 18.0,
                        13.0,
                        text_color(colors::ERROR, 1.0),
                    );
                }
                (BankRowState::Unreadable, _) => {
                    ply_fonts::draw_body(
                        "This bank cannot be read and cannot be selected.",
                        right_x,
                        py + 18.0,
                        13.0,
                        text_color(colors::ERROR, 1.0),
                    );
                }
                (_, None) => {
                    ply_fonts::draw_body("Reading presets…", right_x, py + 18.0, 13.0, text_color(colors::ON_SURFACE_VARIANT, 0.8));
                }
                (_, Some((presets, found_piano))) => {
                    if !found_piano {
                        ply_fonts::draw_body(
                            "No piano found in this bank",
                            right_x,
                            py + 14.0,
                            13.0,
                            text_color(colors::SECONDARY, 1.0),
                        );
                        py += 24.0;
                    }
                    let max_scroll = presets.len().saturating_sub(PRESET_ROWS);
                    self.preset_scroll = self.preset_scroll.min(max_scroll);
                    let sel = config.bank_selection();
                    for p in presets.iter().skip(self.preset_scroll).take(PRESET_ROWS) {
                        let hovered = inside(mx, my, right_x, py, col_w, ROW_H - 4.0);
                        let is_sel = sel.is_some_and(|s| {
                            s.path == entry.path && s.bank == p.bank && s.program == p.program
                        });
                        draw_rectangle(
                            right_x,
                            py,
                            col_w,
                            ROW_H - 4.0,
                            text_color(
                                if is_sel { colors::SECONDARY } else { colors::SURFACE_CONTAINER },
                                if is_sel { 0.3 } else if hovered { 0.6 } else { 0.3 },
                            ),
                        );
                        ply_fonts::draw_body(
                            &format!("{}{}", if is_sel { "● " } else { "" }, shorten(&p.name, 30)),
                            right_x + spacing::SM,
                            py + 19.0,
                            13.0,
                            text_color(colors::ON_SURFACE, if hovered { 1.0 } else { 0.85 }),
                        );
                        ply_fonts::draw_body(
                            &format!("{}:{}", p.bank, p.program),
                            right_x + col_w - 60.0,
                            py + 19.0,
                            11.0,
                            text_color(colors::ON_SURFACE_VARIANT, 0.7),
                        );
                        if hovered && mouse_pressed {
                            interaction = SettingsInteraction::PianoSoundSelect {
                                path: entry.path.clone(),
                                bank: p.bank,
                                program: p.program,
                            };
                        }
                        py += ROW_H - 2.0;
                    }
                    if presets.len() > PRESET_ROWS {
                        ply_fonts::draw_body(
                            &format!(
                                "{}–{} of {} (scroll)",
                                self.preset_scroll + 1,
                                (self.preset_scroll + PRESET_ROWS).min(presets.len()),
                                presets.len()
                            ),
                            right_x,
                            py + 14.0,
                            11.0,
                            text_color(colors::ON_SURFACE_VARIANT, 0.7),
                        );
                    }
                }
            }
        }
        let toggle_y = y + panel_h - 50.0;
        if self.selector_row(
            "Show all instruments",
            if show_all { "On" } else { "Off" },
            right_x,
            toggle_y,
            col_w,
            mx,
            my,
            mouse_pressed,
        ) {
            interaction = SettingsInteraction::PianoSoundShowAll(!show_all);
        }

        (y + panel_h + spacing::LG, interaction)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_tone_panel(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        config: &Config,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
        mouse_down: bool,
    ) -> (f32, SettingsInteraction) {
        let panel_h = 330.0;
        GlassPanel::new(x, y, width, panel_h).render();
        ply_fonts::draw_headline("Tone", x + spacing::XL, y + spacing::XL + 16.0, 20.0, text_color(colors::PRIMARY, 1.0));

        let mut interaction = SettingsInteraction::None;
        let row_x = x + spacing::XL;
        let row_w = width - spacing::XL * 2.0;
        let sel_path = config.bank_selection().map(|s| s.path.clone());
        let tone = sel_path
            .as_deref()
            .map(|p| config.tone_for(p))
            .unwrap_or_default();

        // Preview + status line
        let preview_y = y + 56.0;
        let preview_label = if self.previewing { "■ Stop preview" } else { "▶ Preview" };
        let target = self.preview_target(config);
        let can = self.can_preview && target.is_some();
        if self.button(preview_label, row_x, preview_y, 150.0, can, mx, my, mouse_pressed)
            && let Some((path, preset)) = target
        {
            interaction = SettingsInteraction::PianoSoundPreview { path, preset };
        }
        let status = match &self.status {
            _ if !self.can_preview => "Preview is off while a song is playing".to_string(),
            BankStatus::Loading(p) => format!("Loading {}…", file_name_of(p)),
            BankStatus::Failed(p, _) => format!("Unreadable: {}", file_name_of(p)),
            _ => self.notice.clone().unwrap_or_default(),
        };
        ply_fonts::draw_body(&status, row_x + 166.0, preview_y + 23.0, 13.0, text_color(colors::ON_SURFACE_VARIANT, 1.0));

        let mut ry = preview_y + 46.0;
        if self.selector_row("Room", room_label(tone.room), row_x, ry, row_w, mx, my, mouse_pressed) {
            interaction = SettingsInteraction::PianoSoundTone(ToneV1 { room: next_room(tone.room), ..tone });
        }
        ry += 52.0;
        if self.selector_row("Touch", touch_label(tone.touch), row_x, ry, row_w, mx, my, mouse_pressed) {
            interaction = SettingsInteraction::PianoSoundTone(ToneV1 { touch: next_touch(tone.touch), ..tone });
        }
        ry += 52.0 + 14.0;
        if let Some(v) = self.slider(
            &format!("Tuning: A4 = {} Hz", tone.a4_hz.round() as i32),
            tone.a4_hz,
            430.0,
            450.0,
            1.0,
            row_x,
            ry,
            row_w,
            mx,
            my,
            mouse_down,
        ) {
            interaction = SettingsInteraction::PianoSoundTone(ToneV1 { a4_hz: v, ..tone });
        }
        ry += 56.0;
        if let Some(v) = self.slider(
            &format!("Volume: {:+.1} dB", tone.trim_db),
            tone.trim_db,
            -12.0,
            6.0,
            0.5,
            row_x,
            ry,
            row_w,
            mx,
            my,
            mouse_down,
        ) {
            interaction = SettingsInteraction::PianoSoundTone(ToneV1 { trim_db: v, ..tone });
        }

        (y + panel_h + spacing::LG, interaction)
    }
}

fn file_name_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl SettingsPage for PianoSoundPage {
    fn title(&self) -> &str {
        "Piano sound"
    }

    fn description(&self) -> &str {
        "Import, pick, preview and tune the piano sound bank"
    }

    fn render(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        _height: f32,
        config: &Config,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
        mouse_down: bool,
    ) -> SettingsInteraction {
        self.cache.poll();
        if self.needs_refresh {
            self.refresh(config);
        }
        let content_x = x + spacing::XL;
        let content_width = width - spacing::XL * 2.0;
        let my = my + self.scroll_offset;
        self.last_mouse = (mx, my);
        let current_y = self.render_header(content_x, y - self.scroll_offset, content_width);

        let (next_y, interaction) =
            self.render_banks_panel(content_x, current_y, content_width, config, mx, my, mouse_pressed);
        if !matches!(interaction, SettingsInteraction::None) {
            return interaction;
        }
        let (_, interaction) = self.render_tone_panel(
            content_x,
            next_y,
            content_width,
            config,
            mx,
            my,
            mouse_pressed,
            mouse_down,
        );
        interaction
    }

    fn handle_scroll(&mut self, delta: f32) {
        // Over the preset list the wheel scrolls the list, elsewhere the page.
        if self.preset_list_hot() {
            if delta > 0.0 {
                self.preset_scroll = self.preset_scroll.saturating_sub(1);
            } else {
                self.preset_scroll += 1;
            }
        } else {
            self.scroll_offset = (self.scroll_offset - delta * 20.0).max(0.0);
        }
    }
}

impl PianoSoundPage {
    fn preset_list_hot(&self) -> bool {
        // The right half of the banks panel, below the header.
        let (mx, my) = self.last_mouse;
        let half = crate::virtual_resolution::vw() / 2.0;
        mx > half && my > 120.0 && my < 120.0 + PRESET_ROWS as f32 * ROW_H + 40.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str) -> BankEntry {
        BankEntry {
            path: PathBuf::from(format!("/b/{name}.sf2")),
            name: name.to_string(),
            source: BankSource::Folder,
            format: BankFormat::Sf2,
        }
    }

    #[test]
    fn row_labels() {
        let e = entry("Grand");
        assert_eq!(bank_row_label(&e, BankRowState::Normal), "Grand");
        assert_eq!(bank_row_label(&e, BankRowState::Loading), "Grand · Loading…");
        assert_eq!(bank_row_label(&e, BankRowState::Unreadable), "Unreadable: Grand");
        assert_eq!(bank_row_label(&e, BankRowState::Missing), "Missing: Grand");
    }

    #[test]
    fn room_touch_cycle() {
        let mut r = RoomV1::Dry;
        for _ in 0..3 {
            r = next_room(r);
        }
        assert_eq!(r, RoomV1::Dry);
        assert_eq!(room_label(RoomV1::SmallRoom), "Small room");
        let mut t = TouchV1::Soft;
        for _ in 0..4 {
            t = next_touch(t);
        }
        assert_eq!(t, TouchV1::Soft);
        assert_eq!(touch_label(TouchV1::Fixed), "Fixed");
    }
}
