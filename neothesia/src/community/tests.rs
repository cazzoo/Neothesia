use super::client::{Client, ClientError};
use super::testutil::*;
use community_proto::api::{ApiErrorCode, ItemKind, ListQuery, Sort};
use community_proto::auth::Identity;
use std::time::{Duration, Instant};

#[test]
fn client_round_trip_share_list_download() {
    let srv = start_server(|_| {});
    let me = Client::new(srv.url.clone(), Some(Identity::generate()));
    assert_eq!(me.info().unwrap().takedown_contact, None);

    let acct = me.create_account("Alice").unwrap();
    assert_eq!(acct.nickname, "alice");
    assert_eq!(me.account_for_key().unwrap().nickname, "alice");

    let bytes = midi(60);
    let item = me.share(ItemKind::Song, bytes.clone(), &share_meta("Tune", true)).unwrap();
    assert_eq!(item.uploader, "alice");
    assert_eq!(item.id, community_proto::ids::song_id(&bytes));

    let page = me.list(ItemKind::Song, &ListQuery { q: Some("tun".into()), sort: Sort::Popular, page: 0 }).unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].title, "Tune");
    assert!(me.list(ItemKind::Song, &ListQuery { q: Some("zzz".into()), ..Default::default() }).unwrap().items.is_empty());

    assert_eq!(me.download(ItemKind::Song, &item.id).unwrap(), bytes);

    // The same bytes again: the server says who shared it.
    match me.share(ItemKind::Song, bytes, &share_meta("Tune", true)) {
        Err(ClientError::Api(e)) => {
            assert_eq!(e.code, ApiErrorCode::AlreadyShared);
            assert_eq!(e.existing.unwrap().uploader, "alice");
        }
        other => panic!("expected AlreadyShared, got {other:?}"),
    }
    // Taken nickname.
    let other = Client::new(srv.url.clone(), Some(Identity::generate()));
    match other.create_account("alice") {
        Err(ClientError::Api(e)) => assert_eq!(e.code, ApiErrorCode::NicknameTaken),
        other => panic!("expected NicknameTaken, got {other:?}"),
    }

    me.delete_account().unwrap();
}

#[test]
fn unreachable_server_is_error_fast() {
    // Grab a free port and close it again.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let c = Client::new(format!("http://127.0.0.1:{port}"), None);
    let t = Instant::now();
    assert_eq!(c.info().unwrap_err(), ClientError::Unreachable);
    assert!(t.elapsed() < Duration::from_secs(11));
}

#[test]
fn worker_downloads_song_and_course_with_its_songs() {
    use super::{CommunityState, Request, Response};
    let srv = start_server(|_| {});
    let me = Client::new(srv.url.clone(), Some(Identity::generate()));
    me.create_account("alice").unwrap();
    let bytes = midi(64);
    let song = me.share(ItemKind::Song, bytes.clone(), &share_meta("Tune", true)).unwrap();
    let course = format!(
        r#"(id: "c1", title: "T", description: "d", units: [(id: "u", title: "U", lessons: [(
            id: "l1", title: "L", instruction: "i",
            source: CommunitySong(id: "{}", start_bar: 1, end_bar: 1), hands: Both, tags: [], bpm: 90.0)])])"#,
        song.id
    );
    me.share(ItemKind::Course, course.into_bytes(), &share_meta("Course", true)).unwrap();

    let base = tempfile::tempdir().unwrap();
    let db = base.path().join("lib.db");
    rusqlite::Connection::open(&db).unwrap().execute_batch(super::local::SCHEMA).unwrap();
    let mut st = CommunityState::new(Some(srv.url.clone()), db.clone(), Some(base.path().to_path_buf()));
    st.submit(Request::Download { kind: ItemKind::Course, id: "alice/c1".into(), version: 1 });
    let mut got = Vec::new();
    let t = Instant::now();
    while got.is_empty() && t.elapsed() < Duration::from_secs(10) {
        got = st.poll();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(matches!(got.as_slice(), [Response::Downloaded { .. }]), "download failed");
    assert!(!st.busy());
    assert!(base.path().join("community/songs").join(format!("{}.mid", song.id)).is_file());
    assert!(base.path().join("courses/alice__c1.ron").is_file());
    let c = rusqlite::Connection::open(&db).unwrap();
    assert_eq!(super::local::version_of(&c, ItemKind::Course, "alice/c1"), Some(1));
    assert!(super::local::version_of(&c, ItemKind::Song, &song.id).is_some());
}
