//! Coach panel on the score screen: encouraging advice about weak passages and techniques.
//! Only built (and shown) when there is advice.

use crate::coach::advice::Advice;
use crate::coach::analysis::{coach_text, WeakSection};
use crate::course::Course;
use crate::scene::courses::ui;
use crate::scene::ply_fonts;
use crate::gfx::prelude::*;
use neothesia_core::design::colors;

/// What the player chose on the panel.
#[derive(Debug, Clone)]
pub enum CoachAction {
    /// Practice this passage as a drill.
    Drill(WeakSection),
    /// Open a lesson: (course id, lesson id).
    Lesson(String, String),
}

struct SectionRow {
    text: String,
    section: WeakSection,
}

struct TechniqueRow {
    text: String,
    lesson: Option<(String, String)>,
    lesson_title: String,
}

pub struct CoachPanel {
    sections: Vec<SectionRow>,
    techniques: Vec<TechniqueRow>,
}

fn technique_name(tag: &str) -> &'static str {
    match tag {
        "left_hand" => "your left hand",
        "right_hand" => "your right hand",
        "hands_together" => "playing both hands together",
        "chord" => "chords",
        "black_keys" => "the black keys",
        "leap" => "leaps",
        "big_leap" => "big leaps",
        "fast_run" => "fast runs",
        "syncopation" => "off-beat rhythms",
        "repeated_notes" => "repeated notes",
        _ => "this technique",
    }
}

/// Encouraging line for a weak technique.
pub fn technique_text(tag: &str) -> String {
    format!("A little extra practice with {} will go a long way.", technique_name(tag))
}

impl CoachPanel {
    /// `None` when there is nothing to advise: the panel stays hidden.
    pub fn new(advice: &Advice, courses: &[Course]) -> Option<Self> {
        if advice.is_empty() {
            return None;
        }
        let sections = advice
            .sections
            .iter()
            .map(|s| SectionRow { text: coach_text(s), section: s.clone() })
            .collect();
        let techniques = advice
            .techniques
            .iter()
            .map(|t| {
                let lesson_title = t
                    .lessons
                    .iter()
                    .filter_map(|(c, l)| courses.iter().find(|x| &x.id == c)?.lesson(l))
                    .map(|l| l.title.clone())
                    .collect::<Vec<_>>()
                    .join(", ");
                TechniqueRow {
                    text: technique_text(t.tag.tag),
                    lesson: t.lessons.first().cloned(),
                    lesson_title,
                }
            })
            .collect();
        Some(Self { sections, techniques })
    }

    pub fn height(&self) -> f32 {
        let rows = self.sections.len().max(self.techniques.len());
        44.0 + rows as f32 * 40.0 + 12.0
    }

    /// Draw the panel; returns the button the player clicked this frame.
    pub fn render(
        &self,
        x: f32,
        y: f32,
        w: f32,
        input: (f32, f32, bool),
    ) -> Option<CoachAction> {
        let h = self.height();
        draw_rectangle(x, y, w, h, ui::rgb(colors::SURFACE_CONTAINER_HIGH));
        ply_fonts::draw_headline(
            "Coach \u{00b7} you're making progress, here's where to shine next",
            x + 20.0,
            y + 28.0,
            16.0,
            ui::rgb(colors::PRIMARY),
        );
        let col_w = (w - 60.0) / 2.0;
        let mut action = None;
        let btn_w = 150.0;
        for (i, row) in self.sections.iter().enumerate() {
            let ry = y + 44.0 + i as f32 * 40.0;
            ply_fonts::draw_body(&row.text, x + 20.0, ry + 20.0, 12.0, ui::rgb(colors::ON_SURFACE));
            if ui::button("Practice this passage", x + 20.0 + col_w - btn_w, ry, btn_w, 30.0, false, input) {
                action = Some(CoachAction::Drill(row.section.clone()));
            }
        }
        let tx = x + 40.0 + col_w;
        for (i, row) in self.techniques.iter().enumerate() {
            let ry = y + 44.0 + i as f32 * 40.0;
            ply_fonts::draw_body(&row.text, tx, ry + 20.0, 12.0, ui::rgb(colors::ON_SURFACE));
            if let Some((course, lesson)) = &row.lesson {
                if ui::button("Suggested lessons", tx + col_w - btn_w, ry, btn_w, 30.0, false, input) {
                    action = Some(CoachAction::Lesson(course.clone(), lesson.clone()));
                }
                if !row.lesson_title.is_empty() {
                    ply_fonts::draw_body(
                        &row.lesson_title,
                        tx,
                        ry + 34.0,
                        10.0,
                        ui::rgb(colors::ON_SURFACE_VARIANT),
                    );
                }
            }
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::advice::TechniqueAdvice;
    use crate::coach::analysis::WeakTag;

    #[test]
    fn panel_hidden_without_advice() {
        assert!(CoachPanel::new(&Advice::default(), &[]).is_none());
    }

    #[test]
    fn panel_lists_sections_and_techniques() {
        let advice = Advice {
            sections: vec![WeakSection {
                first_bar: 3,
                last_bar: 4,
                error_rate: 0.5,
                main_tags: vec!["leap"],
                mostly_hand: None,
            }],
            techniques: vec![TechniqueAdvice {
                tag: WeakTag { tag: "chord", error_rate: 0.4, notes: 40 },
                lessons: Vec::new(),
            }],
        };
        let panel = CoachPanel::new(&advice, &[]).unwrap();
        assert_eq!((panel.sections.len(), panel.techniques.len()), (1, 1));
        assert!(panel.techniques[0].text.contains("chords"));
        assert!(panel.height() > 44.0);
    }
}
