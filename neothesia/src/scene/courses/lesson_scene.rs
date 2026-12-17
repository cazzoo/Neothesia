//! The lesson flow around the playing scene: instruction card, between-rung and offer
//! cards, and the result screen. The ladder state lives in `MacroquadContext::lesson`.

use super::{
    DrillInfo, LessonPlay, LessonSession, chord_warning, hand_name, is_mic_only, lesson_tracks,
    load_all_courses, today, ui,
};
use crate::context_macroquad::MacroquadContext;
use crate::course::{
    Course, Hands, Ladder, LessonProgress, Unit, Offer, RungOutcome, is_unlocked, lesson_notes, lesson_song,
    lesson_stars,
};
use crate::scene::ply_scene::PlyScene;
use crate::ui::components::{Header, NavItem};
use crate::virtual_resolution::vmouse;
use ui::BELOW_HEADER as T;
use crate::NeothesiaEvent;
use macroquad::prelude::*;
use neothesia_core::design::colors;
use std::time::Duration;

enum Phase {
    Instruction,
    /// Card text, shown before the next rung.
    Between(String),
    Offers(Vec<Offer>, String),
    Result { stars: u8, accuracy: f32 },
}

pub struct LessonScene {
    phase: Phase,
    mic_only: bool,
    pending: Option<NeothesiaEvent>,
    header: Header,
    /// Where "Next lesson" leads, read once for the result card (it queries the database).
    next: Option<Option<(String, String)>>,
}

/// Leaving a lesson returns to the page it was started from (course, Today's practice, or
/// the song for a drill).
fn exit_event(_drill: bool) -> NeothesiaEvent {
    NeothesiaEvent::Back
}

/// The lesson cards highlight the tab the lesson belongs to.
fn header_for(ctx: &MacroquadContext) -> Header {
    let tab = if ctx.lesson.as_ref().is_some_and(|s| s.drill.is_some()) {
        NavItem::Library
    } else if ctx.practice_run {
        NavItem::Practice
    } else {
        NavItem::Courses
    };
    Header::with_back(tab)
}

fn offer_label(o: Offer) -> &'static str {
    match o {
        Offer::SlowDown => "Slow down (-10 %)",
        Offer::OneHand => "One hand at a time",
        Offer::LearnMode => "Learn mode",
        Offer::KeepTrying => "Keep trying",
    }
}

fn next_rung_text(s: &LessonSession) -> String {
    match s.ladder.current() {
        Some(r) => format!(
            "Next: {} \u{00b7} {:.0} % speed{}",
            hand_name(r.hand),
            r.speed * 100.0,
            if r.learn_mode { " \u{00b7} Learn mode" } else { "" }
        ),
        None => String::new(),
    }
}

impl LessonScene {
    /// Start a lesson: build its ladder in the context and show the instruction card.
    /// `None` when the lesson cannot be found or rendered (the user sees a toast).
    pub fn begin(ctx: &mut MacroquadContext, course_id: &str, lesson_id: &str) -> Option<Self> {
        let courses = load_all_courses();
        let Some(course) = courses.into_iter().find(|c| c.id == course_id) else {
            ctx.toast.show("Course not found".to_string());
            return None;
        };
        let Some(lesson) = course.lesson(lesson_id) else {
            ctx.toast.show("Lesson not found".to_string());
            return None;
        };
        let progress = ctx.song_library_db.lesson_progress(course_id).unwrap_or_default();
        let is_review = progress
            .iter()
            .any(|p| p.lesson_id == lesson_id && p.is_due(today()));
        let ladder = if is_review {
            Ladder::review(lesson.hands, lesson.goal)
        } else {
            Ladder::new(lesson.hands, lesson.goal)
        };
        ctx.lesson = Some(LessonSession {
            course,
            lesson_id: lesson_id.to_string(),
            ladder,
            is_review,
            review_penalized: false,
            drill: None,
            passed_rungs: 0,
            last_accuracy: 0.0,
        });
        Some(Self {
            phase: Phase::Instruction,
            mic_only: is_mic_only(&ctx.midi_input.devices()),
            pending: None,
            header: header_for(ctx),
            next: None,
        })
    }

