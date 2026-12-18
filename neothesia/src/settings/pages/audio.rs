use crate::scene::ply_fonts;
use crate::settings::interaction::SettingsInteraction;
use crate::settings::page::SettingsPage;
use crate::ui::components::GlassPanel;
use crate::gfx::prelude::*;
use neothesia_core::config::Config;
use neothesia_core::design::{colors, effects, radius, sizes, spacing};

pub struct AudioPage {
    scroll_offset: f32,
    main_volume: f32,
    metronome_volume: f32,
    midi_gain: f32,
    synth_volume: f32,
}

impl AudioPage {
    pub fn new() -> Self {
        Self {
            scroll_offset: 0.0,
            main_volume: 0.75,
            metronome_volume: 0.5,
            midi_gain: 0.8,
            synth_volume: 0.7,
        }
    }

    fn render_header(&self, x: f32, y: f32, width: f32) -> f32 {
        let (title_r, title_g, title_b) = colors::to_normalized(colors::ON_SURFACE);
        ply_fonts::draw_headline(
            "Audio",
            x,
            y + 28.0,
            24.0,
            Color::new(title_r, title_g, title_b, 1.0),
        );

        let line_x = x + 70.0;
        let line_w = width - 70.0;
        let (line_r, line_g, line_b) = colors::to_normalized(colors::OUTLINE_VARIANT);
        draw_rectangle(
            line_x,
            y + 22.0,
            line_w,
            1.0,
            Color::new(line_r, line_g, line_b, 0.2),
        );

        y + 56.0
    }

    fn render_mixer_section(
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
        let panel = GlassPanel::new(x, y, width, 320.0);
        panel.render();

        let (title_r, title_g, title_b) = colors::to_normalized(colors::PRIMARY);
        ply_fonts::draw_headline(
            "Obsidian Mixer",
            x + spacing::XL,
            y + spacing::XL + 16.0,
            20.0,
            Color::new(title_r, title_g, title_b, 1.0),
        );

        let (sub_r, sub_g, sub_b) = colors::to_normalized(colors::ON_SURFACE_VARIANT);
        ply_fonts::draw_body(
            "Real-time audio control",
            x + spacing::XL,
            y + spacing::XL + 36.0,
            14.0,
            Color::new(sub_r, sub_g, sub_b, 1.0),
        );

        let slider_x = x + spacing::XL;
        let slider_w = width - spacing::XL * 2.0;
        let slider_spacing = 75.0;

        let main_vol_changed = self.render_vertical_slider(
            slider_x,
            y + 80.0,
            60.0,
            140.0,
            "Main",
            self.main_volume,
            mx,
            my,
            mouse_pressed,
            mouse_down,
        );
        if let Some(val) = main_vol_changed {
            self.main_volume = val;
        }

        let metronome_changed = self.render_vertical_slider(
            slider_x + slider_spacing,
            y + 80.0,
            60.0,
            140.0,
            "Metro",
            self.metronome_volume,
            mx,
            my,
            mouse_pressed,
            mouse_down,
        );
        if let Some(val) = metronome_changed {
            self.metronome_volume = val;
        }

        let midi_gain_changed = self.render_vertical_slider(
            slider_x + slider_spacing * 2.0,
            y + 80.0,
            60.0,
            140.0,
            "MIDI",
            self.midi_gain,
            mx,
            my,
            mouse_pressed,
            mouse_down,
        );
        if let Some(val) = midi_gain_changed {
            self.midi_gain = val;
        }

        let synth_changed = self.render_vertical_slider(
            slider_x + slider_spacing * 3.0,
            y + 80.0,
            60.0,
            140.0,
            "Synth",
            self.synth_volume,
            mx,
            my,
            mouse_pressed,
            mouse_down,
        );
        if let Some(val) = synth_changed {
            self.synth_volume = val;
        }

        let viz_y = y + 230.0;
        let viz_w = slider_w;
        let viz_h = 60.0;
        let (viz_r, viz_g, viz_b) = colors::to_normalized(colors::SURFACE_CONTAINER_LOW);
        draw_rectangle(
            slider_x,
            viz_y,
            viz_w,
            viz_h,
            Color::new(viz_r, viz_g, viz_b, 1.0),
        );

        let channel_count = 4;
        let channel_w = (viz_w - (channel_count - 1) as f32 * spacing::SM) / channel_count as f32;
        let channel_values = [
            self.main_volume,
            self.metronome_volume,
            self.midi_gain,
            self.synth_volume,
        ];
        let channel_colors = [
            colors::to_normalized(colors::PRIMARY),
            colors::to_normalized(colors::SECONDARY),
            colors::to_normalized(colors::TERTIARY),
            colors::to_normalized((100, 200, 100)),
        ];
        let channel_names = ["Main", "Metro", "MIDI", "Synth"];

        for (i, (value, (cr, cg, cb))) in
            channel_values.iter().zip(channel_colors.iter()).enumerate()
        {
            let ch_x = slider_x + i as f32 * (channel_w + spacing::SM);
            let bar_count = 8;
            let bar_w = (channel_w - (bar_count - 1) as f32 * 2.0) / bar_count as f32;

            for j in 0..bar_count {
                let intensity =
                    value * (0.5 + 0.5 * ((j as f32 * 0.8 + i as f32 * 1.2).sin() * 0.5 + 0.5));
                let bar_h = viz_h * intensity * 0.9;
                let bar_x = ch_x + j as f32 * (bar_w + 2.0);
                let bar_y = viz_y + viz_h - bar_h;

                draw_rectangle(bar_x, bar_y, bar_w, bar_h, Color::new(*cr, *cg, *cb, 0.8));
            }

            let (label_r, label_g, label_b) = colors::to_normalized(colors::ON_SURFACE_VARIANT);
            ply_fonts::draw_body(
                channel_names[i],
                ch_x + 2.0,
                viz_y + viz_h + 14.0,
                10.0,
                Color::new(label_r, label_g, label_b, 1.0),
            );
        }

        let interaction = if synth_changed.is_some() {
            SettingsInteraction::AudioGainChanged(self.synth_volume)
        } else if midi_gain_changed.is_some() {
            SettingsInteraction::AudioGainChanged(self.midi_gain)
        } else {
            SettingsInteraction::None
        };

        (y + 320.0 + spacing::LG, interaction)
    }

