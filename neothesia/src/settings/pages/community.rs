//! Settings > Community: server address and this computer's account.

use crate::community::{Request, Response, keystore};
use crate::context::Context;
use crate::scene::community::user_message;
use crate::scene::courses::ui;
use crate::scene::ply_fonts;
use crate::ui::components::TextField;
use neothesia_core::design::colors;

pub struct CommunityPage {
    server: TextField,
    restore: TextField,
    /// The recovery code while it is shown.
    code: Option<String>,
    confirm_delete: bool,
    message: Option<String>,
    started: bool,
}

impl CommunityPage {
    pub fn new() -> Self {
        Self {
            server: TextField::new(200, "https://community.example.org"),
            restore: TextField::new(60, "Recovery code"),
            code: None,
            confirm_delete: false,
            message: None,
            started: false,
        }
    }

    /// Take the worker's answers to what this page asked.
    pub fn apply(&mut self, response: &Response) {
        match response {
            Response::Account { .. } => self.message = Some("Account restored".to_string()),
            Response::NoAccount => {
                self.message = Some("No account is registered for this code".to_string())
            }
            Response::AccountRemoved => {
                self.code = None;
                self.message = Some("Your account was deleted".to_string());
            }
            Response::Forgotten => {
                self.code = None;
                self.message = Some("This computer forgot the account".to_string());
            }
            Response::Failed { error, .. } => self.message = Some(user_message(error)),
            _ => {}
        }
        self.confirm_delete = false;
    }

    pub fn render(&mut self, ctx: &mut Context, x: f32, y: f32, mouse: (f32, f32, bool)) {
        if !self.started {
            self.started = true;
            self.server = TextField::new(200, "https://community.example.org")
                .with_text(ctx.config.community_server().unwrap_or(""));
            if ctx.config.community_server().is_some() && ctx.community.has_key && ctx.community.account.is_none() {
                ctx.community.submit(Request::LoadAccount);
            }
        }
        let left = x + 48.0;
        let mut top = y + 56.0;
        ply_fonts::draw_headline("Community", left, top, 24.0, ui::rgb(colors::ON_SURFACE));
        top += 40.0;

        ui::body("Server address", left, top, 16.0);
        let entered = self.server.render(left, top + 12.0, 560.0, 44.0, mouse);
        if ui::button("Save", left + 580.0, top + 12.0, 120.0, 44.0, true, mouse) || entered {
            let url = self.server.text.trim().to_string();
            ctx.config.set_community_server((!url.is_empty()).then(|| url.clone()));
            ctx.config.save();
            ctx.community.submit(Request::SetServer(url));
            ctx.community.submit(Request::Info);
            self.message = Some("Server address saved".to_string());
        }
        top += 90.0;

        let nick = match &ctx.community.account {
            Some(a) => a.nickname.clone(),
            None => "No account on this computer".to_string(),
        };
        ui::body("Nickname", left, top, 16.0);
        ply_fonts::draw_body(&nick, left, top + 34.0, 24.0, ui::rgb(colors::PRIMARY));
        top += 70.0;

        let has_key = ctx.community.has_key;
        let off = (-1.0, -1.0, false);
        let key_input = if has_key { mouse } else { off };
        let label = if self.code.is_some() { "Hide recovery code" } else { "Show recovery code" };
        if ui::button(label, left, top, 260.0, 44.0, false, key_input) {
            self.code = match self.code {
                Some(_) => None,
                None => keystore::load().map(|i| i.recovery_code()),
            };
        }
        if let Some(code) = &self.code {
            ply_fonts::draw_mono(code, left + 280.0, top + 30.0, 24.0, ui::rgb(colors::PRIMARY));
        }
        top += 70.0;

        ui::body("Restore from code", left, top, 16.0);
        let entered = self.restore.render(left, top + 12.0, 420.0, 44.0, mouse);
        if (ui::button("Restore", left + 440.0, top + 12.0, 140.0, 44.0, false, mouse) || entered)
            && !self.restore.text.trim().is_empty()
        {
            ctx.community.submit(Request::Restore(self.restore.text.trim().to_string()));
            self.restore.text.clear();
        }
        top += 90.0;

        if ui::button("Forget this account on this computer", left, top, 420.0, 44.0, false, key_input) {
            ctx.community.submit(Request::Forget);
        }
        top += 64.0;

        let delete_label = if self.confirm_delete {
            "Click again to delete my account"
        } else {
            "Delete my account"
        };
        let account_input = if ctx.community.account.is_some() { mouse } else { off };
        if ui::button(delete_label, left, top, 420.0, 44.0, self.confirm_delete, account_input) {
            if self.confirm_delete {
                ctx.community.submit(Request::DeleteAccount);
                self.confirm_delete = false;
            } else {
                self.confirm_delete = true;
            }
        }
        top += 70.0;

        if let Some(m) = &self.message {
            ply_fonts::draw_body(m, left, top, 18.0, ui::rgb(colors::ON_SURFACE_VARIANT));
        }
    }
}
