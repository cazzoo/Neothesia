mod common;
use axum::http::StatusCode;
use common::*;
use community_proto::api::ItemKind;
use community_server::admin::{self, TakedownReason};

async fn song(t: &TestApp, id: &community_proto::auth::Identity, pitch: u8) -> String {
    let (s, v) = t.share("songs", id, &meta(&format!("S{pitch}"), true), &midi(pitch)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v["id"].as_str().unwrap().to_string()
}

fn take(t: &TestApp, kind: ItemKind, id: &str, reason: TakedownReason) -> Result<(), String> {
    t.state
        .with_db(|c| Ok(admin::takedown(c, t.dir.path(), t.now(), kind, id, reason, Some("note"), 3)))
        .unwrap()
}

#[tokio::test]
async fn takedown_keeps_record_and_removes_file() {
    let t = test_app();
    let a = t.account("alice").await;
    let id = song(&t, &a, 60).await;
    let file = t.dir.path().join("files").join(&id);
    assert!(file.exists());
    let rep = serde_json::json!({"kind": "song", "id": id, "reason": "copyright"});
    t.json("POST", "/v1/reports", Some(&a), &rep).await;
    take(&t, ItemKind::Song, &id, TakedownReason::Copyright).unwrap();
    assert!(!file.exists());
    let (reason, note, at, title): (String, String, i64, String) = t
        .state
        .with_db(|c| Ok(c.query_row(
            "SELECT takedown_reason, takedown_note, taken_down_at, title FROM items WHERE id = ?1",
            [&id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?))
        .unwrap();
    assert_eq!((reason.as_str(), note.as_str(), title.as_str()), ("copyright", "note", "S60"));
    assert_eq!(at, t.now());
    let open = t.state.with_db(|c| Ok(admin::open_reports(c)?)).unwrap();
    assert!(open.is_empty());
    let (s, _) = t.get_json(&format!("/v1/songs/{id}")).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(take(&t, ItemKind::Song, &id, TakedownReason::Other).is_err());
}

#[tokio::test]
async fn takedown_blocks_reupload() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    let id = song(&t, &a, 60).await;
    take(&t, ItemKind::Song, &id, TakedownReason::Offensive).unwrap();
    let (s, v) = t.share("songs", &b, &meta("Again", true), &midi(60)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("struck")));
}

#[tokio::test]
async fn third_copyright_takedown_blocks_uploads() {
    let t = test_app();
    let a = t.account("alice").await;
    for p in [60, 61] {
        let id = song(&t, &a, p).await;
        take(&t, ItemKind::Song, &id, TakedownReason::Copyright).unwrap();
    }
    // Other reasons do not count.
    let id = song(&t, &a, 62).await;
    take(&t, ItemKind::Song, &id, TakedownReason::Other).unwrap();
    let (s, _) = t.share("songs", &a, &meta("Fine", true), &midi(63)).await;
    assert_eq!(s, StatusCode::CREATED);
    let id = song(&t, &a, 64).await;
    take(&t, ItemKind::Song, &id, TakedownReason::Copyright).unwrap();
    let (s, v) = t.share("songs", &a, &meta("Blocked", true), &midi(65)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("upload_blocked")));
}

#[tokio::test]
async fn unban_lifts_block() {
    let t = test_app();
    let a = t.account("alice").await;
    for p in [60, 61, 62] {
        let id = song(&t, &a, p).await;
        take(&t, ItemKind::Song, &id, TakedownReason::Copyright).unwrap();
    }
    let (s, _) = t.share("songs", &a, &meta("X", true), &midi(70)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    t.state.with_db(|c| Ok(admin::set_banned(c, "Alice", true))).unwrap().unwrap();
    let (s, v) = t.share("songs", &a, &meta("X", true), &midi(70)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("banned")));
    t.state.with_db(|c| Ok(admin::set_banned(c, "alice", false))).unwrap().unwrap();
    let (s, v) = t.share("songs", &a, &meta("X", true), &midi(70)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert!(t.state.with_db(|c| Ok(admin::set_banned(c, "ghost", true))).unwrap().is_err());
}

#[tokio::test]
async fn hide_and_unhide() {
    let t = test_app();
    let a = t.account("alice").await;
    let id = song(&t, &a, 60).await;
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Song, &id, true))).unwrap().unwrap();
    let (s, _) = t.get_json(&format!("/v1/songs/{id}")).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Song, &id, false))).unwrap().unwrap();
    let (s, _) = t.get_json(&format!("/v1/songs/{id}")).await;
    assert_eq!(s, StatusCode::OK);
}
