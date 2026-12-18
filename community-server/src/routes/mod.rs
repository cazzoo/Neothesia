use crate::AppState;
use axum::Router;
use axum::routing::{delete, get, post};

pub mod accounts;
pub mod items;
pub mod reports;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/info", get(accounts::info))
        .route("/v1/accounts", post(accounts::create))
        .route("/v1/accounts/by-key/{key}", get(accounts::by_key))
        .route("/v1/accounts/me", delete(accounts::delete_me))
        .route("/v1/songs", get(items::list_songs).post(items::share_song))
        .route("/v1/songs/{id}", get(items::get_song).delete(items::delete_song))
        .route("/v1/songs/{id}/file", get(items::song_file))
        .route("/v1/courses", get(items::list_courses).post(items::share_course))
        .route(
            "/v1/courses/{nick}/{course}",
            get(items::get_course).delete(items::delete_course),
        )
        .route("/v1/courses/{nick}/{course}/file", get(items::course_file))
        .route("/v1/reports", post(reports::create))
}