    /// Start a drill on a weak passage of the song at `song_path`.
    pub fn begin_drill(
        ctx: &mut MacroquadContext,
        song_path: &std::path::Path,
        section: &crate::coach::analysis::WeakSection,
    ) -> Option<Self> {
        let lesson = crate::course::generate::drill_lesson(song_path, section);
        if let Err(e) = lesson_notes(&lesson) {
            log::error!("Cannot drill {song_path:?}: {e}");
            ctx.toast.show("This passage cannot be practiced".to_string());
            return None;
        }
        let offset_secs = midi_file::MidiFile::new(song_path)
            .map(|f| crate::coach::bars::BarMap::from_file(&f).bar_range_secs(section.first_bar, section.last_bar).0)
            .unwrap_or(0.0);
        let ladder = Ladder::new(lesson.hands, lesson.goal);
        let course = Course {
            id: "drill".into(),
            title: "Practice".into(),
            description: String::new(),
            units: vec![Unit { id: "drill".into(), title: "Practice".into(), lessons: vec![lesson] }],
        };
        ctx.practice_queue.clear();
        ctx.lesson = Some(LessonSession {
            course,
            lesson_id: "drill".into(),
            ladder,
            is_review: false,
            review_penalized: false,
            drill: Some(DrillInfo { song_path: song_path.to_path_buf(), offset_secs }),
            passed_rungs: 0,
            last_accuracy: 0.0,
        });
        Some(Self {
            phase: Phase::Instruction,
            mic_only: is_mic_only(&ctx.midi_input.devices()),
            pending: None,
            header: header_for(ctx),
            next: None,
        })
    }

    /// Report a finished rung and decide which card comes next.
    pub fn after_rung(ctx: &mut MacroquadContext, accuracy: f32) -> Option<Self> {
        let mic_only = is_mic_only(&ctx.midi_input.devices());
        let s = ctx.lesson.as_mut()?;
        s.last_accuracy = accuracy;
        let goal = s.lesson().map(|l| l.goal).unwrap_or(0.8);
        let rung = s.ladder.current();
        let outcome = s.ladder.report(accuracy);
        let lesson_hands = s.lesson().map(|l| l.hands);
        let missed_target = outcome == RungOutcome::Failed
            && rung.is_some_and(|r| {
                !r.learn_mode && r.speed >= 1.0 && Some(r.hand) == lesson_hands
            });
        if missed_target && s.is_review && !s.review_penalized {
            // A review that misses the target tempo counts as 0 stars for the schedule.
            s.review_penalized = true;
            let (course_id, lesson_id) = (s.course.id.clone(), s.lesson_id.clone());
            let repo = &ctx.song_library_db;
            if let Some(mut p) = repo
                .lesson_progress(&course_id)
                .unwrap_or_default()
                .into_iter()
                .find(|p| p.lesson_id == lesson_id)
            {
                p.record_run(0, accuracy, today(), true);
                if let Err(e) = repo.save_lesson_progress(&p) {
                    log::warn!("Could not save lesson progress: {e}");
                }
            }
        }
        let Some(s) = ctx.lesson.as_mut() else {
            return None;
        };
        if outcome == RungOutcome::Passed {
            s.passed_rungs += 1;
        }
        let phase = if s.ladder.current().is_none() {
            Self::finish(ctx)
        } else if outcome == RungOutcome::Passed {
            Phase::Between(format!("{:.0} % \u{2014} nice. {}", accuracy * 100.0, next_rung_text(s)))
        } else {
            let offers = s.ladder.offers();
            let head = format!(
                "{:.0} % \u{2014} aim for {:.0} %. Let's go again.",
                accuracy * 100.0,
                goal * 100.0
            );
            if offers.is_empty() {
                Phase::Between(head)
            } else {
                Phase::Offers(offers, "Want to change something?".to_string())
            }
        };
        Some(Self { phase, mic_only, pending: None, header: header_for(ctx), next: None })
    }

