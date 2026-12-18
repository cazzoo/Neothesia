//! The Community page: browse, download, share and report songs and courses.

pub mod list;
pub mod nickname_form;
pub mod share_form;

use crate::NeothesiaEvent;
use crate::community::client::ClientError;
use crate::community::share::{
    ShareTarget, prepare_course_share, prepare_song_share, user_courses,
};
use crate::community::{Op, Request, Response};
use crate::context::Context;
use crate::gfx::prelude::*;
use crate::scene::courses::ui;
use crate::scene::ply_fonts;
use crate::scene::ply_scene::PlyScene;
use crate::ui::components::{Header, NavItem, TextField};
use crate::virtual_resolution::vmouse;
use community_proto::api::{ApiErrorCode, ItemSummary, Report, ReportReason};
use list::{ListAction, ListState};
use neothesia_core::design::colors;
use nickname_form::{NickAction, NicknameForm};
use share_form::{FormAction, ShareForm};
use std::time::Duration;
use ui::BELOW_HEADER as T;

pub use share_form::RIGHTS_TEXT;

/// The line shown for a failed request. Every error code has its own text.
pub fn user_message(e: &ClientError) -> String {
    match e {
        ClientError::Unreachable => "Can't reach the server".to_string(),
        ClientError::BadResponse(m) => format!("Something went wrong: {m}"),
        ClientError::Api(api) => match api.code {
            ApiErrorCode::ClockSkew => "Check your computer's clock".to_string(),
            ApiErrorCode::Struck => {
                "This song was removed after a report and can't be shared again".to_string()
            }
            ApiErrorCode::AlreadyShared => match &api.existing {
                Some(item) => format!("Already shared by {}", item.uploader),
                None => "Already shared".to_string(),
            },
            ApiErrorCode::RightsRequired => RIGHTS_TEXT.to_string(),
            ApiErrorCode::NicknameTaken => "That nickname is taken".to_string(),
            ApiErrorCode::UploadBlocked => "Sharing is blocked for this account".to_string(),
            ApiErrorCode::NicknameInvalid => {
                "A nickname has 3 to 20 letters, digits, - or _".to_string()
            }
            ApiErrorCode::BadSignature => "The server did not accept this account's key".to_string(),
            ApiErrorCode::Replay => "That request was sent twice, please try again".to_string(),
            ApiErrorCode::RateLimited => "Too many requests, try again in a minute".to_string(),
            ApiErrorCode::Banned => "This account has been banned".to_string(),
            ApiErrorCode::InvalidFile => "The server refused this file".to_string(),
            ApiErrorCode::TooLarge => "That file is too large to share".to_string(),
            ApiErrorCode::NotFound => "Not found on the server".to_string(),
            ApiErrorCode::NotOwner => "That belongs to another account".to_string(),
            ApiErrorCode::Unknown => "The server had a problem, try again later".to_string(),
        },
    }
}

/// What to do once an account exists.
#[derive(Clone)]
enum Next {
    Share,
    Report(ItemSummary),
}

enum Screen {
    Browse,
    Nickname,
    /// Shown once, right after the account was made.
    RecoveryCode(String),
    Share,
    Report(ItemSummary),
}

pub struct CommunityScene {
    header: Header,
    screen: Screen,
    list: ListState,
    server_field: TextField,
    nickname: NicknameForm,
    share: Option<ShareForm>,
    /// Where to go once the account check (or creation) is done.
    next: Option<Next>,
    awaiting_account: bool,
    error: Option<(String, bool)>,
    pending: Option<NeothesiaEvent>,
}

impl CommunityScene {
    pub fn new(ctx: &mut Context, target: Option<ShareTarget>) -> Self {
        let mut scene = Self {
            header: Header::for_page(NavItem::Community),
            screen: Screen::Browse,
            list: ListState::new(),
            server_field: TextField::new(200, "https://community.example.org"),
            nickname: NicknameForm::new(),
            share: None,
            next: None,
            awaiting_account: false,
            error: None,
            pending: None,
        };
        if ctx.config.community_server().is_some() {
            ctx.community.submit(Request::Info);
            ctx.community.submit(scene.list.request());
        }
        if let Some(target) = target {
            match prepare_share(&target) {
                Ok(form) => {
                    scene.share = Some(form);
                    scene.request_account_then(ctx, Next::Share);
                }
                Err(m) => scene.error = Some((m, false)),
            }
        }
        scene
    }

