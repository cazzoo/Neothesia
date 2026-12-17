//! Profile screen: level, streak, 12-week calendar, challenges, achievements and totals.

use crate::NeothesiaEvent;
use crate::context_macroquad::MacroquadContext;
use crate::progress::achievements::AchGroup;
use crate::progress::engine::ProfileSnapshot;
use crate::progress::toasts::challenge_title;
use crate::scene::courses::ui;
use crate::scene::ply_fonts;
use crate::scene::ply_scene::PlyScene;
use crate::ui::components::{Header, NavItem};
use crate::virtual_resolution::{vh, vmouse, vw};
use macroquad::prelude::*;
use neothesia_core::design::colors;
use std::time::Duration;

const LEFT: f32 = 80.0;

pub struct ProfileScene {
    snap: Option<ProfileSnapshot>,
    scroll: f32,
    pending: Option<NeothesiaEvent>,
    header: Header,
}

impl ProfileScene {
    pub fn new(ctx: &mut MacroquadContext) -> Self {
        ctx.progress_touch();
        Self {
            snap: ctx.progress.as_ref().map(|e| e.snapshot()),
            scroll: 0.0,
            pending: None,
            header: Header::for_page(NavItem::Profile),
        }
    }
}

fn faded(c: (u8, u8, u8), alpha: f32) -> Color {
    let mut col = ui::rgb(c);
    col.a = alpha;
    col
}

fn bar(x: f32, y: f32, w: f32, h: f32, frac: f32, fill: (u8, u8, u8)) {
    draw_rectangle(x, y, w, h, ui::rgb(colors::SURFACE_CONTAINER_HIGHEST));
    draw_rectangle(x, y, w * frac.clamp(0.0, 1.0), h, ui::rgb(fill));
}

fn section_title(text: &str, y: f32) {
    ply_fonts::draw_headline(text, LEFT, y, 24.0, ui::rgb(colors::ON_SURFACE));
}

impl PlyScene for ProfileScene {
    fn route(&self) -> Option<crate::nav::Route> {
        Some(crate::nav::Route::Profile)
    }

    fn update(&mut self, _ctx: &mut MacroquadContext, _delta: Duration) -> Option<NeothesiaEvent> {
        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::Back);
        }
        self.scroll = (self.scroll - mouse_wheel().1 * 40.0).max(0.0);
        self.pending.take()
    }

    fn render(&mut self, ctx: &mut MacroquadContext) {
        clear_background(ui::rgb(colors::BACKGROUND));
        self.render_content(ctx);
        // Drawn last: scrolled content passes under it.
        let (mx, my) = vmouse();
        if let Some(nav) = self
            .header
            .render(mx, my, is_mouse_button_pressed(MouseButton::Left))
            .filter(|n| *n != NavItem::Profile)
        {
            self.pending = Some(nav.event(None));
        }
    }
}

