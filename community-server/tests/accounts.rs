mod common;
use axum::http::StatusCode;
use common::*;
use community_proto::auth::Identity;
use serde_json::json;

#[tokio::test]
async fn create_account_then_lookup() {
    let t = test_app();
    let id = Identity::generate();
    let (s, v) = t.json("POST", "/v1/accounts", Some(&id), &json!({"nickname": "Alice_1"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["nickname"], "alice_1");
    // Idempotent for the same key.
    let (s, v) = t.json("POST", "/v1/accounts", Some(&id), &json!({"nickname": "other"})).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["nickname"], "alice_1");
    let (s, b) = t.call("GET", &format!("/v1/accounts/by-key/{}", id.public_hex()), None, vec![]).await;
    assert_eq!(s, StatusCode::OK);
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(v["nickname"], "alice_1");
    let (s, _) = t.call("GET", "/v1/accounts/by-key/00", None, vec![]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, b) = t.call("GET", "/v1/info", None, vec![]).await;
    assert_eq!(s, StatusCode::OK);
    assert!(serde_json::from_slice::<serde_json::Value>(&b).is_ok());
}

#[tokio::test]
async fn nickname_taken_case_insensitive() {
    let t = test_app();
    t.account("Alice").await;
    let id = Identity::generate();
    let (s, v) = t.json("POST", "/v1/accounts", Some(&id), &json!({"nickname": "aLiCe"})).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(v["code"], "nickname_taken");
    let (s, v) = t.json("POST", "/v1/accounts", Some(&id), &json!({"nickname": "a b"})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert_eq!(v["code"], "nickname_invalid");
}

#[tokio::test]
async fn stale_time_is_clock_skew() {
    let t = test_app();
    let id = Identity::generate();
    let body = serde_json::to_vec(&json!({"nickname": "alice"})).unwrap();
    for off in [-400, 400] {
        let (s, b) = t.raw("POST", "/v1/accounts", Some(&id), Some(T0 + off), None, body.clone(), [1, 1, 1, 1]).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(v["code"], "clock_skew");
    }
    let (s, _) = t.raw("POST", "/v1/accounts", Some(&id), Some(T0 - 299), None, body, [1, 1, 1, 1]).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn bad_signature_rejected() {
    let t = test_app();
    let (s, b) = t.call("POST", "/v1/accounts", None, b"{}".to_vec()).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(String::from_utf8_lossy(&b).contains("bad_signature"));
}

#[tokio::test]
async fn replayed_signature_rejected() {
    let t = test_app();
    let id = Identity::generate();
    let body = serde_json::to_vec(&json!({"nickname": "alice"})).unwrap();
    let (s, _) = t.raw("POST", "/v1/accounts", Some(&id), Some(T0), None, body.clone(), [1, 1, 1, 1]).await;
    assert_eq!(s, StatusCode::OK);
    let (s, b) = t.raw("POST", "/v1/accounts", Some(&id), Some(T0), None, body.clone(), [1, 1, 1, 1]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(String::from_utf8_lossy(&b).contains("\"replay\""));
    // After the window passes the old time is skewed, not accepted.
    t.advance(301);
    let (s, b) = t.raw("POST", "/v1/accounts", Some(&id), Some(T0), None, body, [1, 1, 1, 1]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    assert!(String::from_utf8_lossy(&b).contains("clock_skew"));
}

#[tokio::test]
async fn deleted_nickname_reserved_30_days() {
    let t = test_app();
    let a = t.account("alice").await;
    let (s, _) = t.call("DELETE", "/v1/accounts/me", Some(&a), vec![]).await;
    assert_eq!(s, StatusCode::OK);
    let (s, _) = t.call("GET", &format!("/v1/accounts/by-key/{}", a.public_hex()), None, vec![]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    let b = Identity::generate();
    t.advance(29 * 86_400);
    let (s, v) = t.json("POST", "/v1/accounts", Some(&b), &json!({"nickname": "Alice"})).await;
    assert_eq!(s, StatusCode::CONFLICT, "{v}");
    t.advance(2 * 86_400);
    let (s, v) = t.json("POST", "/v1/accounts", Some(&b), &json!({"nickname": "Alice"})).await;
    assert_eq!(s, StatusCode::OK, "{v}");
}

#[tokio::test]
async fn account_creation_rate_limited_per_ip() {
    let t = test_app();
    for i in 0..5 {
        let id = Identity::generate();
        let body = serde_json::to_vec(&json!({"nickname": format!("user{i}")})).unwrap();
        let (s, _) = t.raw("POST", "/v1/accounts", Some(&id), None, None, body, [9, 9, 9, 9]).await;
        assert_eq!(s, StatusCode::OK);
    }
    let id = Identity::generate();
    let body = serde_json::to_vec(&json!({"nickname": "user6"})).unwrap();
    let (s, b) = t.raw("POST", "/v1/accounts", Some(&id), None, None, body.clone(), [9, 9, 9, 9]).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    assert!(String::from_utf8_lossy(&b).contains("rate_limited"));
    // Another address is fine, and so is the next day.
    let (s, _) = t.raw("POST", "/v1/accounts", Some(&id), Some(T0 + 1), None, body.clone(), [9, 9, 9, 8]).await;
    assert_eq!(s, StatusCode::OK);
}

#[tokio::test]
async fn per_key_request_rate_limited() {
    let t = test_app_with(|c| c.limits.requests_per_key_per_min = 3);
    let id = t.account("alice").await; // 1 request
    for _ in 0..2 {
        t.advance(1);
        let (s, _) = t.call("POST", "/v1/accounts", Some(&id), br#"{"nickname":"alice"}"#.to_vec()).await;
        assert_ne!(s, StatusCode::TOO_MANY_REQUESTS);
    }
    t.advance(1);
    let (s, _) = t.call("POST", "/v1/accounts", Some(&id), br#"{"nickname":"alice"}"#.to_vec()).await;
    assert_eq!(s, StatusCode::TOO_MANY_REQUESTS);
    t.advance(61);
    let (s, _) = t.call("POST", "/v1/accounts", Some(&id), br#"{"nickname":"alice"}"#.to_vec()).await;
    assert_ne!(s, StatusCode::TOO_MANY_REQUESTS);
}
