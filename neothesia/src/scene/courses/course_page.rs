//! Courses screen (course list, unit path, lesson details) and Today's practice.

use super::{chord_warning, hand_name, is_mic_only, load_all_courses, today, ui};
use crate::context::Context;
use crate::course::{
    Course, Hands, LessonProgress, PracticePart, is_unlocked, todays_practice,
};
use crate::scene::ply_scene::PlyScene;
use crate::ui::components::{Header, NavItem};
use crate::virtual_resolution::{vh, vmouse, vw};
use ui::BELOW_HEADER as T;
use crate::NeothesiaEvent;
use crate::gfx::prelude::*;
use neothesia_core::design::colors;
use std::time::Duration;

fn load_progress(ctx: &Context, courses: &[Course]) -> Vec<Vec<LessonProgress>> {
    courses
        .iter()
        .map(|c| {
            ctx.song_library_db
                .lesson_progress(&c.id)
                .unwrap_or_else(|e| {
                    log::warn!("Could not read lesson progress for '{}': {e}", c.id);
                    Vec::new()
                })
        })
        .collect()
}

fn stars_of(progress: &[LessonProgress], lesson_id: &str) -> u8 {
    progress
        .iter()
        .find(|p| p.lesson_id == lesson_id)
        .map(|p| p.best_stars)
        .unwrap_or(0)
}

enum View {
    Courses,
    Units(usize),
    Lesson(usize, String),
}

pub struct CoursesScene {
    courses: Vec<Course>,
    progress: Vec<Vec<LessonProgress>>,
    view: View,
    scroll: f32,
    mic_only: bool,
    /// Ids of the player's own courses (the ones that can be shared).
    shareable: std::collections::HashSet<String>,
    pending: Option<NeothesiaEvent>,
    header: Header,
}

impl CoursesScene {
    pub fn new(ctx: &mut Context) -> Self {
        ctx.lesson = None;
        ctx.practice_run = false;
        ctx.practice_queue.clear();
        let courses = load_all_courses();
        let progress = load_progress(ctx, &courses);
        Self {
            courses,
            progress,
            view: View::Courses,
            scroll: 0.0,
            mic_only: is_mic_only(&ctx.midi_input.devices()),
            shareable: crate::community::share::user_courses().into_iter().map(|(c, _)| c.id).collect(),
            pending: None,
            header: Header::for_page(NavItem::Courses),
        }
    }

    /// Show one course's lesson path (when it exists).
    pub fn open_course(&mut self, id: &str) {
        if let Some(i) = self.courses.iter().position(|c| c.id == id) {
            self.view = View::Units(i);
        }
    }

    /// Back: one level up inside Courses, else to the previous page.
    fn back(&mut self) {
        match self.view {
            View::Courses => self.pending = Some(NeothesiaEvent::Back),
            View::Units(_) => self.view = View::Courses,
            View::Lesson(c, _) => self.view = View::Units(c),
        }
        self.scroll = 0.0;
    }
}

impl PlyScene for CoursesScene {
    fn route(&self) -> Option<crate::nav::Route> {
        let course = match &self.view {
            View::Courses => None,
            View::Units(c) | View::Lesson(c, _) => self.courses.get(*c).map(|c| c.id.clone()),
        };
        Some(crate::nav::Route::Courses { course })
    }

    fn update(&mut self, _ctx: &mut Context, _delta: Duration) -> Option<NeothesiaEvent> {
        let (_, wheel) = mouse_wheel();
        self.scroll = (self.scroll - wheel * 20.0).max(0.0);

        if is_key_pressed(KeyCode::Escape) {
            self.back();
        }
        self.pending.take()
    }

    fn render(&mut self, _ctx: &mut Context) {
        clear_background(ui::rgb(colors::BACKGROUND));
        let input = ui::content_input();
        let left = 80.0;

        match &self.view {
            View::Courses => self.render_courses(left, input),
            View::Units(c) => self.render_units(*c, left, input),
            View::Lesson(c, id) => self.render_lesson(*c, id.clone(), left, input),
        }

        // Drawn last: scrolled content passes under it.
        let (mx, my) = vmouse();
        match self.header.render(mx, my, is_mouse_button_pressed(MouseButton::Left)) {
            Some(NavItem::Back) => self.back(),
            Some(NavItem::Courses) => {
                self.view = View::Courses;
                self.scroll = 0.0;
            }
            Some(nav) => self.pending = Some(nav.event(None)),
            None => {}
        }
    }
}

