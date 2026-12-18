use crate::AppState;
use crate::auth::Signed;
use crate::error::{ApiFail, ApiResult};
use axum::Json;
use axum::extract::State;
use community_proto::api::{ApiErrorCode, ItemKind, Report};
use rusqlite::params;

const MAX_NOTE_CHARS: usize = 280;

pub fn kind_str(k: ItemKind) -> &'static str {
    match k {
        ItemKind::Song => "song",
        ItemKind::Course => "course",
    }
}

pub async fn create(State(state): State<AppState>, s: Signed) -> ApiResult<Json<()>> {
    let r: Report = serde_json::from_slice(&s.body)
        .map_err(|_| ApiFail::new(ApiErrorCode::InvalidFile, "malformed report"))?;
    let note: String = r.note.unwrap_or_default().chars().take(MAX_NOTE_CHARS).collect();
    let reason = serde_json::to_value(r.reason)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "other".into());
    let now = state.now();
    // Reports need a live account, so a banned or throwaway key cannot spam them.
    let acct = state.with_db(|c| Ok(crate::db::account_by_key(c, &s.key)?))?;
    if !acct.is_some_and(|a| a.deleted_at.is_none()) {
        return Err(ApiFail::new(ApiErrorCode::NotFound, "create an account first"));
    }
    if !state.limiter().allow_report(&s.key, now, state.config.limits.reports_per_key_per_day) {
        return Err(ApiFail::new(ApiErrorCode::RateLimited, "too many reports today"));
    }
    state.with_db(|c| {
        let exists: bool = c.query_row(
            "SELECT count(*) > 0 FROM items WHERE kind = ?1 AND id = ?2",
            params![kind_str(r.kind), r.id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(ApiFail::not_found());
        }
        c.execute(
            "INSERT INTO reports(kind, item_id, reason, note, reporter_key, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![kind_str(r.kind), r.id, reason, note, s.key, now],
        )?;
        Ok(())
    })?;
    Ok(Json(()))
}