    fn render_vertical_slider(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        label: &str,
        value: f32,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
        mouse_down: bool,
    ) -> Option<f32> {
        let track_w = 8.0;
        let track_x = x + (width - track_w) / 2.0;
        let track_y = y + 20.0;
        let track_h = height - 40.0;

        let (track_r, track_g, track_b) = colors::to_normalized(colors::SURFACE_CONTAINER_HIGHEST);
        draw_rectangle(
            track_x,
            track_y,
            track_w,
            track_h,
            Color::new(track_r, track_g, track_b, 1.0),
        );

        let fill_h = track_h * value.clamp(0.0, 1.0);
        let (fill_r, fill_g, fill_b) = colors::to_normalized(colors::SECONDARY);
        draw_rectangle(
            track_x,
            track_y + track_h - fill_h,
            track_w,
            fill_h,
            Color::new(fill_r, fill_g, fill_b, 1.0),
        );

        let thumb_radius = 10.0;
        let thumb_y = track_y + track_h - fill_h;
        let (thumb_r, thumb_g, thumb_b) = colors::to_normalized(colors::SECONDARY);
        draw_circle(
            track_x + track_w / 2.0,
            thumb_y,
            thumb_radius,
            Color::new(thumb_r, thumb_g, thumb_b, 1.0),
        );

        let (label_r, label_g, label_b) = colors::to_normalized(colors::ON_SURFACE_VARIANT);
        ply_fonts::draw_body(
            label,
            x,
            y + height - 4.0,
            11.0,
            Color::new(label_r, label_g, label_b, 1.0),
        );

        let pct = format!("{}%", (value * 100.0).round());
        let pct_w = measure_text(&pct, ply_fonts::body_font(), 11, 1.0).width;
        ply_fonts::draw_body(
            &pct,
            x + (width - pct_w) / 2.0,
            y + 12.0,
            11.0,
            Color::new(label_r, label_g, label_b, 1.0),
        );

        let is_hovered = mx >= track_x - thumb_radius
            && mx <= track_x + track_w + thumb_radius
            && my >= track_y - thumb_radius
            && my <= track_y + track_h + thumb_radius;

        if (is_hovered && mouse_pressed) || (is_hovered && mouse_down) {
            let relative_y = my - track_y;
            let new_value = 1.0 - (relative_y / track_h).clamp(0.0, 1.0);
            Some(new_value)
        } else {
            None
        }
    }
}

impl SettingsPage for AudioPage {
    fn title(&self) -> &str {
        "Audio"
    }

    fn description(&self) -> &str {
        "Configure the mixer"
    }

    fn render(
        &mut self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        config: &Config,
        mx: f32,
        my: f32,
        mouse_pressed: bool,
        mouse_down: bool,
    ) -> SettingsInteraction {
        let content_x = x + spacing::XL;
        let content_width = width - spacing::XL * 2.0;
        let my = my + self.scroll_offset;
        let current_y = self.render_header(content_x, y - self.scroll_offset, content_width);

        let (_, interaction) = self.render_mixer_section(
            content_x,
            current_y,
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
        self.scroll_offset = (self.scroll_offset - delta * 20.0).max(0.0);
    }
}
