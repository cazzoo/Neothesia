//! First account step: choose a nickname (the key is made on the player's computer).

use super::user_message;
use crate::community::Request;
use crate::community::client::ClientError;
use crate::scene::courses::ui;
use crate::ui::components::TextField;
use community_proto::api::ApiError;
use community_proto::ids::validate_nickname;
use neothesia_core::design::colors;

pub struct NicknameForm {
    pub nick: TextField,
    pub error: Option<String>,
}

pub enum NickAction {
    None,
    Submit,
    Cancel,
}

impl NicknameForm {
    pub fn new() -> Self {
        Self {
            nick: TextField::new(20, "Nickname")
                .allowing(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
            error: None,
        }
    }

    /// The request to send, or an inline error when the nickname is not valid.
    pub fn submit(&mut self) -> Option<Request> {
        match validate_nickname(&self.nick.text) {
            Ok(_) => {
                self.error = None;
                Some(Request::CreateAccount(self.nick.text.clone()))
            }
            Err(code) => {
                self.error = Some(user_message(&ClientError::Api(ApiError {
                    code,
                    message: String::new(),
                    existing: None,
                })));
                None
            }
        }
    }

    /// Show a server error under the field; the typed text stays.
    pub fn apply_error(&mut self, e: &ClientError) {
        self.error = Some(user_message(e));
    }

    pub fn render(&mut self, left: f32, top: f32, input: (f32, f32, bool)) -> NickAction {
        ui::title("Choose a nickname", left, top);
        ui::body(
            "Other players see it next to what you share. 3 to 20 letters, digits, - or _.",
            left,
            top + 44.0,
            18.0,
        );
        let entered = self.nick.render(left, top + 70.0, 420.0, 48.0, input);
        let mut action = NickAction::None;
        if ui::button("Create account", left, top + 140.0, 220.0, 52.0, true, input) || entered {
            action = NickAction::Submit;
        }
        if ui::button("Cancel", left + 240.0, top + 140.0, 140.0, 52.0, false, input) {
            action = NickAction::Cancel;
        }
        if let Some(e) = &self.error {
            crate::scene::ply_fonts::draw_body(e, left, top + 230.0, 18.0, ui::rgb(colors::ERROR));
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use community_proto::api::ApiErrorCode;

    #[test]
    fn invalid_nickname_is_refused_locally() {
        let mut f = NicknameForm::new();
        f.nick.type_in("ab", 0);
        assert!(f.submit().is_none());
        assert!(f.error.is_some());
        f.nick.type_in("c", 0);
        assert!(matches!(f.submit(), Some(Request::CreateAccount(n)) if n == "abc"));
        assert!(f.error.is_none());
    }

    #[test]
    fn nickname_taken_keeps_the_typed_text() {
        let mut f = NicknameForm::new();
        f.nick.type_in("alice", 0);
        f.apply_error(&ClientError::Api(ApiError {
            code: ApiErrorCode::NicknameTaken,
            message: "taken".into(),
            existing: None,
        }));
        assert_eq!(f.nick.text, "alice");
        assert_eq!(f.error.as_deref(), Some("That nickname is taken"));
    }
}
