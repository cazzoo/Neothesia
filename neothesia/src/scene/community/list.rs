//! The browse list: state (which page, which sort, what is downloaded) and its drawing.

use crate::community::{Request, client::ClientError};
use crate::gfx::prelude::*;
use crate::scene::courses::ui;
use crate::scene::ply_fonts;
use crate::ui::components::TextField;
use community_proto::api::{ItemKind, ItemSummary, ListPage, ListQuery, Sort};
use neothesia_core::design::colors;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    Download,
    Downloaded,
    Update,
}

pub enum ListAction {
    Kind(ItemKind),
    Search,
    ToggleSort,
    Prev,
    Next,
    Download(ItemSummary),
    Report(ItemSummary),
    Retry,
}

pub struct ListState {
    pub kind: ItemKind,
    pub search: TextField,
    pub sort: Sort,
    pub page: u32,
    pub items: Vec<ItemSummary>,
    pub has_more: bool,
    /// Server id -> version downloaded last.
    pub downloaded: HashMap<String, u32>,
    pub loaded: bool,
    scroll: f32,
}

const ROW_H: f32 = 46.0;

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "~"
    }
}

fn stars(n: u8) -> String {
    (1..=5).map(|i| if i <= n { '\u{2605}' } else { '\u{2606}' }).collect()
}

impl ListState {
    pub fn new() -> Self {
        Self {
            kind: ItemKind::Song,
            search: TextField::new(60, "Search (press Enter)"),
            sort: Sort::New,
            page: 0,
            items: Vec::new(),
            has_more: false,
            downloaded: HashMap::new(),
            loaded: false,
            scroll: 0.0,
        }
    }

    pub fn query(&self) -> ListQuery {
        let q = self.search.text.trim();
        ListQuery {
            q: (!q.is_empty()).then(|| q.to_string()),
            sort: self.sort,
            page: self.page,
        }
    }

    pub fn request(&self) -> Request {
        Request::List { kind: self.kind, query: self.query() }
    }

    pub fn set_kind(&mut self, kind: ItemKind) {
        self.kind = kind;
        self.page = 0;
        self.items.clear();
        self.loaded = false;
    }

    pub fn toggle_sort(&mut self) {
        self.sort = match self.sort {
            Sort::New => Sort::Popular,
            Sort::Popular => Sort::New,
        };
        self.page = 0;
    }

    pub fn next_page(&mut self) -> bool {
        if self.has_more {
            self.page += 1;
        }
        self.has_more
    }

    pub fn prev_page(&mut self) -> bool {
        if self.page > 0 {
            self.page -= 1;
            true
        } else {
            false
        }
    }

    /// Take an answer; an answer for the other tab (sent before it was switched) is dropped.
    pub fn apply_page(&mut self, kind: ItemKind, page: ListPage, downloaded: HashMap<String, u32>) {
        if kind != self.kind {
            return;
        }
        self.items = page.items;
        self.has_more = page.has_more;
        self.downloaded = downloaded;
        self.loaded = true;
        self.scroll = 0.0;
    }

    pub fn mark_downloaded(&mut self, id: &str, version: u32) {
        self.downloaded.insert(id.to_string(), version);
    }

    pub fn row_status(&self, item: &ItemSummary) -> RowStatus {
        match self.downloaded.get(&item.id) {
            None => RowStatus::Download,
            Some(v) if *v < item.version => RowStatus::Update,
            Some(_) => RowStatus::Downloaded,
        }
    }