    /// Continue with `next` once an account is known (asking the server first when this
    /// computer has a key but the account has not been looked up yet).
    fn request_account_then(&mut self, ctx: &mut Context, next: Next) {
        if ctx.community.account.is_none() && ctx.community.has_key {
            self.next = Some(next);
            self.awaiting_account = true;
            ctx.community.submit(Request::LoadAccount);
        } else {
            self.go(ctx, next);
        }
    }

    fn go(&mut self, ctx: &Context, next: Next) {
        if ctx.community.account.is_none() {
            self.next = Some(next);
            self.screen = Screen::Nickname;
            return;
        }
        self.screen = match next {
            Next::Share if self.share.is_some() => Screen::Share,
            Next::Share => Screen::Browse,
            Next::Report(item) => Screen::Report(item),
        };
    }

    fn refresh(&mut self, ctx: &mut Context) {
        self.error = None;
        ctx.community.submit(self.list.request());
    }

    fn apply(&mut self, ctx: &mut Context, response: Response) {
        match response {
            Response::Configured | Response::Info(_) | Response::Forgotten | Response::AccountRemoved => {}
            Response::Account { recovery_code, .. } => {
                self.nickname.error = None;
                if let Some(code) = recovery_code {
                    self.screen = Screen::RecoveryCode(code);
                    self.awaiting_account = false;
                } else if self.awaiting_account {
                    self.awaiting_account = false;
                    if let Some(next) = self.next.take() {
                        self.go(ctx, next);
                    }
                }
            }
            Response::NoAccount => {
                if self.awaiting_account {
                    self.awaiting_account = false;
                    if let Some(next) = self.next.take() {
                        self.go(ctx, next);
                    }
                }
            }
            Response::Listed { kind, page, downloaded } => {
                self.error = None;
                self.list.apply_page(kind, page, downloaded);
            }
            Response::Downloaded { id, version, .. } => {
                self.list.mark_downloaded(&id, version);
                ctx.toast.show("Downloaded".to_string());
                // New song files (also the ones a course brings) join the library.
                ctx.library_scan = Some(crate::song_library::BackgroundScan::start(
                    ctx.song_library_db.path().to_path_buf(),
                    crate::community::scan_directories(ctx.config.song_directories().to_vec()),
                ));
            }
            Response::Shared(_) => {
                ctx.toast.show("Shared with the community".to_string());
                self.share = None;
                self.screen = Screen::Browse;
                self.refresh(ctx);
            }
            Response::Reported => {
                ctx.toast.show("Report sent, thank you".to_string());
                self.screen = Screen::Browse;
            }
            Response::Failed { op, error } => self.apply_failure(ctx, op, &error),
        }
    }

    fn apply_failure(&mut self, ctx: &mut Context, op: Op, error: &ClientError) {
        match (op, &self.screen) {
            (Op::Account, Screen::Nickname) => self.nickname.apply_error(error),
            (Op::Share, Screen::Share) => {
                if let Some(f) = self.share.as_mut() {
                    f.submitting = false;
                    f.error = Some(user_message(error));
                }
            }
            _ => {
                let (msg, retry) = list::error_line(error);
                self.error = Some((msg, retry));
                if op == Op::Account && self.awaiting_account {
                    self.awaiting_account = false;
                    if let Some(next) = self.next.take() {
                        self.go(ctx, next);
                    }
                }
            }
        }
        if op == Op::Report {
            self.screen = Screen::Browse;
        }
    }

    fn handle_list_action(&mut self, ctx: &mut Context, action: ListAction) {
        match action {
            ListAction::Kind(kind) => {
                self.list.set_kind(kind);
                self.refresh(ctx);
            }
            ListAction::Search | ListAction::ToggleSort | ListAction::Retry => {
                if matches!(action, ListAction::ToggleSort) {
                    self.list.toggle_sort();
                } else if matches!(action, ListAction::Search) {
                    self.list.page = 0;
                }
                ctx.community.submit(Request::Info);
                self.refresh(ctx);
            }
            ListAction::Prev => {
                if self.list.prev_page() {
                    self.refresh(ctx);
                }
            }
            ListAction::Next => {
                if self.list.next_page() {
                    self.refresh(ctx);
                }
            }
            ListAction::Download(item) => {
                self.error = None;
                ctx.toast.show("Downloading...".to_string());
                ctx.community.submit(Request::Download {
                    kind: item.kind,
                    id: item.id.clone(),
                    version: item.version,
                });
            }
            ListAction::Report(item) => self.request_account_then(ctx, Next::Report(item)),
        }
    }
}