impl ProfileScene {
    fn render_content(&mut self, ctx: &mut MacroquadContext) {
        let input = ui::content_input();
        let Some(snap) = self.snap.clone() else {
            ui::title("Profile", LEFT, 80.0 + ui::BELOW_HEADER);
            ui::body("Progress could not be loaded.", LEFT, 130.0 + ui::BELOW_HEADER, 18.0);
            return;
        };

        let width = vw() - 2.0 * LEFT;
        let mut y = 80.0 + ui::BELOW_HEADER - self.scroll;

        ui::title("Profile", LEFT, y);
        y += 50.0;

        // Level
        ply_fonts::draw_headline(&format!("Level {}", snap.level), LEFT, y, 30.0, ui::rgb(colors::PRIMARY));
        y += 16.0;
        bar(LEFT, y, width, 14.0, snap.xp_into_level as f32 / snap.level_cost.max(1) as f32, colors::PRIMARY);
        y += 36.0;
        ui::body(
            &format!(
                "{} XP to level {}  \u{00b7}  {} XP in total",
                snap.level_cost - snap.xp_into_level,
                snap.level + 1,
                snap.total_xp
            ),
            LEFT,
            y,
            16.0,
        );
        y += 44.0;

        // Streak
        section_title("Streak", y);
        y += 32.0;
        let s = &snap.streak;
        ui::body(
            &format!(
                "{} {} \u{00b7} longest {} \u{00b7} freezes {}/2{}",
                s.current,
                if s.current == 1 { "day" } else { "days" },
                s.longest,
                s.freezes,
                if s.today_counted { " \u{00b7} today counted" } else { "" }
            ),
            LEFT,
            y,
            18.0,
        );
        y += 24.0;

        // Calendar: 12 weeks, oldest left; shade = minutes, counted days in the accent colour.
        let cell = 18.0;
        let gap = 4.0;
        for (i, d) in snap.calendar.iter().enumerate() {
            let (col, row) = (i / 7, i % 7);
            let cx = LEFT + col as f32 * (cell + gap);
            let cy = y + row as f32 * (cell + gap);
            let color = if d.counted {
                ui::rgb(colors::PRIMARY)
            } else if d.active_secs > 0.0 {
                faded(colors::SECONDARY, (0.25 + d.active_secs / 600.0).min(0.75))
            } else {
                ui::rgb(colors::SURFACE_CONTAINER_HIGH)
            };
            draw_rectangle(cx, cy, cell, cell, color);
        }
        y += 7.0 * (cell + gap) + 30.0;

        // Challenges
        section_title("Challenges", y);
        y += 36.0;
        let now = crate::progress::clock_now().0;
        let mut swap: Option<usize> = None;
        for (i, c) in snap.daily.iter().chain(snap.weekly.iter()).enumerate() {
            let is_weekly = c.weekly;
            draw_rectangle(LEFT, y, width, 64.0, ui::rgb(colors::SURFACE_CONTAINER));
            let title = format!("{}{}", if is_weekly { "Weekly: " } else { "" }, challenge_title(c));
            ply_fonts::draw_body(&title, LEFT + 16.0, y + 26.0, 18.0, ui::rgb(colors::ON_SURFACE));
            bar(
                LEFT + 16.0,
                y + 40.0,
                width - 260.0,
                10.0,
                c.progress as f32 / c.target.max(1) as f32,
                if c.done { colors::SECONDARY } else { colors::PRIMARY },
            );
            ui::body(
                &if c.done {
                    format!("Done  +{} XP", c.reward)
                } else {
                    format!("{}/{}  +{} XP", c.progress, c.target, c.reward)
                },
                LEFT + width - 220.0,
                y + 26.0,
                16.0,
            );
            if !is_weekly && !c.done && snap.swap_available
                && ui::button("Swap", LEFT + width - 100.0, y + 20.0, 84.0, 36.0, false, input)
            {
                swap = Some(i);
            }
            y += 74.0;
        }
        y += 10.0;

        // Achievements by group
        section_title("Achievements", y);
        y += 36.0;
        let cols = 3;
        let cw = (width - 2.0 * 16.0) / cols as f32;
        for group in AchGroup::ALL {
            ui::body(group.label(), LEFT, y, 16.0);
            y += 12.0;
            let items: Vec<_> = snap.achievements.iter().filter(|a| a.def.group == group).collect();
            for (n, a) in items.iter().enumerate() {
                let (col, row) = (n % cols, n / cols);
                let x = LEFT + col as f32 * (cw + 16.0);
                let ay = y + row as f32 * 70.0;
                let secret = a.def.hidden && !a.unlocked;
                let fill = if a.unlocked { colors::SURFACE_CONTAINER_HIGHEST } else { colors::SURFACE_CONTAINER };
                draw_rectangle(x, ay, cw, 62.0, ui::rgb(fill));
                if a.unlocked {
                    draw_rectangle(x, ay, 3.0, 62.0, ui::rgb(colors::PRIMARY));
                }
                let text_color = if a.unlocked { colors::ON_SURFACE } else { colors::ON_SURFACE_VARIANT };
                ply_fonts::draw_body(
                    if secret { "???" } else { a.def.name },
                    x + 14.0,
                    ay + 24.0,
                    18.0,
                    ui::rgb(text_color),
                );
                let line = if secret {
                    "Hidden".to_string()
                } else if let (false, Some((done, goal))) = (a.unlocked, a.progress) {
                    format!("{} \u{00b7} {done}/{goal}", a.def.description)
                } else {
                    a.def.description.to_string()
                };
                ui::body(&line, x + 14.0, ay + 48.0, 13.0);
            }
            y += (items.len().div_ceil(cols)) as f32 * 70.0 + 14.0;
        }

        // Totals
        section_title("Totals", y);
        y += 32.0;
        let t = &snap.totals;
        ui::body(
            &format!(
                "{} minutes played \u{00b7} {} notes hit \u{00b7} {} lessons finished \u{00b7} {} songs played",
                t.minutes, t.notes_hit, t.lessons, t.songs
            ),
            LEFT,
            y,
            18.0,
        );
        y += 60.0;

        // Allow scrolling to the bottom of the content.
        let content_h = y + self.scroll;
        self.scroll = self.scroll.min((content_h - vh() + 40.0).max(0.0));

        if let Some(i) = swap
            && let Some(engine) = ctx.progress.as_mut()
        {
            let (ok, rewards) = engine.swap_challenge(i, now);
            if ok {
                self.snap = Some(engine.snapshot());
            }
            ctx.take_rewards(rewards);
        }
    }
}
