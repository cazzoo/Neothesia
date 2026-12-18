//! The Share form: what is uploaded, and the rights checkbox that gates it.

use crate::community::share::{CourseShare, ShareItem};
use crate::community::Request;
use crate::gfx::prelude::*;
use crate::scene::courses::ui;
use crate::scene::ply_fonts;
use crate::ui::components::TextField;
use community_proto::api::{ItemKind, ShareMeta};
use neothesia_core::design::colors;

/// Text next to the checkbox (also what `RightsRequired` shows).
pub const RIGHTS_TEXT: &str = "I have the right to share this";

enum Payload {
    Song(Vec<u8>),
    Course(CourseShare),
}

pub struct ShareForm {
    pub kind: ItemKind,
    pub title: TextField,
    pub subtitle: TextField,
    pub tags: TextField,
    pub difficulty: u8,
    pub rights: bool,
    /// Songs a course brings along.
    pub song_count: usize,
    pub error: Option<String>,
    pub submitting: bool,
    payload: Payload,
}

pub enum FormAction {
    None,
    Submit,
    Cancel,
}

impl ShareForm {
    fn base(kind: ItemKind, title: &str, subtitle: &str, sub_max: usize, payload: Payload) -> Self {
        Self {
            kind,
            title: TextField::new(80, "Title").with_text(title),
            subtitle: TextField::new(sub_max, if kind == ItemKind::Song { "Artist" } else { "Description" })
                .with_text(subtitle),
            tags: TextField::new(120, "Tags, separated by commas"),
            difficulty: 3,
            rights: false,
            song_count: 0,
            error: None,
            submitting: false,
            payload,
        }
    }

    pub fn for_song(bytes: Vec<u8>, meta: &ShareMeta) -> Self {
        let mut f = Self::base(ItemKind::Song, &meta.title, &meta.subtitle, 80, Payload::Song(bytes));
        f.difficulty = meta.difficulty.clamp(1, 5);
        f
    }

    pub fn for_course(title: &str, description: &str, share: CourseShare) -> Self {
        let n = share.songs.len();
        let mut f = Self::base(ItemKind::Course, title, description, 200, Payload::Course(share));
        f.song_count = n;
        f
    }

    /// The Share button works only with the rights box ticked and a title.
    pub fn can_submit(&self) -> bool {
        self.rights && !self.title.text.trim().is_empty() && !self.submitting
    }

    pub fn meta(&self) -> ShareMeta {
        let mut tags: Vec<String> = Vec::new();
        for t in self.tags.text.split(',') {
            let t: String = t.trim().chars().take(24).collect();
            if !t.is_empty() && !tags.contains(&t) {
                tags.push(t);
            }
        }
        tags.truncate(8);
        ShareMeta {
            title: self.title.text.trim().to_string(),
            subtitle: self.subtitle.text.trim().to_string(),
            difficulty: self.difficulty.clamp(1, 5),
            tags,
            rights_confirmed: self.rights,
        }
    }

    /// The upload request; `None` while the form is not ready.
    pub fn take_request(&mut self) -> Option<Request> {
        if !self.can_submit() {
            return None;
        }
        self.submitting = true;
        self.error = None;
        let item = match &self.payload {
            Payload::Song(b) => ShareItem::Song(b.clone()),
            Payload::Course(c) => ShareItem::Course(c.clone()),
        };
        Some(Request::Share { item, meta: self.meta() })
    }

    pub fn info_line(&self) -> Option<String> {
        (self.kind == ItemKind::Course && self.song_count > 0).then(|| {
            let s = if self.song_count == 1 { "song" } else { "songs" };
            format!("This course uses {} {s}; they will be shared too", self.song_count)
        })
    }

