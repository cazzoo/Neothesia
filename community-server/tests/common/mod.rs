#![allow(dead_code)]
use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode};
use community_proto::auth::Identity;
use community_server::config::Config;
use community_server::{AppState, app};
use http_body_util::BodyExt;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use tower::ServiceExt;

pub const T0: i64 = 1_800_000_000;

pub struct TestApp {
    pub router: Router,
    pub state: AppState,
    pub dir: tempfile::TempDir,
    pub clock: Arc<AtomicI64>,
}

pub fn test_app_with(edit: impl FnOnce(&mut Config)) -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config { data_dir: dir.path().to_path_buf(), ..Config::default() };
    edit(&mut config);
    let clock = Arc::new(AtomicI64::new(T0));
    let c2 = clock.clone();
    let state = AppState::with_clock(config, Arc::new(move || c2.load(Ordering::SeqCst))).unwrap();
    TestApp { router: app(state.clone()), state, dir, clock }
}

pub fn test_app() -> TestApp {
    test_app_with(|_| {})
}

impl TestApp {
    pub fn now(&self) -> i64 {
        self.clock.load(Ordering::SeqCst)
    }

    pub fn advance(&self, secs: i64) {
        self.clock.fetch_add(secs, Ordering::SeqCst);
    }

    /// Send a request; `id` signs it at `time` (default: now) from `ip`.
    pub async fn raw(
        &self,
        method: &str,
        path: &str,
        id: Option<&Identity>,
        time: Option<i64>,
        content_type: Option<&str>,
        body: Vec<u8>,
        ip: [u8; 4],
    ) -> (StatusCode, Vec<u8>) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(id) = id {
            let h = id.sign_request(method, path.split('?').next().unwrap(), time.unwrap_or(self.now()), &body);
            req = req
                .header("x-key", h.key)
                .header("x-time", h.time.to_string())
                .header("x-sig", h.sig);
        }
        if let Some(ct) = content_type {
            req = req.header("content-type", ct);
        }
        let mut req = req.body(Body::from(body)).unwrap();
        req.extensions_mut().insert(ConnectInfo(SocketAddr::from((ip, 1234))));
        let resp = self.router.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, bytes)
    }

    pub async fn call(
        &self,
        method: &str,
        path: &str,
        id: Option<&Identity>,
        body: Vec<u8>,
    ) -> (StatusCode, Vec<u8>) {
        self.raw(method, path, id, None, None, body, [10, 0, 0, 1]).await
    }

    pub async fn json(
        &self,
        method: &str,
        path: &str,
        id: Option<&Identity>,
        body: &serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let (s, b) = self
            .raw(method, path, id, None, Some("application/json"), serde_json::to_vec(body).unwrap(), [10, 0, 0, 1])
            .await;
        (s, serde_json::from_slice(&b).unwrap_or(serde_json::Value::Null))
    }

    /// Create an account for a fresh identity from a distinct IP.
    pub async fn account(&self, nick: &str) -> Identity {
        let id = Identity::generate();
        let n = self.state.with_db(|c| Ok(c.query_row("SELECT count(*) FROM accounts", [], |r| r.get::<_, u8>(0))?)).unwrap();
        let (s, v) = self
            .raw(
                "POST",
                "/v1/accounts",
                Some(&id),
                None,
                Some("application/json"),
                serde_json::to_vec(&serde_json::json!({ "nickname": nick })).unwrap(),
                [10, 1, 0, n],
            )
            .await;
        assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&v));
        id
    }
}

/// A tiny valid MIDI file; `pitch` makes distinct files.
pub fn midi(pitch: u8) -> Vec<u8> {
    use midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};
    let ticks = midly::num::u15::new(480);
    let mut smf = Smf::new(Header::new(Format::SingleTrack, Timing::Metrical(ticks)));
    let ev = |delta: u32, kind| TrackEvent { delta: delta.into(), kind };
    smf.tracks.push(vec![
        ev(0, TrackEventKind::Meta(MetaMessage::Tempo(500_000.into()))),
        ev(0, TrackEventKind::Midi { channel: 0.into(), message: MidiMessage::NoteOn { key: pitch.into(), vel: 90.into() } }),
        ev(480, TrackEventKind::Midi { channel: 0.into(), message: MidiMessage::NoteOff { key: pitch.into(), vel: 0.into() } }),
        ev(0, TrackEventKind::Meta(MetaMessage::EndOfTrack)),
    ]);
    let mut out = Vec::new();
    smf.write_std(&mut out).unwrap();
    out
}

pub fn multipart(meta: &serde_json::Value, file: &[u8]) -> (String, Vec<u8>) {
    let b = "XBOUNDARYX";
    let mut body = Vec::new();
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"meta\"\r\nContent-Type: application/json\r\n\r\n{meta}\r\n").into_bytes());
    body.extend(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"f\"\r\nContent-Type: application/octet-stream\r\n\r\n").into_bytes());
    body.extend(file);
    body.extend(format!("\r\n--{b}--\r\n").into_bytes());
    (format!("multipart/form-data; boundary={b}"), body)
}

pub fn meta(title: &str, rights: bool) -> serde_json::Value {
    serde_json::json!({"title": title, "subtitle": "Artist", "difficulty": 2, "tags": ["easy"], "rights_confirmed": rights})
}

pub fn course_ron(id: &str, source: &str) -> String {
    format!(
        r#"(id: "{id}", title: "T", description: "d", units: [(id: "u", title: "U", lessons: [(
            id: "{id}.l1", title: "L", instruction: "i", source: {source}, hands: Both, tags: [], bpm: 90.0)])])"#
    )
}

impl TestApp {
    pub async fn share(&self, kind: &str, id: &Identity, meta: &serde_json::Value, file: &[u8]) -> (StatusCode, serde_json::Value) {
        self.advance(1);
        let (ct, body) = multipart(meta, file);
        let (s, b) = self.raw("POST", &format!("/v1/{kind}"), Some(id), None, Some(&ct), body, [10, 0, 0, 2]).await;
        (s, serde_json::from_slice(&b).unwrap_or(serde_json::Value::Null))
    }

    pub async fn get_json(&self, path: &str) -> (StatusCode, serde_json::Value) {
        let (s, b) = self.call("GET", path, None, vec![]).await;
        (s, serde_json::from_slice(&b).unwrap_or(serde_json::Value::Null))
    }
}
