mod common;
use axum::http::StatusCode;
use common::*;
use serde_json::json;

const SCALE: &str = r#"Scale(tonic: "C4", octaves: 1, hands: Both, value: 4)"#;

async fn share_song(t: &TestApp, id: &community_proto::auth::Identity, title: &str, pitch: u8) -> serde_json::Value {
    let (s, v) = t.share("songs", id, &meta(title, true), &midi(pitch)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v
}

#[tokio::test]
async fn share_song_requires_rights() {
    let t = test_app();
    let a = t.account("alice").await;
    let (s, v) = t.share("songs", &a, &meta("Tune", false), &midi(60)).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], "rights_required");
    let (s, _) = t.get_json("/v1/songs").await;
    assert_eq!(s, StatusCode::OK);
    let item = share_song(&t, &a, "Tune", 60).await;
    assert_eq!(item["uploader"], "alice");
    assert_eq!(item["id"].as_str().unwrap().len(), 64);
    // Bad MIDI and oversize.
    let (s, v) = t.share("songs", &a, &meta("Bad", true), b"not midi").await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_file")));
    let t2 = test_app_with(|c| c.limits.max_midi_bytes = 10);
    let b = t2.account("bob").await;
    let (s, v) = t2.share("songs", &b, &meta("Big", true), &midi(60)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::PAYLOAD_TOO_LARGE, Some("too_large")));
}

#[tokio::test]
async fn same_midi_twice_returns_already_shared() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    let first = share_song(&t, &a, "Tune", 60).await;
    let (s, v) = t.share("songs", &b, &meta("Copy", true), &midi(60)).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["code"], "already_shared");
    assert_eq!(v["existing"]["id"], first["id"]);
    assert_eq!(v["existing"]["uploader"], "alice");
}

#[tokio::test]
async fn list_search_and_sort() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    let s1 = share_song(&t, &a, "Moonlight", 60).await;
    let _s2 = share_song(&t, &b, "Sunrise", 61).await;
    let s3 = share_song(&t, &a, "Rain 100%", 62).await;
    let (_, v) = t.get_json("/v1/songs").await;
    let titles: Vec<_> = v["items"].as_array().unwrap().iter().map(|i| i["title"].as_str().unwrap()).collect();
    assert_eq!(titles, ["Rain 100%", "Sunrise", "Moonlight"]);
    assert_eq!(v["has_more"], false);
    let (_, v) = t.get_json("/v1/songs?q=MOON").await;
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    let (_, v) = t.get_json("/v1/songs?q=bob").await; // uploader
    assert_eq!(v["items"][0]["title"], "Sunrise");
    let (_, v) = t.get_json("/v1/songs?q=easy").await; // tag
    assert_eq!(v["items"].as_array().unwrap().len(), 3);
    let (_, v) = t.get_json("/v1/songs?q=%25").await; // literal percent
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
    // Popular: download s1 twice from different callers.
    for ip in [[1, 1, 1, 1], [2, 2, 2, 2]] {
        let (s, _) = t.raw("GET", &format!("/v1/songs/{}/file", s1["id"].as_str().unwrap()), None, None, None, vec![], ip).await;
        assert_eq!(s, StatusCode::OK);
    }
    let _ = s3;
    let (_, v) = t.get_json("/v1/songs?sort=popular").await;
    assert_eq!(v["items"][0]["title"], "Moonlight");
    assert_eq!(v["items"][0]["downloads"], 2);
    // Paging: 25 more songs.
    for i in 0..22u8 {
        share_song(&t, &a, &format!("Extra {i}"), 10 + i).await;
        t.advance(86_400);
    }
    let (_, p0) = t.get_json("/v1/songs").await;
    assert_eq!(p0["items"].as_array().unwrap().len(), 20);
    assert_eq!(p0["has_more"], true);
    let (_, p1) = t.get_json("/v1/songs?page=1").await;
    assert_eq!(p1["items"].as_array().unwrap().len(), 5);
    assert_eq!(p1["has_more"], false);
}