impl CoursesScene {
    fn render_courses(&mut self, left: f32, input: (f32, f32, bool)) {
        ui::title("Courses", left, 80.0 + T - self.scroll);
        if self.courses.is_empty() {
            ui::body("No courses found.", left, 150.0 + T, 18.0);
            return;
        }
        let mut open = None;
        for (i, course) in self.courses.iter().enumerate() {
            let y = 120.0 + T + i as f32 * 110.0 - self.scroll;
            let total = course.lessons().count();
            let done = self.progress[i].iter().filter(|p| p.best_stars >= 1).count();
            draw_rectangle(left, y, vw() - 2.0 * left, 92.0, ui::rgb(colors::SURFACE_CONTAINER));
            ui::body(&course.title, left + 20.0, y + 34.0, 24.0);
            ui::body(&course.description, left + 20.0, y + 60.0, 14.0);
            if course.id.starts_with(crate::community::local::LOCAL_ID_PREFIX) {
                ui::body("community", vw() - left - 160.0, y + 60.0, 14.0);
            }
            ui::body(
                &format!("{done}/{total} lessons"),
                vw() - left - 160.0,
                y + 34.0,
                16.0,
            );
            if ui::hit(input.0, input.1, left, y, vw() - 2.0 * left, 92.0) && input.2 {
                open = Some(i);
            }
        }
        if let Some(i) = open {
            self.view = View::Units(i);
            self.scroll = 0.0;
        }
    }

    fn render_units(&mut self, ci: usize, left: f32, input: (f32, f32, bool)) {
        let course = &self.courses[ci];
        let progress = &self.progress[ci];
        ui::title(&course.title, left, 80.0 + T - self.scroll);
        if ui::button("All courses", vw() - 240.0, 40.0 + T - self.scroll, 160.0, 40.0, false, input) {
            self.view = View::Courses;
            self.scroll = 0.0;
            return;
        }
        if self.shareable.contains(&course.id)
            && ui::button("Share", vw() - 420.0, 40.0 + T - self.scroll, 160.0, 40.0, false, input)
        {
            self.pending = Some(NeothesiaEvent::ShareToCommunity(
                crate::community::share::ShareTarget::Course(course.id.clone()),
            ));
            return;
        }
        let tile_w = 120.0;
        let tile_h = 76.0;
        let mut open = None;
        let mut y = 130.0 + T - self.scroll;
        for unit in &course.units {
            ui::body(&unit.title, left, y + 14.0, 20.0);
            y += 30.0;
            let per_row = (((vw() - 2.0 * left) / (tile_w + 12.0)) as usize).max(1);
            for (k, lesson) in unit.lessons.iter().enumerate() {
                let x = left + (k % per_row) as f32 * (tile_w + 12.0);
                let ty = y + (k / per_row) as f32 * (tile_h + 12.0);
                let unlocked = is_unlocked(course, progress, &lesson.id);
                let stars = stars_of(progress, &lesson.id);
                let skipped = progress.iter().any(|p| p.lesson_id == lesson.id && p.skipped);
                let hovered = ui::hit(input.0, input.1, x, ty, tile_w, tile_h);
                let fill = if !unlocked {
                    ui::rgb(colors::SURFACE_CONTAINER_LOW)
                } else if hovered {
                    ui::rgb(colors::SURFACE_CONTAINER_HIGHEST)
                } else {
                    ui::rgb(colors::SURFACE_CONTAINER_HIGH)
                };
                draw_rectangle(x, ty, tile_w, tile_h, fill);
                let text_color = if unlocked {
                    ui::rgb(colors::ON_SURFACE)
                } else {
                    ui::rgb(colors::OUTLINE)
                };
                let mut title = lesson.title.clone();
                if title.chars().count() > 14 {
                    title = title.chars().take(13).collect::<String>() + "\u{2026}";
                }
                crate::scene::ply_fonts::draw_body(&title, x + 8.0, ty + 26.0, 14.0, text_color);
                let badge = if !unlocked {
                    "locked".to_string()
                } else if skipped && stars == 0 {
                    "skipped".to_string()
                } else {
                    ui::stars_text(stars)
                };
                crate::scene::ply_fonts::draw_body(
                    &badge,
                    x + 8.0,
                    ty + 56.0,
                    16.0,
                    ui::rgb(colors::PRIMARY),
                );
                if unlocked && hovered && input.2 {
                    open = Some(lesson.id.clone());
                }
            }
            let rows = unit.lessons.len().div_ceil(per_row).max(1);
            y += rows as f32 * (tile_h + 12.0) + 24.0;
        }
        if let Some(id) = open {
            self.view = View::Lesson(ci, id);
            self.scroll = 0.0;
        }
    }

