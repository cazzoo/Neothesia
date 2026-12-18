use crate::AppState;
use crate::auth::Signed;
use crate::db::{self, AccountRow};
use crate::error::{ApiFail, ApiResult};
use crate::limits::DAY;
use axum::Json;
use axum::extract::{Path, State};
use community_proto::api::{Account, ApiErrorCode, CreateAccount, ServerInfo};
use community_proto::ids::validate_nickname;
use rusqlite::params;

/// A deleted account's nickname stays reserved this long.
pub const RESERVE_SECS: i64 = 30 * DAY;

pub async fn info(State(state): State<AppState>) -> Json<ServerInfo> {
    Json(ServerInfo { takedown_contact: state.config.takedown_contact.clone() })
}

fn to_account(a: &AccountRow) -> Account {
    Account { nickname: a.nickname.clone(), public_key: a.public_key.clone() }
}

pub async fn create(State(state): State<AppState>, s: Signed) -> ApiResult<Json<Account>> {
    let req: CreateAccount = serde_json::from_slice(&s.body)
        .map_err(|_| ApiFail::new(ApiErrorCode::NicknameInvalid, "expected {\"nickname\": ...}"))?;
    let nick = validate_nickname(&req.nickname)
        .map_err(|c| ApiFail::new(c, "nickname must be 3-20 letters, digits, _ or -"))?;
    let now = state.now();
    let max_accounts = state.config.limits.accounts_per_ip_per_day;

    let existing = state.with_db(|c| Ok(db::account_by_key(c, &s.key)?))?;
    if let Some(a) = existing {
        if a.deleted_at.is_some() {
            return Err(ApiFail::new(
                ApiErrorCode::NotFound,
                "this account was deleted; start again with a new recovery code",
            ));
        }
        return Ok(Json(to_account(&a)));
    }
    if !state.limiter().account_allowed(&s.ip, now, max_accounts) {
        return Err(ApiFail::new(ApiErrorCode::RateLimited, "too many accounts created today"));
    }
    state.with_db(|c| {
        let tx = c.unchecked_transaction()?;
        if let Some(holder) = db::account_by_nickname(&tx, &nick)? {
            match holder.deleted_at {
                // Reservation over: free the nickname by renaming the dead row.
                Some(t) if t + RESERVE_SECS <= now => {
                    tx.execute(
                        "UPDATE accounts SET nickname = ?1 WHERE public_key = ?2",
                        params![format!("deleted:{}", holder.public_key), holder.public_key],
                    )?;
                }
                _ => return Err(ApiFail::new(ApiErrorCode::NicknameTaken, "nickname is taken")),
            }
        }
        tx.execute(
            "INSERT INTO accounts(public_key, nickname, created_at) VALUES (?1, ?2, ?3)",
            params![s.key, nick, now],
        )?;
        tx.commit()?;
        Ok(())
    })?;
    // Only a created account counts against the per-IP quota.
    state.limiter().count_account(&s.ip, now);
    Ok(Json(Account { nickname: nick, public_key: s.key }))
}

pub async fn by_key(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> ApiResult<Json<Account>> {
    let key = key.to_ascii_lowercase();
    let a = state.with_db(|c| Ok(db::account_by_key(c, &key)?))?;
    match a {
        Some(a) if a.deleted_at.is_none() => Ok(Json(to_account(&a))),
        _ => Err(ApiFail::not_found()),
    }
}

pub async fn delete_me(State(state): State<AppState>, s: Signed) -> ApiResult<Json<()>> {
    let now = state.now();
    state.with_db(|c| {
        let tx = c.unchecked_transaction()?;
        let n = tx.execute(
            "UPDATE accounts SET deleted_at = ?1 WHERE public_key = ?2 AND deleted_at IS NULL",
            params![now, s.key],
        )?;
        if n == 0 {
            return Err(ApiFail::not_found());
        }
        // Items vanish with the account (the VISIBLE filter checks `deleted_at`); no flag needed.
        tx.commit()?;
        Ok(())
    })?;
    Ok(Json(()))
}