    /// Save stars, accuracy and the review step; returns the result phase.
    fn finish(ctx: &mut MacroquadContext) -> Phase {
        let Some(s) = ctx.lesson.as_ref() else {
            return Phase::Instruction;
        };
        let goal = s.lesson().map(|l| l.goal).unwrap_or(0.8);
        let accuracy = s.ladder.final_accuracy().unwrap_or(s.last_accuracy);
        let stars = lesson_stars(s.ladder.final_accuracy(), goal);
        if s.drill.is_some() {
            // Drills earn no stars and leave lesson progress alone.
            return Phase::Result { stars: 0, accuracy };
        }
        let course_id = s.course.id.clone();
        let lesson_id = s.lesson_id.clone();
        let is_review = s.is_review && !s.review_penalized;
        let tags = s.lesson().map(|l| l.tags.clone()).unwrap_or_default();
        let repo = &ctx.song_library_db;
        let mut p = repo
            .lesson_progress(&course_id)
            .unwrap_or_default()
            .into_iter()
            .find(|p| p.lesson_id == lesson_id)
            .unwrap_or_else(|| LessonProgress::new(&course_id, &lesson_id));
        let previous_best = p.best_stars;
        p.record_run(stars, accuracy, today(), is_review);
        if let Err(e) = repo.save_lesson_progress(&p) {
            log::warn!("Could not save lesson progress: {e}");
        }
        // Unit / course completion: the lesson just passed for the first time and every
        // lesson of the unit / course is now passed.
        let after = repo.lesson_progress(&course_id).unwrap_or_default();
        let passed = |id: &str| after.iter().any(|q| q.lesson_id == id && q.passed());
        let newly = previous_best == 0 && stars >= 1;
        let unit_completed = newly
            && s.course
                .units
                .iter()
                .find(|u| u.lessons.iter().any(|l| l.id == lesson_id))
                .is_some_and(|u| u.lessons.iter().all(|l| passed(&l.id)));
        let course_completed = newly && s.course.lessons().all(|l| passed(&l.id));
        if stars >= 1 {
            ctx.practice_passed = true;
            ctx.progress_event(crate::progress::events::ProgressEvent::LessonFinished {
                course_id,
                lesson_id,
                stars,
                previous_best,
                is_review,
                tags,
                unit_completed,
                course_completed,
            });
        }
        Self::finish_practice_if_last(ctx);
        Phase::Result { stars, accuracy }
    }

    /// Today's practice ends with its last part, but only pays if a part was actually passed.
    fn finish_practice_if_last(ctx: &mut MacroquadContext) {
        let earned = crate::progress::events::practice_earned(ctx.practice_run, ctx.practice_queue.is_empty(), ctx.practice_passed);
        if ctx.practice_run && ctx.practice_queue.is_empty() {
            ctx.practice_run = false;
            ctx.practice_passed = false;
        }
        if earned {
            ctx.progress_event(crate::progress::events::ProgressEvent::TodayPracticeFinished);
        }
    }

    /// Event that plays the current rung.
    fn start_rung(&self, ctx: &mut MacroquadContext) -> Option<NeothesiaEvent> {
        let s = ctx.lesson.as_ref()?;
        let lesson = s.lesson()?;
        let rung = s.ladder.current()?;
        let drill = s.drill.is_some();
        let notes = match lesson_notes(lesson) {
            Ok(n) => n,
            Err(e) => {
                log::error!("Lesson '{}' cannot be played: {e}", lesson.id);
                ctx.toast.show("This lesson cannot be played".to_string());
                return Some(exit_event(drill));
            }
        };
        let song = match lesson_song(&lesson.title, &notes, lesson.bpm, lesson.beats_per_bar) {
            Ok(song) => song,
            Err(e) => {
                log::error!("Lesson '{}' cannot be rendered: {e}", lesson.id);
                ctx.toast.show("This lesson cannot be played".to_string());
                return Some(exit_event(drill));
            }
        };
        let (rh_track, lh_track) = lesson_tracks(&song);
        let label = format!(
            "Rung {}/{} \u{00b7} {:.0} % speed \u{00b7} {}{}",
            s.passed_rungs + 1,
            s.passed_rungs + s.ladder.remaining(),
            rung.speed * 100.0,
            hand_name(rung.hand),
            if rung.learn_mode { " \u{00b7} Learn mode" } else { "" }
        );
        Some(NeothesiaEvent::StartLessonRung {
            song,
            play: LessonPlay {
                active: rung.hand,
                rh_track,
                lh_track,
                learn_mode: rung.learn_mode,
                speed: rung.speed,
                label,
                song_key: match &s.drill {
                    Some(d) => crate::coach::recorder::drill_key(&d.song_path.to_string_lossy()),
                    None => format!("lesson:{}/{}", s.course.id, s.lesson_id),
                },
                time_offset: s.drill.as_ref().map_or(0.0, |d| d.offset_secs),
            },
        })
    }