    fn render_lesson(&mut self, ci: usize, lesson_id: String, left: f32, input: (f32, f32, bool)) {
        let course = &self.courses[ci];
        let Some(lesson) = course.lesson(&lesson_id) else {
            self.view = View::Units(ci);
            return;
        };
        let stars = stars_of(&self.progress[ci], &lesson.id);
        let best = self
            .progress[ci]
            .iter()
            .find(|p| p.lesson_id == lesson.id)
            .map(|p| p.best_accuracy)
            .unwrap_or(0.0);

        ui::title(&lesson.title, left, 100.0 + T);
        ui::body(&lesson.instruction, left, 150.0 + T, 22.0);
        let hands = match lesson.hands {
            Hands::Right => hand_name(Hands::Right),
            Hands::Left => hand_name(Hands::Left),
            Hands::Both => hand_name(Hands::Both),
        };
        ui::body(
            &format!(
                "{hands} \u{00b7} target {:.0} BPM \u{00b7} goal {:.0} %",
                lesson.bpm,
                lesson.goal * 100.0
            ),
            left,
            200.0 + T,
            18.0,
        );
        ui::body(
            &format!("Best: {} {:.0} %", ui::stars_text(stars), best * 100.0),
            left,
            236.0 + T,
            18.0,
        );
        if let Some(w) = chord_warning(lesson, self.mic_only) {
            crate::scene::ply_fonts::draw_body(w, left, 280.0 + T, 18.0, ui::rgb(colors::ERROR));
        }
        if ui::button("Start", left, 330.0 + T, 200.0, 56.0, true, input) {
            self.pending = Some(NeothesiaEvent::StartLesson {
                course_id: course.id.clone(),
                lesson_id: lesson.id.clone(),
            });
        }
        if ui::button("Back", left + 220.0, 330.0 + T, 140.0, 56.0, false, input) {
            self.view = View::Units(ci);
        }
    }
}

// ---------------------------------------------------------------------------
// Today's practice
// ---------------------------------------------------------------------------

struct PracticeItem {
    part: PracticePart,
    course_id: String,
    lesson_id: String,
    title: String,
}

pub struct PracticeScene {
    items: Vec<PracticeItem>,
    pending: Option<NeothesiaEvent>,
    header: Header,
}

impl PracticeScene {
    pub fn new(ctx: &mut Context) -> Self {
        ctx.lesson = None;
        ctx.practice_run = false;
        ctx.practice_queue.clear();
        let courses = load_all_courses();
        let progress: Vec<LessonProgress> =
            load_progress(ctx, &courses).into_iter().flatten().collect();
        let weak = crate::coach::advice::weak_tag_names(&ctx.song_library_db, &courses);
        let plan = todays_practice(&courses, &progress, &weak, today());
        let items = plan
            .into_iter()
            .filter_map(|(part, (course_id, lesson_id))| {
                let lesson = courses.iter().find(|c| c.id == course_id)?.lesson(&lesson_id)?;
                Some(PracticeItem { part, title: lesson.title.clone(), course_id, lesson_id })
            })
            .collect();
        Self { items, pending: None, header: Header::for_page(NavItem::Practice) }
    }
}

fn part_label(part: PracticePart) -> &'static str {
    match part {
        PracticePart::WarmUp => "Warm-up \u{00b7} ~2 min",
        PracticePart::Review => "Review \u{00b7} ~3 min",
        PracticePart::New => "New \u{00b7} ~5 min",
    }
}

impl PlyScene for PracticeScene {
    fn route(&self) -> Option<crate::nav::Route> {
        Some(crate::nav::Route::Practice)
    }

    fn update(&mut self, _ctx: &mut Context, _delta: Duration) -> Option<NeothesiaEvent> {
        if is_key_pressed(KeyCode::Escape) {
            return Some(NeothesiaEvent::Back);
        }
        self.pending.take()
    }

    fn render(&mut self, ctx: &mut Context) {
        clear_background(ui::rgb(colors::BACKGROUND));
        let input = ui::content_input();
        let left = 80.0;
        ui::title("Today's practice", left, 80.0 + T);
        if self.items.is_empty() {
            ui::body("Nothing to practice yet \u{2014} open Courses to begin.", left, 150.0 + T, 18.0);
        }
        for (i, item) in self.items.iter().enumerate() {
            let y = 120.0 + T + i as f32 * 80.0;
            draw_rectangle(left, y, vw() - 2.0 * left, 64.0, ui::rgb(colors::SURFACE_CONTAINER));
            ui::body(part_label(item.part), left + 20.0, y + 26.0, 14.0);
            crate::scene::ply_fonts::draw_body(
                &item.title,
                left + 20.0,
                y + 52.0,
                20.0,
                ui::rgb(colors::ON_SURFACE),
            );
        }
        let by = (120.0 + T + self.items.len() as f32 * 80.0 + 20.0).min(vh() - 80.0);
        if !self.items.is_empty() && ui::button("Start", left, by, 200.0, 56.0, true, input) {
            ctx.practice_queue = self
                .items
                .iter()
                .skip(1)
                .map(|i| (i.course_id.clone(), i.lesson_id.clone()))
                .collect();
            ctx.practice_run = true;
            ctx.practice_passed = false;
            let first = &self.items[0];
            self.pending = Some(NeothesiaEvent::StartLesson {
                course_id: first.course_id.clone(),
                lesson_id: first.lesson_id.clone(),
            });
        }
        if ui::button("Back", left + 220.0, by, 140.0, 56.0, false, input) {
            self.pending = Some(NeothesiaEvent::Back);
        }

        let (mx, my) = vmouse();
        if let Some(nav) = self
            .header
            .render(mx, my, is_mouse_button_pressed(MouseButton::Left))
            .filter(|n| *n != NavItem::Practice)
        {
            self.pending = Some(nav.event(None));
        }
    }
}
