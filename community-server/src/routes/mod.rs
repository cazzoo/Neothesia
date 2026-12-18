use crate::AppState;
use axum::Router;
use axum::routing::{delete, get, post};

pub mod accounts;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/info", get(accounts::info))
        .route("/v1/accounts", post(accounts::create))
        .route("/v1/accounts/by-key/{key}", get(accounts::by_key))
        .route("/v1/accounts/me", delete(accounts::delete_me))
}