    /// Where "Next" leads: the practice queue, else the next unlocked lesson of the course.
    fn next_target(ctx: &MacroquadContext) -> Option<(String, String)> {
        if ctx.lesson.as_ref().is_some_and(|s| s.drill.is_some()) {
            return None;
        }
        if let Some(first) = ctx.practice_queue.first() {
            return Some(first.clone());
        }
        let s = ctx.lesson.as_ref()?;
        let mut lessons = s.course.lessons();
        lessons.find(|l| l.id == s.lesson_id)?;
        let next = lessons.next()?;
        let progress = ctx.song_library_db.lesson_progress(&s.course.id).unwrap_or_default();
        is_unlocked(&s.course, &progress, &next.id).then(|| (s.course.id.clone(), next.id.clone()))
    }

    /// Move on after Next or Skip.
    fn go_next(ctx: &mut MacroquadContext) -> NeothesiaEvent {
        match Self::next_target(ctx) {
            Some((course_id, lesson_id)) => {
                if !ctx.practice_queue.is_empty() {
                    ctx.practice_queue.remove(0);
                }
                NeothesiaEvent::StartLesson { course_id, lesson_id }
            }
            None => exit_event(ctx.lesson.as_ref().is_some_and(|s| s.drill.is_some())),
        }
    }

    fn skip(ctx: &mut MacroquadContext) -> NeothesiaEvent {
        Self::finish_practice_if_last(ctx);
        if let Some(s) = ctx.lesson.as_ref().filter(|s| s.drill.is_none()) {
            let repo = &ctx.song_library_db;
            let mut p = repo
                .lesson_progress(&s.course.id)
                .unwrap_or_default()
                .into_iter()
                .find(|p| p.lesson_id == s.lesson_id)
                .unwrap_or_else(|| LessonProgress::new(&s.course.id, &s.lesson_id));
            p.skipped = true;
            if let Err(e) = repo.save_lesson_progress(&p) {
                log::warn!("Could not save skipped lesson: {e}");
            }
        }
        Self::go_next(ctx)
    }
}

impl PlyScene for LessonScene {
    fn update(&mut self, ctx: &mut MacroquadContext, _delta: Duration) -> Option<NeothesiaEvent> {
        if is_key_pressed(KeyCode::Escape) {
            return Some(exit_event(ctx.lesson.as_ref().is_some_and(|s| s.drill.is_some())));
        }
        self.pending.take()
    }

    fn render(&mut self, ctx: &mut MacroquadContext) {
        clear_background(ui::rgb(colors::BACKGROUND));
        self.render_card(ctx);
        let (mx, my) = vmouse();
        if let Some(nav) = self.header.render(mx, my, is_mouse_button_pressed(MouseButton::Left)) {
            self.pending = Some(nav.event(None));
        }
    }
}

