//! Regression tests for the final review findings (C1, I1-I8).
mod common;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use common::*;
use community_proto::api::ItemKind;
use community_proto::auth::Identity;
use community_server::admin;
use serde_json::json;
use std::net::SocketAddr;
use tower::ServiceExt;

async fn send(t: &TestApp, req: Request<Body>, ip: [u8; 4]) -> StatusCode {
    let mut req = req;
    req.extensions_mut().insert(ConnectInfo(SocketAddr::from((ip, 1))));
    t.router.clone().oneshot(req).await.unwrap().status()
}

async fn song(t: &TestApp, id: &Identity, pitch: u8) -> String {
    let (s, v) = t.share("songs", id, &meta("Tune", true), &midi(pitch)).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    v["id"].as_str().unwrap().to_string()
}

fn song_course(id: &str, sid: &str) -> String {
    course_ron(id, &format!(r#"CommunitySong(id: "{sid}", start_bar: 1, end_bar: 1)"#))
}

#[tokio::test]
async fn recased_signature_is_a_replay() {
    let t = test_app();
    let id = t.account("alice").await;
    t.advance(1);
    let body = br#"{"nickname":"alice"}"#.to_vec();
    let h = id.sign_request("POST", "/v1/accounts", t.now(), &body);
    let mk = |sig: String| {
        Request::builder()
            .method("POST")
            .uri("/v1/accounts")
            .header("x-key", h.key.clone())
            .header("x-time", h.time.to_string())
            .header("x-sig", sig)
            .body(Body::from(body.clone()))
            .unwrap()
    };
    assert_eq!(send(&t, mk(h.sig.clone()), [1, 1, 1, 1]).await, StatusCode::OK);
    assert_eq!(send(&t, mk(h.sig.to_ascii_uppercase()), [1, 1, 1, 1]).await, StatusCode::UNAUTHORIZED);
    assert_eq!(send(&t, mk(h.sig.clone()), [1, 1, 1, 1]).await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn course_id_dot_is_refused() {
    let t = test_app();
    let a = t.account("alice").await;
    for bad in [".", "..", ".x"] {
        let (s, v) = t.share("courses", &a, &meta("C", true), course_ron(bad, SCALE).as_bytes()).await;
        assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_file")), "{bad}");
    }
}

const SCALE: &str = r#"Scale(tonic: "C4", octaves: 1, hands: Both, value: 4)"#;

#[tokio::test]
async fn huge_generated_course_is_refused() {
    let t = test_app();
    let a = t.account("alice").await;
    let pattern = vec!["1"; 20_000].join(",");
    let src = format!("FiveFinger(tonic: \"C4\", pattern: [{pattern}], hands: Both, value: 8, repeats: 255)");
    let (s, v) = t.share("courses", &a, &meta("C", true), course_ron("big", &src).as_bytes()).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_file")), "{v}");
}

#[tokio::test]
async fn owner_deleted_course_can_be_reshared() {
    let t = test_app();
    let a = t.account("alice").await;
    let ron = course_ron("mine", SCALE);
    t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    let (s, _) = t.call("DELETE", "/v1/courses/alice/mine", Some(&a), vec![]).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(t.get_json("/v1/courses/alice/mine").await.0, StatusCode::NOT_FOUND);
    let (s, v) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!((s, v["version"].as_u64()), (StatusCode::OK, Some(2)), "{v}");
    assert_eq!(t.get_json("/v1/courses/alice/mine").await.0, StatusCode::OK);
}

#[tokio::test]
async fn owner_deleted_song_can_be_shared_again_by_anyone() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    let sid = song(&t, &a, 60).await;
    t.call("DELETE", &format!("/v1/songs/{sid}"), Some(&a), vec![]).await;
    let (s, v) = t.share("songs", &b, &meta("Again", true), &midi(60)).await;
    assert!(s.is_success(), "{s} {v}");
    let (_, v) = t.get_json(&format!("/v1/songs/{sid}")).await;
    assert_eq!(v["uploader"], "bob");
    // Same for a song whose uploader deleted the account.
    let sid2 = song(&t, &b, 61).await;
    t.call("DELETE", "/v1/accounts/me", Some(&b), vec![]).await;
    let c = t.account("carol").await;
    let (s, v) = t.share("songs", &c, &meta("Again", true), &midi(61)).await;
    assert!(s.is_success(), "{s} {v}");
    assert_eq!(t.get_json(&format!("/v1/songs/{sid2}")).await.1["uploader"], "carol");
}

#[tokio::test]
async fn admin_hidden_song_cannot_be_reshared_and_leaks_nothing() {
    let t = test_app();
    let a = t.account("alice").await;
    let b = t.account("bob").await;
    let sid = song(&t, &a, 60).await;
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Song, &sid, true))).unwrap().unwrap();
    let (s, v) = t.share("songs", &b, &meta("Again", true), &midi(60)).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::CONFLICT, Some("already_shared")));
    assert!(v.get("existing").is_none(), "{v}");
    // The owner cannot undo a moderator hide by deleting and re-sharing a course either.
    let ron = course_ron("mine", SCALE);
    t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Course, "alice/mine", true))).unwrap().unwrap();
    t.call("DELETE", "/v1/courses/alice/mine", Some(&a), vec![]).await;
    let (s, _) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Course, "alice/mine", false))).unwrap().unwrap();
    // owner_deleted is still set, so it stays hidden until re-shared.
    assert_eq!(t.get_json("/v1/courses/alice/mine").await.0, StatusCode::NOT_FOUND);
    let (s, _) = t.share("courses", &a, &meta("Mine", true), ron.as_bytes()).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn courses_follow_the_liveness_of_their_songs() {
    let t = test_app();
    let a = t.account("alice").await;
    let sid = song(&t, &a, 60).await;
    let (s, v) = t.share("courses", &a, &meta("C", true), song_course("c", &sid).as_bytes()).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!(t.get_json("/v1/courses/alice/c").await.0, StatusCode::OK);
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Song, &sid, true))).unwrap().unwrap();
    assert_eq!(t.get_json("/v1/courses/alice/c").await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.call("GET", "/v1/courses/alice/c/file", None, vec![]).await.0, StatusCode::NOT_FOUND);
    assert!(t.get_json("/v1/courses").await.1["items"].as_array().unwrap().is_empty());
    // A new course cannot reference the hidden song.
    let (s, _) = t.share("courses", &a, &meta("D", true), song_course("d", &sid).as_bytes()).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    // Unhide brings the course back.
    t.state.with_db(|c| Ok(admin::set_hidden(c, ItemKind::Song, &sid, false))).unwrap().unwrap();
    assert_eq!(t.get_json("/v1/courses/alice/c").await.0, StatusCode::OK);
    // Takedown of the song hides the course but keeps its row.
    t.state
        .with_db(|c| Ok(admin::takedown(c, t.dir.path(), 5, ItemKind::Song, &sid, admin::TakedownReason::Other, None, 3)))
        .unwrap()
        .unwrap();
    assert_eq!(t.get_json("/v1/courses/alice/c").await.0, StatusCode::NOT_FOUND);
    let n: i64 = t.state.with_db(|c| Ok(c.query_row("SELECT count(*) FROM items WHERE kind='course'", [], |r| r.get(0))?)).unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn forwarded_for_uses_rightmost_entry() {
    let t = test_app_with(|c| {
        c.real_ip_header = Some("x-forwarded-for".into());
        c.limits.accounts_per_ip_per_day = 1;
    });
    let mk = |nick: &str, xff: &str| {
        let id = Identity::generate();
        let body = serde_json::to_vec(&json!({ "nickname": nick })).unwrap();
        let h = id.sign_request("POST", "/v1/accounts", t.now(), &body);
        Request::builder()
            .method("POST")
            .uri("/v1/accounts")
            .header("x-key", h.key)
            .header("x-time", h.time.to_string())
            .header("x-sig", h.sig)
            .header("x-forwarded-for", xff)
            .body(Body::from(body))
            .unwrap()
    };
    assert_eq!(send(&t, mk("first", "1.1.1.1, 9.9.9.9"), [10, 0, 0, 1]).await, StatusCode::OK);
    // A different client-chosen first entry behind the same proxy-appended address: same quota.
    assert_eq!(send(&t, mk("second", "2.2.2.2, 9.9.9.9"), [10, 0, 0, 1]).await, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(send(&t, mk("third", "2.2.2.2, 8.8.8.8"), [10, 0, 0, 1]).await, StatusCode::OK);
}

#[tokio::test]
async fn download_counter_ignores_x_key() {
    let t = test_app();
    let a = t.account("alice").await;
    let sid = song(&t, &a, 60).await;
    for i in 0..5 {
        let req = Request::builder()
            .uri(format!("/v1/songs/{sid}/file"))
            .header("x-key", format!("{i:0>64}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&t, req, [10, 0, 0, 7]).await, StatusCode::OK);
    }
    assert_eq!(t.get_json(&format!("/v1/songs/{sid}")).await.1["downloads"], 1);
}

#[tokio::test]
async fn old_download_marks_are_pruned() {
    let t = test_app();
    let a = t.account("alice").await;
    let sid = song(&t, &a, 60).await;
    t.call("GET", &format!("/v1/songs/{sid}/file"), None, vec![]).await;
    t.advance(5 * 86_400);
    t.call("GET", &format!("/v1/songs/{sid}/file"), None, vec![]).await;
    let n: i64 = t.state.with_db(|c| Ok(c.query_row("SELECT count(*) FROM download_marks", [], |r| r.get(0))?)).unwrap();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn taken_nicknames_do_not_use_up_the_account_quota() {
    let t = test_app();
    t.account("alice").await;
    for _ in 0..6 {
        let id = Identity::generate();
        let body = serde_json::to_vec(&json!({"nickname": "alice"})).unwrap();
        let (s, _) = t.raw("POST", "/v1/accounts", Some(&id), None, None, body, [7, 7, 7, 7]).await;
        assert_eq!(s, StatusCode::CONFLICT);
    }
    let id = Identity::generate();
    let body = serde_json::to_vec(&json!({"nickname": "fresh"})).unwrap();
    let (s, _) = t.raw("POST", "/v1/accounts", Some(&id), None, None, body, [7, 7, 7, 7]).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn reports_need_an_account_and_are_capped() {
    let t = test_app_with(|c| c.limits.reports_per_key_per_day = 2);
    let a = t.account("alice").await;
    let sid = song(&t, &a, 60).await;
    let rep = json!({"kind": "song", "id": sid, "reason": "other"});
    let stranger = Identity::generate();
    let (s, _) = t.json("POST", "/v1/reports", Some(&stranger), &rep).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    for _ in 0..2 {
        t.advance(1);
        assert_eq!(t.json("POST", "/v1/reports", Some(&a), &rep).await.0, StatusCode::OK);
    }
    t.advance(1);
    assert_eq!(t.json("POST", "/v1/reports", Some(&a), &rep).await.0, StatusCode::TOO_MANY_REQUESTS);
}
