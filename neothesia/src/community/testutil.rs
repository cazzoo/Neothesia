//! In-process community server for tests: a tokio runtime on a background thread.

use community_server::config::Config;
use community_server::{AppState, app};
use std::net::SocketAddr;

pub struct TestServer {
    pub url: String,
    pub dir: tempfile::TempDir,
}

pub fn start_server(edit: impl FnOnce(&mut Config)) -> TestServer {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config { data_dir: dir.path().join("server"), ..Config::default() };
    edit(&mut config);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            tx.send(listener.local_addr().unwrap()).unwrap();
            let state = AppState::open(config).unwrap();
            axum::serve(listener, app(state).into_make_service_with_connect_info::<SocketAddr>())
                .await
                .unwrap();
        });
    });
    let addr = rx.recv().unwrap();
    TestServer { url: format!("http://{addr}"), dir }
}

/// A tiny valid MIDI file with one note.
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

pub fn share_meta(title: &str, rights: bool) -> community_proto::api::ShareMeta {
    community_proto::api::ShareMeta {
        title: title.into(),
        subtitle: "artist".into(),
        difficulty: 2,
        tags: vec!["easy".into()],
        rights_confirmed: rights,
    }
}