/// Read what the player wants to share and build its form.
fn prepare_share(target: &ShareTarget) -> Result<ShareForm, String> {
    match target {
        ShareTarget::Song(path) => {
            let (bytes, meta) = prepare_song_share(path)?;
            Ok(ShareForm::for_song(bytes, &meta))
        }
        ShareTarget::Course(id) => {
            let (course, text) = user_courses()
                .into_iter()
                .find(|(c, _)| &c.id == id)
                .ok_or_else(|| "Only courses you made yourself can be shared".to_string())?;
            let share = prepare_course_share(&course, &text)?;
            Ok(ShareForm::for_course(&course.title, &course.description, share))
        }
    }
}

impl PlyScene for CommunityScene {
    fn route(&self) -> Option<crate::nav::Route> {
        Some(crate::nav::Route::Community)
    }

    fn update(&mut self, ctx: &mut Context, _delta: Duration) -> Option<NeothesiaEvent> {
        for response in ctx.community.poll() {
            self.apply(ctx, response);
        }
        if is_key_pressed(KeyCode::Escape) {
            match self.screen {
                Screen::Browse => return Some(NeothesiaEvent::Back),
                Screen::RecoveryCode(_) => self.finish_recovery(ctx),
                _ => self.screen = Screen::Browse,
            }
        }
        self.pending.take()
    }

    fn render(&mut self, ctx: &mut Context) {
        clear_background(ui::rgb(colors::BACKGROUND));
        let input = ui::content_input();
        let left = 80.0;
        match &self.screen {
            Screen::Browse => self.render_browse(ctx, left, input),
            Screen::Nickname => match self.nickname.render(left, 100.0 + T, input) {
                NickAction::Submit => {
                    if let Some(req) = self.nickname.submit() {
                        ctx.community.submit(req);
                    }
                }
                NickAction::Cancel => {
                    self.next = None;
                    self.screen = Screen::Browse;
                }
                NickAction::None => {}
            },
            Screen::RecoveryCode(code) => {
                let code = code.clone();
                ui::title("Your account is ready", left, 100.0 + T);
                ui::body("Your recovery code:", left, 170.0 + T, 20.0);
                ply_fonts::draw_mono(&code, left, 230.0 + T, 40.0, ui::rgb(colors::PRIMARY));
                ui::body(
                    "Save this code to restore your account on another computer",
                    left,
                    290.0 + T,
                    20.0,
                );
                if ui::button("I saved it", left, 340.0 + T, 220.0, 56.0, true, input) {
                    self.finish_recovery(ctx);
                }
            }
            Screen::Share => {
                if let Some(form) = self.share.as_mut() {
                    match form.render(left, 100.0 + T, input) {
                        FormAction::Submit => {
                            if let Some(req) = form.take_request() {
                                ctx.community.submit(req);
                            }
                        }
                        FormAction::Cancel => {
                            self.share = None;
                            self.screen = Screen::Browse;
                        }
                        FormAction::None => {}
                    }
                } else {
                    self.screen = Screen::Browse;
                }
            }
            Screen::Report(item) => {
                let item = item.clone();
                ui::title("Report a problem", left, 100.0 + T);
                ui::body(&format!("{} (by {})", item.title, item.uploader), left, 150.0 + T, 20.0);
                let reasons = [
                    ("Rights problem (copyright)", ReportReason::Copyright),
                    ("Broken file", ReportReason::Broken),
                    ("Offensive", ReportReason::Offensive),
                    ("Something else", ReportReason::Other),
                ];
                for (i, (label, reason)) in reasons.into_iter().enumerate() {
                    if ui::button(label, left, 200.0 + T + i as f32 * 70.0, 360.0, 56.0, i == 0, input) {
                        ctx.community.submit(Request::Report(Report {
                            kind: item.kind,
                            id: item.id.clone(),
                            reason,
                            note: None,
                        }));
                    }
                }
                if ui::button("Cancel", left, 200.0 + T + 4.0 * 70.0, 160.0, 56.0, false, input) {
                    self.screen = Screen::Browse;
                }
                if ctx.community.busy() {
                    ui::body("Sending...", left + 200.0, 200.0 + T + 4.0 * 70.0 + 36.0, 18.0);
                }
            }
        }

        // Drawn last, like the other pages.
        let (mx, my) = vmouse();
        match self.header.render(mx, my, is_mouse_button_pressed(MouseButton::Left)) {
            Some(NavItem::Back) => self.pending = Some(NeothesiaEvent::Back),
            Some(NavItem::Community) => self.screen = Screen::Browse,
            Some(nav) => self.pending = Some(nav.event(None)),
            None => {}
        }
    }
}

