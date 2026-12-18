use crate::AppState;
use crate::auth::{Signed, client_ip_hash};
use crate::db;
use crate::error::{ApiFail, ApiResult};
use crate::limits::DAY;
use crate::routes::reports::kind_str;
use crate::validate;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use community_proto::api::{
    ApiErrorCode, ItemKind, ItemSummary, ListPage, ListQuery, ShareMeta, Sort,
};
use community_proto::ids::{course_server_id, song_id};
use rusqlite::{Connection, OptionalExtension, Row, params};

pub const PAGE_SIZE: u32 = 20;

/// Live items only. A course is live only while every song it references is live too; this is
/// computed per query, so un-hiding a song brings its courses back.
const VISIBLE: &str = "i.hidden = 0 AND i.owner_deleted = 0 AND i.taken_down_at IS NULL \
     AND a.deleted_at IS NULL \
     AND NOT EXISTS (SELECT 1 FROM course_songs cs \
         JOIN items s ON s.kind = 'song' AND s.id = cs.song_id \
         JOIN accounts sa ON sa.public_key = s.uploader_key \
         WHERE i.kind = 'course' AND cs.course_id = i.id \
           AND (s.hidden = 1 OR s.owner_deleted = 1 OR s.taken_down_at IS NOT NULL \
                OR sa.deleted_at IS NOT NULL))";
const SUMMARY_COLS: &str = "i.kind, i.id, i.title, i.subtitle, i.difficulty, i.tags_json, \
     a.nickname, i.downloads, i.uploaded_at, i.version";

fn summary(r: &Row) -> rusqlite::Result<ItemSummary> {
    let kind: String = r.get(0)?;
    let tags_json: String = r.get(5)?;
    Ok(ItemSummary {
        kind: if kind == "course" { ItemKind::Course } else { ItemKind::Song },
        id: r.get(1)?,
        title: r.get(2)?,
        subtitle: r.get(3)?,
        difficulty: r.get::<_, i64>(4)? as u8,
        tags: serde_json::from_str(&tags_json).unwrap_or_default(),
        uploader: r.get(6)?,
        downloads: r.get::<_, i64>(7)? as u64,
        uploaded_at: r.get(8)?,
        version: r.get::<_, i64>(9)? as u32,
    })
}

fn find_visible(c: &Connection, kind: ItemKind, id: &str) -> ApiResult<ItemSummary> {
    c.query_row(
        &format!(
            "SELECT {SUMMARY_COLS} FROM items i JOIN accounts a ON a.public_key = i.uploader_key
             WHERE i.kind = ?1 AND i.id = ?2 AND {VISIBLE}"
        ),
        params![kind_str(kind), id],
        summary,
    )
    .optional()?
    .ok_or_else(ApiFail::not_found)
}

fn like_pattern(q: &str) -> String {
    let mut s = String::from("%");
    for ch in q.trim().chars() {
        if matches!(ch, '%' | '_' | '\\') {
            s.push('\\');
        }
        s.push(ch);
    }
    s.push('%');
    s
}