    /// Draw the list and return what the player clicked.
    pub fn render(
        &mut self,
        left: f32,
        top: f32,
        input: (f32, f32, bool),
        busy: bool,
        error: Option<(&str, bool)>,
        contact: Option<&str>,
    ) -> Option<ListAction> {
        let mut action = None;
        let (_, wheel) = mouse_wheel();
        self.scroll = (self.scroll - wheel * 30.0).clamp(0.0, (self.items.len() as f32 * ROW_H - 600.0).max(0.0));
        let width = crate::virtual_resolution::vw() - 2.0 * left;

        // Tabs, search and sort.
        for (i, (label, kind)) in [("Songs", ItemKind::Song), ("Courses", ItemKind::Course)].into_iter().enumerate() {
            if ui::button(label, left + i as f32 * 150.0, top, 140.0, 44.0, self.kind == kind, input) && self.kind != kind {
                action = Some(ListAction::Kind(kind));
            }
        }
        if self.search.render(left + 320.0, top, 520.0, 44.0, input) {
            action = Some(ListAction::Search);
        }
        let sort_label = match self.sort {
            Sort::New => "Sort: Newest",
            Sort::Popular => "Sort: Most downloaded",
        };
        if ui::button(sort_label, left + 860.0, top, 280.0, 44.0, false, input) {
            action = Some(ListAction::ToggleSort);
        }

        // Status line.
        let status_y = top + 84.0;
        if let Some((msg, retry)) = error {
            ply_fonts::draw_body(msg, left, status_y, 20.0, ui::rgb(colors::ERROR));
            if retry && ui::button("Retry", left + 420.0, status_y - 28.0, 120.0, 40.0, true, input) {
                action = Some(ListAction::Retry);
            }
        } else if busy && !self.loaded {
            ui::body("Loading...", left, status_y, 20.0);
        } else if self.loaded && self.items.is_empty() {
            ui::body("Nothing here yet.", left, status_y, 20.0);
        }

        // Rows, clipped between the status line and the footer.
        let rows_top = top + 100.0;
        let rows_bottom = crate::virtual_resolution::vh() - 110.0;
        crate::gfx::set_clip(0.0, rows_top, crate::virtual_resolution::vw(), rows_bottom - rows_top);
        let clicks = input.2 && input.1 >= rows_top && input.1 <= rows_bottom;
        let row_input = (input.0, input.1, clicks);
        let mut y = rows_top - self.scroll;
        for item in &self.items {
            if y + ROW_H >= rows_top && y <= rows_bottom {
                let hovered = ui::hit(input.0, input.1, left, y, width, ROW_H - 4.0);
                let fill = if hovered { colors::SURFACE_CONTAINER_HIGH } else { colors::SURFACE_CONTAINER };
                draw_rectangle(left, y, width, ROW_H - 4.0, ui::rgb(fill));
                let base = y + 28.0;
                ply_fonts::draw_body(&clip(&item.title, 34), left + 16.0, base, 20.0, ui::rgb(colors::ON_SURFACE));
                ply_fonts::draw_body(&clip(&item.subtitle, 30), left + 520.0, base, 16.0, ui::rgb(colors::ON_SURFACE_VARIANT));
                ply_fonts::draw_body(&stars(item.difficulty), left + 880.0, base, 18.0, ui::rgb(colors::PRIMARY));
                ply_fonts::draw_body(
                    &format!("{} downloads", item.downloads),
                    left + 1040.0,
                    base,
                    16.0,
                    ui::rgb(colors::ON_SURFACE_VARIANT),
                );
                ply_fonts::draw_body(
                    &format!("by {}", clip(&item.uploader, 20)),
                    left + 1210.0,
                    base,
                    16.0,
                    ui::rgb(colors::ON_SURFACE_VARIANT),
                );
                let status = self.row_status(item);
                let label = match status {
                    RowStatus::Download => "Download",
                    RowStatus::Downloaded => "Downloaded",
                    RowStatus::Update => "Update",
                };
                let btn_input = if status == RowStatus::Downloaded { (-1.0, -1.0, false) } else { row_input };
                if ui::button(label, left + width - 280.0, y + 3.0, 150.0, ROW_H - 10.0, status != RowStatus::Downloaded, btn_input) {
                    action = Some(ListAction::Download(item.clone()));
                }
                if ui::button("Report", left + width - 120.0, y + 3.0, 110.0, ROW_H - 10.0, false, row_input) {
                    action = Some(ListAction::Report(item.clone()));
                }
            }
            y += ROW_H;
        }
        crate::gfx::clear_clip();

        // Footer: paging and the rights contact.
        let foot = crate::virtual_resolution::vh() - 90.0;
        if ui::button("Prev", left, foot, 120.0, 44.0, false, if self.page > 0 { input } else { (-1.0, -1.0, false) }) {
            action = Some(ListAction::Prev);
        }
        ui::body(&format!("Page {}", self.page + 1), left + 140.0, foot + 28.0, 18.0);
        if ui::button("Next", left + 240.0, foot, 120.0, 44.0, false, if self.has_more { input } else { (-1.0, -1.0, false) }) {
            action = Some(ListAction::Next);
        }
        if let Some(c) = contact {
            ui::body(&format!("Report a rights problem: {c}"), left + 420.0, foot + 28.0, 18.0);
        }
        action
    }
}

/// A server error as the page's inline line, with whether Retry applies.
pub fn error_line(e: &ClientError) -> (String, bool) {
    (super::user_message(e), matches!(e, ClientError::Unreachable))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, version: u32) -> ItemSummary {
        ItemSummary {
            kind: ItemKind::Song,
            id: id.into(),
            title: "T".into(),
            subtitle: "S".into(),
            difficulty: 2,
            tags: vec![],
            uploader: "u".into(),
            downloads: 0,
            uploaded_at: 0,
            version,
        }
    }

    #[test]
    fn row_status_follows_downloaded_version() {
        let mut l = ListState::new();
        assert_eq!(l.row_status(&item("a", 1)), RowStatus::Download);
        l.mark_downloaded("a", 1);
        assert_eq!(l.row_status(&item("a", 1)), RowStatus::Downloaded);
        assert_eq!(l.row_status(&item("a", 2)), RowStatus::Update);
    }

    #[test]
    fn paging_sort_and_query() {
        let mut l = ListState::new();
        assert!(!l.prev_page());
        assert!(!l.next_page(), "no next page until the server says so");
        l.has_more = true;
        assert!(l.next_page());
        assert_eq!(l.page, 1);
        l.toggle_sort();
        assert_eq!((l.page, l.sort), (0, Sort::Popular), "sorting starts over");
        l.search.type_in("  moon ", 0);
        assert_eq!(l.query().q.as_deref(), Some("moon"));
        l.set_kind(ItemKind::Course);
        assert!(!l.loaded && l.items.is_empty());
    }

    #[test]
    fn answer_for_the_other_tab_is_dropped() {
        let mut l = ListState::new();
        let page = ListPage { items: vec![item("a", 1)], page: 0, has_more: true };
        l.apply_page(ItemKind::Course, page.clone(), HashMap::new());
        assert!(l.items.is_empty());
        l.apply_page(ItemKind::Song, page, HashMap::new());
        assert_eq!(l.items.len(), 1);
        assert!(l.has_more && l.loaded);
    }
}