#[tokio::test]
async fn download_counted_once_per_day() {
    let t = test_app();
    let a = t.account("alice").await;
    let item = share_song(&t, &a, "Tune", 60).await;
    let path = format!("/v1/songs/{}/file", item["id"].as_str().unwrap());
    let (s, body) = t.call("GET", &path, None, vec![]).await;
    assert_eq!((s, body), (StatusCode::OK, midi(60)));
    t.call("GET", &path, None, vec![]).await;
    let (_, v) = t.get_json(&format!("/v1/songs/{}", item["id"].as_str().unwrap())).await;
    assert_eq!(v["downloads"], 1);
    t.advance(86_400);
    t.call("GET", &path, None, vec![]).await;
    let (_, v) = t.get_json(&format!("/v1/songs/{}", item["id"].as_str().unwrap())).await;
    assert_eq!(v["downloads"], 2);
    let (s, _) = t.call("GET", "/v1/songs/nope/file", None, vec![]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn course_with_song_file_rejected() {
    let t = test_app();
    let a = t.account("alice").await;
    let ron = course_ron("mine", r#"SongFile(path: "/home/me/x.mid", start_bar: 1, end_bar: 2)"#);
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_file")));
    let ron = course_ron("mine", r#"CommunitySong(id: "deadbeef", start_bar: 1, end_bar: 2)"#);
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")));
    let song = share_song(&t, &a, "Tune", 60).await;
    let ron = course_ron("mine", &format!(r#"CommunitySong(id: "{}", start_bar: 1, end_bar: 1)"#, song["id"].as_str().unwrap()));
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["id"], "alice/mine");
}

#[tokio::test]
async fn course_referencing_struck_song_rejected() {
    let t = test_app();
    let a = t.account("alice").await;
    let song = share_song(&t, &a, "Tune", 60).await;
    let sid = song["id"].as_str().unwrap().to_string();
    t.state
        .with_db(|c| {
            c.execute("UPDATE items SET taken_down_at = 1 WHERE kind = 'song'", [])?;
            c.execute("INSERT INTO struck VALUES (?1, 'song', 1)", [&sid])?;
            Ok(())
        })
        .unwrap();
    let ron = course_ron("mine", &format!(r#"CommunitySong(id: "{sid}", start_bar: 1, end_bar: 1)"#));
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("struck")));
}

#[tokio::test]
async fn struck_song_reupload_refused() {
    let t = test_app();
    let a = t.account("alice").await;
    let sha = community_proto::ids::song_id(&midi(70));
    t.state.with_db(|c| { c.execute("INSERT INTO struck VALUES (?1, 'song', 1)", [&sha])?; Ok(()) }).unwrap();
    let (s, v) = t.share("songs", &a, &meta("Tune", true), &midi(70)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("struck")));
}

#[tokio::test]
async fn reshare_course_bumps_version() {
    let t = test_app();
    let a = t.account("alice").await;
    let ron = course_ron("mine", SCALE);
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!((s, v["version"].as_u64()), (StatusCode::CREATED, Some(1)));
    let ron2 = course_ron("mine", r#"Scale(tonic: "D4", octaves: 1, hands: Both, value: 4)"#);
    let (s, v) = t.share("courses", &a, &meta("Mine v2", true), ron2.as_bytes()).await;
    assert_eq!((s, v["version"].as_u64()), (StatusCode::OK, Some(2)), "{v}");
    let (_, v) = t.get_json("/v1/courses/Alice/mine").await;
    assert_eq!(v["title"], "Mine v2");
    let (_, body) = t.call("GET", "/v1/courses/alice/mine/file", None, vec![]).await;
    assert_eq!(body, ron2.as_bytes());
    let (_, v) = t.get_json("/v1/courses").await;
    assert_eq!(v["items"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn other_user_cannot_overwrite_course() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    // Course ids are namespaced by uploader, so bob's "mine" is bob/mine; force a clash in the table.
    let ron = course_ron("mine", SCALE);
    t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    t.state.with_db(|c| { c.execute("UPDATE items SET uploader_key = 'someone-else'", [])?; Ok(()) }).unwrap();
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::FORBIDDEN, Some("not_owner")));
    let (s, v) = t.share("courses", &b, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(v["id"], "bob/mine");
}

#[tokio::test]
async fn owner_delete_hides() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    let item = share_song(&t, &a, "Tune", 60).await;
    let path = format!("/v1/songs/{}", item["id"].as_str().unwrap());
    let (s, _) = t.call("DELETE", &path, Some(&b), vec![]).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, _) = t.call("DELETE", &path, Some(&a), vec![]).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = t.get_json(&path).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (_, v) = t.get_json("/v1/songs").await;
    assert!(v["items"].as_array().unwrap().is_empty());
    // A deleted account's items disappear too.
    let c = share_song(&t, &b, "Other", 61).await;
    t.call("DELETE", "/v1/accounts/me", Some(&b), vec![]).await;
    let (s, _) = t.get_json(&format!("/v1/songs/{}", c["id"].as_str().unwrap())).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn upload_daily_limit() {
    let t = test_app_with(|c| c.limits.uploads_per_key_per_day = 2);
    let a = t.account("alice").await;
    share_song(&t, &a, "One", 60).await;
    share_song(&t, &a, "Two", 61).await;
    let (s, v) = t.share("songs", &a, &meta("Three", true), &midi(62)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::TOO_MANY_REQUESTS, Some("rate_limited")));
}

#[tokio::test]
async fn report_saved() {
    let t = test_app();
    let a = t.account("alice").await;
    let item = share_song(&t, &a, "Tune", 60).await;
    let rep = json!({"kind": "song", "id": item["id"], "reason": "copyright", "note": "not theirs"});
    let (s, _) = t.json("POST", "/v1/reports", Some(&a), &rep).await;
    assert_eq!(s, StatusCode::OK);
    let n: i64 = t.state.with_db(|c| Ok(c.query_row("SELECT count(*) FROM reports WHERE reason = 'copyright' AND closed_at IS NULL", [], |r| r.get(0))?)).unwrap();
    assert_eq!(n, 1);
    let bad = json!({"kind": "song", "id": "nope", "reason": "broken"});
    let (s, _) = t.json("POST", "/v1/reports", Some(&a), &bad).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}