fn list(state: &AppState, kind: ItemKind, q: ListQuery) -> ApiResult<Json<ListPage>> {
    let pattern = q.q.as_deref().filter(|s| !s.trim().is_empty()).map(like_pattern);
    let order = match q.sort {
        Sort::New => "i.uploaded_at DESC, i.rowid DESC",
        Sort::Popular => "i.downloads DESC, i.uploaded_at DESC, i.rowid DESC",
    };
    let sql = format!(
        "SELECT {SUMMARY_COLS} FROM items i JOIN accounts a ON a.public_key = i.uploader_key
         WHERE i.kind = ?1 AND {VISIBLE}
           AND (?2 IS NULL OR i.title LIKE ?2 ESCAPE '\\' OR i.subtitle LIKE ?2 ESCAPE '\\'
                OR i.tags_json LIKE ?2 ESCAPE '\\' OR a.nickname LIKE ?2 ESCAPE '\\')
         ORDER BY {order} LIMIT ?3 OFFSET ?4"
    );
    let mut items = state.with_db(|c| {
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(
            params![kind_str(kind), pattern, PAGE_SIZE + 1, q.page as i64 * PAGE_SIZE as i64],
            summary,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })?;
    let has_more = items.len() > PAGE_SIZE as usize;
    items.truncate(PAGE_SIZE as usize);
    Ok(Json(ListPage { items, page: q.page, has_more }))
}

pub async fn list_songs(State(s): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<ListPage>> {
    list(&s, ItemKind::Song, q)
}

pub async fn list_courses(State(s): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Json<ListPage>> {
    list(&s, ItemKind::Course, q)
}

fn song_path_id(id: String) -> String {
    id.to_ascii_lowercase()
}

fn course_path_id(nick: &str, course: &str) -> String {
    course_server_id(&nick.to_ascii_lowercase(), course)
}

pub async fn get_song(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Json<ItemSummary>> {
    let id = song_path_id(id);
    s.with_db(|c| find_visible(c, ItemKind::Song, &id)).map(Json)
}

pub async fn get_course(
    State(s): State<AppState>,
    Path((nick, course)): Path<(String, String)>,
) -> ApiResult<Json<ItemSummary>> {
    let id = course_path_id(&nick, &course);
    s.with_db(|c| find_visible(c, ItemKind::Course, &id)).map(Json)
}

async fn download(state: &AppState, parts: &Parts, kind: ItemKind, id: &str) -> ApiResult<Response> {
    // Dedupe by salted IP hash only: a client-chosen key would let anyone inflate the counter.
    let who = client_ip_hash(state, parts);
    let day = state.now().div_euclid(DAY);
    let sha = state.with_db(|c| {
        find_visible(c, kind, id)?;
        let sha: String = c.query_row(
            "SELECT file_sha FROM items WHERE kind = ?1 AND id = ?2",
            params![kind_str(kind), id],
            |r| r.get(0),
        )?;
        c.execute("DELETE FROM download_marks WHERE day < ?1", params![day - 1])?;
        let fresh = c.execute(
            "INSERT OR IGNORE INTO download_marks(kind, item_id, who, day) VALUES (?1, ?2, ?3, ?4)",
            params![kind_str(kind), id, who, day],
        )?;
        if fresh > 0 {
            c.execute(
                "UPDATE items SET downloads = downloads + 1 WHERE kind = ?1 AND id = ?2",
                params![kind_str(kind), id],
            )?;
        }
        Ok(sha)
    })?;
    let bytes = tokio::fs::read(state.file_path(&sha)).await?;
    let ct = match kind {
        ItemKind::Song => "audio/midi",
        ItemKind::Course => "text/plain; charset=utf-8",
    };
    Ok(([(CONTENT_TYPE, ct)], bytes).into_response())
}

pub async fn song_file(State(s): State<AppState>, parts: Parts, Path(id): Path<String>) -> ApiResult<Response> {
    download(&s, &parts, ItemKind::Song, &song_path_id(id)).await
}

pub async fn course_file(
    State(s): State<AppState>,
    parts: Parts,
    Path((nick, course)): Path<(String, String)>,
) -> ApiResult<Response> {
    download(&s, &parts, ItemKind::Course, &course_path_id(&nick, &course)).await
}

/// Split a signed multipart body into its `meta` JSON and `file` bytes.
async fn read_multipart(s: &Signed) -> ApiResult<(ShareMeta, Vec<u8>)> {
    let bad = |m: &str| ApiFail::new(ApiErrorCode::InvalidFile, m.to_string());
    let boundary = s
        .content_type
        .as_deref()
        .and_then(|ct| multer::parse_boundary(ct).ok())
        .ok_or_else(|| bad("expected a multipart upload"))?;
    let stream = futures_util::stream::once(std::future::ready(Ok::<_, std::io::Error>(s.body.clone())));
    let mut mp = multer::Multipart::new(stream, boundary);
    let (mut meta, mut file) = (None, None);
    while let Some(field) = mp.next_field().await.map_err(|_| bad("malformed multipart body"))? {
        let name = field.name().unwrap_or("").to_string();
        let data = field.bytes().await.map_err(|_| bad("malformed multipart body"))?;
        match name.as_str() {
            "meta" => meta = Some(data),
            "file" => file = Some(data.to_vec()),
            _ => {}
        }
    }
    let meta = meta.ok_or_else(|| bad("missing meta part"))?;
    let meta: ShareMeta = serde_json::from_slice(&meta).map_err(|_| bad("malformed meta"))?;
    Ok((meta, file.ok_or_else(|| bad("missing file part"))?))
}

fn remove_file_if_unused(state: &AppState, c: &Connection, sha: &str) {
    let used: bool = c
        .query_row(
            "SELECT count(*) > 0 FROM items WHERE file_sha = ?1 AND taken_down_at IS NULL",
            params![sha],
            |r| r.get(0),
        )
        .unwrap_or(true);
    if !used {
        let _ = std::fs::remove_file(state.file_path(sha));
    }
}

async fn share(state: AppState, kind: ItemKind, s: Signed) -> ApiResult<Response> {
    let now = state.now();
    let limits = &state.config.limits;

    // 1. banned (checked by the extractor) or upload-blocked; the account must exist.
    let acct = state.with_db(|c| Ok(db::account_by_key(c, &s.key)?))?;
    let acct = match acct {
        Some(a) if a.deleted_at.is_none() => a,
        _ => return Err(ApiFail::new(ApiErrorCode::NotFound, "create an account first")),
    };
    if acct.upload_blocked {
        return Err(ApiFail::new(
            ApiErrorCode::UploadBlocked,
            "uploads are blocked for this account after repeated copyright takedowns",
        ));
    }
    let (meta, bytes) = read_multipart(&s).await?;
    // 2. rights
    if !meta.rights_confirmed {
        return Err(ApiFail::new(ApiErrorCode::RightsRequired, "confirm you have the right to share this"));
    }
    validate::check_meta(&meta, kind, limits)?;
    // 3 + 4. size and parse
    // Parsing is CPU work: keep it off the async workers.
    let (limits_owned, bytes) = (limits.clone(), bytes);
    let (checked, bytes) = tokio::task::spawn_blocking(move || {
        let r = match kind {
            ItemKind::Song => validate::check_midi(&bytes, &limits_owned).map(|_| None),
            ItemKind::Course => validate::check_course(&bytes, &limits_owned).map(Some),
        };
        (r, bytes)
    })
    .await
    .map_err(|_| ApiFail::new(ApiErrorCode::Unknown, "internal error"))?;
    let (sha, item_id, song_ids) = match checked? {
        None => {
            let sha = song_id(&bytes);
            (sha.clone(), sha, Vec::new())
        }
        Some(cf) => (song_id(&bytes), course_server_id(&acct.nickname, &cf.course.id), cf.song_ids),
    };
    let tags_json = serde_json::to_string(&meta.tags).unwrap_or_else(|_| "[]".into());
    let key = s.key.clone();
    let max_uploads = limits.uploads_per_key_per_day;
    let uploads_today = state.limiter().uploads_today(&key, now);

    let (summary, created) = state.with_db(|c| {
        let tx = c.unchecked_transaction()?;
        // Songs referenced by a course must exist and be live (downloadable).
        for sid in &song_ids {
            let live: Option<bool> = tx
                .query_row(
                    "SELECT s.taken_down_at IS NULL AND s.hidden = 0 AND s.owner_deleted = 0
                            AND a.deleted_at IS NULL
                     FROM items s JOIN accounts a ON a.public_key = s.uploader_key
                     WHERE s.kind = 'song' AND s.id = ?1",
                    params![sid],
                    |r| r.get(0),
                )
                .optional()?;
            let struck: bool = tx.query_row(
                "SELECT count(*) > 0 FROM struck WHERE file_sha = ?1",
                params![sid],
                |r| r.get(0),
            )?;
            if struck {
                return Err(ApiFail::new(
                    ApiErrorCode::Struck,
                    format!("song {sid} was removed after a takedown"),
                ));
            }
            match live {
                Some(true) => {}
                None => {
                    return Err(ApiFail::new(ApiErrorCode::NotFound, format!("song {sid} is not shared")));
                }
                Some(false) => {
                    return Err(ApiFail::new(
                        ApiErrorCode::NotFound,
                        format!("song {sid} is no longer available"),
                    ));
                }
            }
        }
        // 5. struck file
        let struck: bool = tx.query_row(
            "SELECT count(*) > 0 FROM struck WHERE file_sha = ?1",
            params![sha],
            |r| r.get(0),
        )?;
        if struck {
            return Err(ApiFail::new(ApiErrorCode::Struck, "this file was removed after a takedown"));
        }
        // (uploader, taken down, version, sha, moderator-hidden, owner-deleted, uploader deleted)
        type Existing = (String, Option<i64>, i64, String, bool, bool, bool);
        let existing: Option<Existing> = tx
            .query_row(
                "SELECT i.uploader_key, i.taken_down_at, i.version, i.file_sha, i.hidden,
                        i.owner_deleted, a.deleted_at IS NOT NULL
                 FROM items i LEFT JOIN accounts a ON a.public_key = i.uploader_key
                 WHERE i.kind = ?1 AND i.id = ?2",
                params![kind_str(kind), item_id],
                |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
                },
            )
            .optional()?;
        let mut old_sha = None;
        let created = match (&existing, kind) {
            (Some((_, Some(_), ..)), ItemKind::Song) => {
                return Err(ApiFail::new(ApiErrorCode::Struck, "this file was removed after a takedown"));
            }
            // Moderator-hidden: refuse, but reveal nothing about the item.
            (Some((_, _, _, _, true, ..)), ItemKind::Song) => {
                return Err(ApiFail::new(ApiErrorCode::AlreadyShared, "this file is already shared"));
            }
            // 6. same MIDI already live
            (Some((_, _, _, _, _, false, false)), ItemKind::Song) => {
                let ex = tx.query_row(
                    &format!(
                        "SELECT {SUMMARY_COLS} FROM items i JOIN accounts a ON a.public_key = i.uploader_key
                         WHERE i.kind = 'song' AND i.id = ?1"
                    ),
                    params![item_id],
                    summary,
                )?;
                return Err(ApiFail::already_shared(ex));
            }
            // Held only by a deleted item: the row is reassigned to this uploader.
            (Some((_, _, _, prev, ..)), ItemKind::Song) => {
                old_sha = Some(prev.clone());
                false
            }
            // 7. course owned by someone else
            (Some((owner, ..)), ItemKind::Course) if *owner != key => {
                return Err(ApiFail::new(ApiErrorCode::NotOwner, "this course id belongs to another account"));
            }
            (Some((_, Some(_), ..)), _) => {
                return Err(ApiFail::new(ApiErrorCode::Struck, "this course was taken down"));
            }
            (Some((_, _, _, _, true, ..)), _) => {
                return Err(ApiFail::new(ApiErrorCode::Struck, "this course was hidden by a moderator"));
            }
            (Some((_, _, _, prev, ..)), _) => {
                old_sha = Some(prev.clone());
                false
            }
            (None, _) => true,
        };
        // 8. daily limit
        if uploads_today >= max_uploads {
            return Err(ApiFail::new(ApiErrorCode::RateLimited, "daily upload limit reached"));
        }
        if created {
            tx.execute(
                "INSERT INTO items(kind, id, title, subtitle, difficulty, tags_json, uploader_key,
                    file_sha, version, downloads, uploaded_at, rights_confirmed_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, 0, ?9, ?9)",
                params![
                    kind_str(kind), item_id, meta.title.trim(), meta.subtitle, meta.difficulty,
                    tags_json, key, sha, now
                ],
            )?;
        } else {
            tx.execute(
                "UPDATE items SET title = ?3, subtitle = ?4, difficulty = ?5, tags_json = ?6,
                    file_sha = ?7, version = version + 1, uploaded_at = ?8, rights_confirmed_at = ?8,
                    uploader_key = ?9, owner_deleted = 0
                 WHERE kind = ?1 AND id = ?2",
                params![
                    kind_str(kind), item_id, meta.title.trim(), meta.subtitle, meta.difficulty,
                    tags_json, sha, now, key
                ],
            )?;
        }
        if kind == ItemKind::Course {
            tx.execute("DELETE FROM course_songs WHERE course_id = ?1", params![item_id])?;
            for sid in &song_ids {
                tx.execute(
                    "INSERT INTO course_songs(course_id, song_id) VALUES (?1, ?2)",
                    params![item_id, sid],
                )?;
            }
        }
        // The file lands before the row commits; an orphan file is harmless.
        std::fs::write(state.file_path(&sha), &bytes)?;
        tx.commit()?;
        if let Some(old) = old_sha
            && old != sha
        {
            remove_file_if_unused(&state, c, &old);
        }
        let sum = c.query_row(
            &format!(
                "SELECT {SUMMARY_COLS} FROM items i JOIN accounts a ON a.public_key = i.uploader_key
                 WHERE i.kind = ?1 AND i.id = ?2"
            ),
            params![kind_str(kind), item_id],
            summary,
        )?;
        Ok((sum, created))
    })?;
    state.limiter().count_upload(&key, now);
    let status = if created { StatusCode::CREATED } else { StatusCode::OK };
    Ok((status, Json(summary)).into_response())
}

pub async fn share_song(State(state): State<AppState>, s: Signed) -> ApiResult<Response> {
    share(state, ItemKind::Song, s).await
}

pub async fn share_course(State(state): State<AppState>, s: Signed) -> ApiResult<Response> {
    share(state, ItemKind::Course, s).await
}

fn owner_delete(state: &AppState, key: &str, kind: ItemKind, id: &str) -> ApiResult<Json<()>> {
    state.with_db(|c| {
        let owner: Option<String> = c
            .query_row(
                "SELECT uploader_key FROM items WHERE kind = ?1 AND id = ?2",
                params![kind_str(kind), id],
                |r| r.get(0),
            )
            .optional()?;
        match owner {
            None => Err(ApiFail::not_found()),
            Some(o) if o != key => Err(ApiFail::new(ApiErrorCode::NotOwner, "not your item")),
            Some(_) => {
                c.execute(
                    "UPDATE items SET owner_deleted = 1 WHERE kind = ?1 AND id = ?2",
                    params![kind_str(kind), id],
                )?;
                Ok(Json(()))
            }
        }
    })
}

pub async fn delete_song(State(state): State<AppState>, Path(id): Path<String>, s: Signed) -> ApiResult<Json<()>> {
    owner_delete(&state, &s.key, ItemKind::Song, &song_path_id(id))
}

pub async fn delete_course(
    State(state): State<AppState>,
    Path((nick, course)): Path<(String, String)>,
    s: Signed,
) -> ApiResult<Json<()>> {
    owner_delete(&state, &s.key, ItemKind::Course, &course_path_id(&nick, &course))
}