    pub fn render(&mut self, left: f32, top: f32, input: (f32, f32, bool)) -> FormAction {
        let heading = if self.kind == ItemKind::Song { "Share a song" } else { "Share a course" };
        ui::title(heading, left, top);
        let w = 640.0;
        let mut y = top + 30.0;
        let mut entered = false;
        entered |= self.title.render(left, y, w, 48.0, input);
        y += 64.0;
        entered |= self.subtitle.render(left, y, w, 48.0, input);
        y += 64.0;
        entered |= self.tags.render(left, y, w, 48.0, input);
        y += 72.0;

        ui::body("Difficulty", left, y + 24.0, 18.0);
        for d in 1..=5u8 {
            let x = left + 130.0 + (d - 1) as f32 * 60.0;
            if ui::button(&d.to_string(), x, y, 52.0, 40.0, d == self.difficulty, input) {
                self.difficulty = d;
            }
        }
        y += 64.0;

        if let Some(line) = self.info_line() {
            ui::body(&line, left, y + 16.0, 18.0);
            y += 40.0;
        }

        // The rights checkbox.
        let box_size = 32.0;
        draw_rectangle_lines(left, y, box_size, box_size, 2.0, ui::rgb(colors::PRIMARY));
        if self.rights {
            draw_rectangle(left + 6.0, y + 6.0, box_size - 12.0, box_size - 12.0, ui::rgb(colors::PRIMARY));
        }
        ply_fonts::draw_body(RIGHTS_TEXT, left + 48.0, y + 24.0, 20.0, ui::rgb(colors::ON_SURFACE));
        if input.2 && ui::hit(input.0, input.1, left, y, 48.0 + 420.0, box_size) {
            self.rights = !self.rights;
        }
        y += 60.0;

        let ready = self.can_submit();
        // A disabled button looks flat and ignores clicks.
        let click_input = if ready { input } else { (-1.0, -1.0, false) };
        let label = if self.submitting { "Sharing..." } else { "Share" };
        let mut action = FormAction::None;
        if ui::button(label, left, y, 200.0, 52.0, ready, click_input) || (entered && ready) {
            action = FormAction::Submit;
        }
        if ui::button("Cancel", left + 220.0, y, 140.0, 52.0, false, input) {
            action = FormAction::Cancel;
        }
        if let Some(e) = &self.error {
            ply_fonts::draw_body(e, left, y + 90.0, 18.0, ui::rgb(colors::ERROR));
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn form() -> ShareForm {
        let meta = ShareMeta {
            title: "Tune".into(),
            subtitle: "Someone".into(),
            difficulty: 2,
            tags: vec![],
            rights_confirmed: false,
        };
        ShareForm::for_song(vec![1, 2, 3], &meta)
    }

    #[test]
    fn share_button_disabled_until_rights_ticked() {
        let mut f = form();
        assert!(!f.rights, "unchecked by default");
        assert!(!f.can_submit());
        assert!(f.take_request().is_none());
        f.rights = true;
        assert!(f.can_submit());
        assert!(matches!(f.take_request(), Some(Request::Share { .. })));
        assert!(!f.can_submit(), "not twice while sending");
    }

    #[test]
    fn needs_a_title() {
        let mut f = form();
        f.rights = true;
        f.title.text.clear();
        assert!(!f.can_submit());
    }

    #[test]
    fn meta_cleans_tags_and_carries_rights() {
        let mut f = form();
        f.tags.type_in(" easy, ,Rock,easy,a,b,c,d,e,f,g", 0);
        f.rights = true;
        let m = f.meta();
        assert_eq!(m.tags.len(), 8);
        assert_eq!(&m.tags[..2], ["easy", "Rock"]);
        assert!(m.rights_confirmed);
        assert_eq!(m.difficulty, 2);
    }

    #[test]
    fn course_form_mentions_its_songs() {
        let share = CourseShare { songs: vec![("a.mid".into(), "x".into()), ("b.mid".into(), "y".into())], ron: String::new() };
        let f = ShareForm::for_course("T", "D", share);
        assert_eq!(f.info_line().as_deref(), Some("This course uses 2 songs; they will be shared too"));
        assert!(form().info_line().is_none());
    }
}