impl CommunityScene {
    fn finish_recovery(&mut self, ctx: &Context) {
        match self.next.take() {
            Some(next) => self.go(ctx, next),
            None => self.screen = Screen::Browse,
        }
    }

    fn render_browse(&mut self, ctx: &mut Context, left: f32, input: (f32, f32, bool)) {
        ui::title("Community", left, 80.0 + T);
        if ctx.config.community_server().is_none() {
            ui::body("No community server set", left, 150.0 + T, 22.0);
            let entered = self.server_field.render(left, 180.0 + T, 640.0, 48.0, input);
            let saved = ui::button("Save", left + 660.0, 180.0 + T, 140.0, 48.0, true, input);
            if (entered || saved) && !self.server_field.text.trim().is_empty() {
                let url = self.server_field.text.trim().to_string();
                ctx.config.set_community_server(Some(url.clone()));
                ctx.config.save();
                ctx.community.submit(Request::SetServer(url));
                ctx.community.submit(Request::Info);
                ctx.community.submit(self.list.request());
            }
            return;
        }
        let busy = ctx.community.busy();
        let contact = ctx.community.takedown_contact.clone();
        let error = self.error.as_ref().map(|(m, r)| (m.as_str(), *r));
        let action = self.list.render(left, 120.0 + T, input, busy, error, contact.as_deref());
        if let Some(action) = action {
            self.handle_list_action(ctx, action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use community_proto::api::{ApiError, ItemKind};

    fn api(code: ApiErrorCode, existing: Option<ItemSummary>) -> ClientError {
        ClientError::Api(ApiError { code, message: "server text".into(), existing })
    }

    #[test]
    fn error_messages_cover_all_codes() {
        use ApiErrorCode::*;
        // Adding a code without a message here fails to compile.
        let all = |c: ApiErrorCode| match c {
            NicknameTaken | NicknameInvalid | BadSignature | ClockSkew | Replay | RateLimited
            | Banned | UploadBlocked | Struck | AlreadyShared | RightsRequired | InvalidFile
            | TooLarge | NotFound | NotOwner | Unknown => c,
        };
        let codes = [
            NicknameTaken, NicknameInvalid, BadSignature, ClockSkew, Replay, RateLimited, Banned,
            UploadBlocked, Struck, AlreadyShared, RightsRequired, InvalidFile, TooLarge, NotFound,
            NotOwner, Unknown,
        ];
        let mut seen = std::collections::HashSet::new();
        for c in codes {
            let msg = user_message(&api(all(c), None));
            assert!(!msg.is_empty());
            assert!(!msg.contains("server text"), "{c:?} must not show raw server text");
            assert!(seen.insert(msg), "{c:?} shares its text with another code");
        }
        assert_eq!(seen.len(), 16);

        assert_eq!(user_message(&ClientError::Unreachable), "Can't reach the server");
        assert_eq!(user_message(&api(ClockSkew, None)), "Check your computer's clock");
        assert_eq!(
            user_message(&api(Struck, None)),
            "This song was removed after a report and can't be shared again"
        );
        assert_eq!(user_message(&api(NicknameTaken, None)), "That nickname is taken");
        assert_eq!(user_message(&api(UploadBlocked, None)), "Sharing is blocked for this account");
        assert_eq!(user_message(&api(RightsRequired, None)), RIGHTS_TEXT);
        let existing = ItemSummary {
            kind: ItemKind::Song,
            id: "x".into(),
            title: "t".into(),
            subtitle: String::new(),
            difficulty: 1,
            tags: vec![],
            uploader: "alice".into(),
            downloads: 0,
            uploaded_at: 0,
            version: 1,
        };
        assert_eq!(user_message(&api(AlreadyShared, Some(existing))), "Already shared by alice");
    }
}