impl LessonScene {
    fn render_card(&mut self, ctx: &mut MacroquadContext) {
        let input = ui::content_input();
        let left = 80.0;
        let Some(s) = ctx.lesson.as_ref() else {
            self.pending = Some(NeothesiaEvent::Back);
            return;
        };
        let (title, instruction, warning) = match s.lesson() {
            Some(l) => (
                l.title.clone(),
                l.instruction.clone(),
                chord_warning(l, self.mic_only),
            ),
            None => (String::new(), String::new(), None),
        };
        let drill = s.drill.is_some();
        ui::title(&title, left, 90.0 + T);

        match &self.phase {
            Phase::Instruction => {
                ui::body(&instruction, left, 150.0 + T, 24.0);
                let hands = s.lesson().map(|l| l.hands).unwrap_or(Hands::Right);
                ui::body(&format!("{} \u{00b7} {}", hand_name(hands), next_rung_text(s)), left, 190.0 + T, 16.0);
                if let Some(w) = warning {
                    crate::scene::ply_fonts::draw_body(w, left, 230.0 + T, 18.0, ui::rgb(colors::ERROR));
                }
                let start_label = if warning.is_some() { "Play anyway" } else { "Start" };
                if ui::button(start_label, left, 300.0 + T, 220.0, 56.0, true, input) {
                    self.pending = self.start_rung(ctx);
                } else if !drill && ui::button("Skip", left + 240.0, 300.0 + T, 140.0, 56.0, false, input) {
                    self.pending = Some(Self::skip(ctx));
                } else if ui::button("Back", left + if drill { 240.0 } else { 400.0 }, 300.0 + T, 140.0, 56.0, false, input) {
                    self.pending = Some(exit_event(drill));
                }
            }
            Phase::Between(text) => {
                ui::body(text, left, 150.0 + T, 24.0);
                let label = format!("Rung {}/{}", s.passed_rungs + 1, s.passed_rungs + s.ladder.remaining());
                ui::body(&label, left, 190.0 + T, 16.0);
                if ui::button("Go", left, 260.0 + T, 200.0, 56.0, true, input) {
                    self.pending = self.start_rung(ctx);
                } else if ui::button("Back", left + 220.0, 260.0 + T, 140.0, 56.0, false, input) {
                    self.pending = Some(exit_event(drill));
                }
            }
            Phase::Offers(offers, text) => {
                ui::body(text, left, 150.0 + T, 24.0);
                let mut chosen = None;
                for (i, o) in offers.iter().enumerate() {
                    let y = 200.0 + T + i as f32 * 68.0;
                    if ui::button(offer_label(*o), left, y, 280.0, 52.0, *o == Offer::KeepTrying, input) {
                        chosen = Some(*o);
                    }
                }
                if let Some(o) = chosen {
                    if let Some(s) = ctx.lesson.as_mut() {
                        s.ladder.apply(o);
                        let text = next_rung_text(s);
                        self.phase = Phase::Between(text);
                    }
                }
            }
            Phase::Result { stars, accuracy } => {
                let score = if drill {
                    format!("{:.0} % \u{2014} every pass makes this passage easier", accuracy * 100.0)
                } else {
                    format!("{}   {:.0} %", ui::stars_text(*stars), accuracy * 100.0)
                };
                ui::body(&score, left, 160.0 + T, 40.0);
                let next = self.next.get_or_insert_with(|| Self::next_target(ctx)).clone();
                let mut y = 240.0 + T;
                if next.is_some() && ui::button("Next lesson", left, y, 220.0, 56.0, true, input) {
                    self.pending = Some(Self::go_next(ctx));
                }
                if next.is_some() {
                    y += 72.0;
                }
                if ui::button("Retry", left, y, 220.0, 56.0, next.is_none(), input) {
                    if let Some(s) = ctx.lesson.as_mut() {
                        s.ladder = s.ladder.restart();
                        s.passed_rungs = 0;
                        s.is_review = false;
                        s.review_penalized = false;
                    }
                    self.pending = self.start_rung(ctx);
                }
                let back = if drill { "Back to song" } else { "Back" };
                if ui::button(back, left, y + 72.0, 220.0, 56.0, false, input) {
                    self.pending = Some(exit_event(drill));
                }
            }
        }
    }
}
