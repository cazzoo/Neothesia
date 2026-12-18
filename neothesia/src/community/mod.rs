#![allow(clippy::result_large_err)] // `ClientError::Api` carries the server error as is
//! Community library, game side: a blocking client run on a worker thread, the key store,
//! and what has been downloaded. The UI thread only talks to [`CommunityState`].

pub mod client;
pub mod download;
pub mod keystore;
pub mod local;
pub mod share;

use client::{Client, ClientError};
use community_proto::api::{
    Account, ItemKind, ItemSummary, ListPage, ListQuery, Report, ServerInfo, ShareMeta,
};
use community_proto::auth::Identity;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// Which operation a [`Response::Failed`] belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Info,
    Account,
    List,
    Download,
    Share,
    Report,
}

pub enum Request {
    /// Use this server address from now on.
    SetServer(String),
    Info,
    /// Look the account of the key on this computer up (if there is a key).
    LoadAccount,
    CreateAccount(String),
    /// Use the identity of this recovery code and look its account up.
    Restore(String),
    DeleteAccount,
    /// Remove the key from this computer.
    Forget,
    List { kind: ItemKind, query: ListQuery },
    Download { kind: ItemKind, id: String, version: u32 },
    Share { item: share::ShareItem, meta: ShareMeta },
    Report(Report),
}

pub enum Response {
    /// The server address was applied.
    Configured,
    Info(ServerInfo),
    /// The account of this computer; the recovery code is set only right after creating it.
    Account { account: Account, recovery_code: Option<String> },
    /// No key, or the key has no account.
    NoAccount,
    AccountRemoved,
    Forgotten,
    Listed { kind: ItemKind, page: ListPage, downloaded: HashMap<String, u32> },
    Downloaded { kind: ItemKind, id: String, version: u32 },
    Shared(ItemSummary),
    Reported,
    Failed { op: Op, error: ClientError },
}

/// Handle to the worker thread.
pub struct CommunityState {
    tx: Sender<Request>,
    rx: Receiver<Response>,
    pending: Arc<AtomicUsize>,
    /// The account of this computer, as last confirmed by the server.
    pub account: Option<Account>,
    pub has_key: bool,
    pub takedown_contact: Option<String>,
}

impl CommunityState {
    /// `base` is the game's config folder (`None`: nothing is stored on disk).
    pub fn new(server: Option<String>, db_path: PathBuf, base: Option<PathBuf>) -> CommunityState {
        let (tx, req_rx) = channel::<Request>();
        let (resp_tx, rx) = channel::<Response>();
        let pending = Arc::new(AtomicUsize::new(0));
        let worker_pending = pending.clone();
        let identity = base.as_ref().and_then(|b| keystore::load_at(&keystore::key_path_in(b)));
        let has_key = identity.is_some();
        let client = Client::new(server.unwrap_or_default(), identity);
        let spawned = std::thread::Builder::new().name("community".into()).spawn(move || {
            let mut worker = Worker { client, db_path, base };
            while let Ok(req) = req_rx.recv() {
                let resp = worker.handle(req);
                worker_pending.fetch_sub(1, Ordering::SeqCst);
                if resp_tx.send(resp).is_err() {
                    break;
                }
            }
        });
        if let Err(e) = spawned {
            log::error!("could not start the community worker: {e}");
        }
        CommunityState { tx, rx, pending, account: None, has_key, takedown_contact: None }
    }

    /// Queue a request; returns immediately.
    pub fn submit(&self, req: Request) {
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.tx.send(req).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Non-blocking: everything the worker has answered since the last call.
    pub fn poll(&mut self) -> Vec<Response> {
        let mut out = Vec::new();
        while let Ok(r) = self.rx.try_recv() {
            match &r {
                Response::Account { account, .. } => {
                    self.account = Some(account.clone());
                    self.has_key = true;
                }
                Response::NoAccount | Response::AccountRemoved => self.account = None,
                Response::Forgotten => {
                    self.account = None;
                    self.has_key = false;
                }
                Response::Info(info) => self.takedown_contact = info.takedown_contact.clone(),
                _ => {}
            }
            out.push(r);
        }
        out
    }

    /// A request is still being worked on.
    pub fn busy(&self) -> bool {
        self.pending.load(Ordering::SeqCst) > 0
    }
}

struct Worker {
    client: Client,
    db_path: PathBuf,
    base: Option<PathBuf>,
}

impl Worker {
    fn handle(&mut self, req: Request) -> Response {
        match req {
            Request::SetServer(url) => {
                let id = self.client.identity().map(keystore::duplicate);
                self.client = Client::new(url, id);
                Response::Configured
            }
            Request::Info => match self.client.info() {
                Ok(i) => Response::Info(i),
                Err(error) => Response::Failed { op: Op::Info, error },
            },
            Request::LoadAccount => self.load_account(None),
            Request::CreateAccount(nick) => self.create_account(&nick),
            Request::Restore(code) => match Identity::from_recovery_code(&code) {
                Ok(id) => {
                    let backup = self.client.identity().map(keystore::duplicate);
                    self.client.set_identity(Some(id));
                    let resp = self.load_account(None);
                    match &resp {
                        Response::Account { .. } => {
                            if let Some(id) = self.client.identity() {
                                self.save_key(id);
                            }
                        }
                        _ => self.client.set_identity(backup),
                    }
                    resp
                }
                Err(message) => Response::Failed {
                    op: Op::Account,
                    error: ClientError::BadResponse(message),
                },
            },
            Request::DeleteAccount => match self.client.delete_account() {
                Ok(()) => {
                    self.forget_key();
                    self.client.set_identity(None);
                    Response::AccountRemoved
                }
                Err(error) => Response::Failed { op: Op::Account, error },
            },
            Request::Forget => {
                self.forget_key();
                self.client.set_identity(None);
                Response::Forgotten
            }
            Request::List { kind, query } => match self.client.list(kind, &query) {
                Ok(page) => {
                    let downloaded = self
                        .db()
                        .map(|c| local::all_versions(&c, kind).into_iter().collect())
                        .unwrap_or_default();
                    Response::Listed { kind, page, downloaded }
                }
                Err(error) => Response::Failed { op: Op::List, error },
            },
            Request::Download { kind, id, version } => match self.download(kind, &id, version) {
                Ok(()) => Response::Downloaded { kind, id, version },
                Err(error) => Response::Failed { op: Op::Download, error },
            },
            Request::Share { item, meta } => match share::run_share(&self.client, item, &meta) {
                Ok(summary) => Response::Shared(summary),
                Err(error) => Response::Failed { op: Op::Share, error },
            },
            Request::Report(r) => match self.client.report(&r) {
                Ok(()) => Response::Reported,
                Err(error) => Response::Failed { op: Op::Report, error },
            },
        }
    }

    fn save_key(&self, id: &Identity) {
        if let Some(b) = &self.base
            && let Err(e) = keystore::save_at(&keystore::key_path_in(b), id)
        {
            log::warn!("could not save the key: {e}");
        }
    }

    fn forget_key(&self) {
        if let Some(b) = &self.base {
            let _ = keystore::forget_at(&keystore::key_path_in(b));
        }
    }

    fn db(&self) -> Option<rusqlite::Connection> {
        rusqlite::Connection::open(&self.db_path).ok()
    }

    fn load_account(&mut self, recovery_code: Option<String>) -> Response {
        if self.client.identity().is_none() {
            return Response::NoAccount;
        }
        match self.client.account_for_key() {
            Ok(account) => Response::Account { account, recovery_code },
            Err(ClientError::Api(e)) if e.code == community_proto::api::ApiErrorCode::NotFound => {
                Response::NoAccount
            }
            Err(error) => Response::Failed { op: Op::Account, error },
        }
    }

    fn create_account(&mut self, nick: &str) -> Response {
        let fresh = self.client.identity().is_none();
        let previous = self.client.identity().map(keystore::duplicate);
        if fresh {
            self.client.set_identity(Some(Identity::generate()));
        }
        match self.client.create_account(nick) {
            Ok(account) => {
                let id = self.client.identity().expect("identity set above");
                self.save_key(id);
                let code = id.recovery_code();
                Response::Account { account, recovery_code: Some(code) }
            }
            Err(error) => {
                if fresh {
                    self.client.set_identity(previous);
                }
                Response::Failed { op: Op::Account, error }
            }
        }
    }

    fn download(&mut self, kind: ItemKind, id: &str, version: u32) -> Result<(), ClientError> {
        let bad = |m: String| ClientError::BadResponse(m);
        let base = self.base.clone().ok_or_else(|| bad("no config directory".into()))?;
        let songs = download::songs_dir_in(&base);
        let bytes = self.client.download(kind, id)?;
        match kind {
            ItemKind::Song => {
                if community_proto::ids::song_id(&bytes) != id {
                    return Err(bad("the server sent a different file than asked for".into()));
                }
                let path = download::install_song_in(&songs, &bytes).map_err(|e| bad(e.to_string()))?;
                self.mark(kind, id, version, &path);
            }
            ItemKind::Course => {
                let text = String::from_utf8(bytes).map_err(|e| bad(e.to_string()))?;
                let (nick, _) = id.split_once('/').ok_or_else(|| bad("bad course id".into()))?;
                for song in download::course_song_ids(&text).map_err(bad)? {
                    if local::song_path_in(&songs, &song).is_some() {
                        continue;
                    }
                    let midi = self.client.download(ItemKind::Song, &song)?;
                    if community_proto::ids::song_id(&midi) != song {
                        return Err(bad("the server sent a different file than asked for".into()));
                    }
                    let path = download::install_song_in(&songs, &midi).map_err(|e| bad(e.to_string()))?;
                    self.mark(ItemKind::Song, &song, 1, &path);
                }
                let path = download::install_course_in(&download::courses_dir_in(&base), nick, &text).map_err(bad)?;
                self.mark(kind, id, version, &path);
            }
        }
        Ok(())
    }

    fn mark(&self, kind: ItemKind, id: &str, version: u32, path: &std::path::Path) {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        if let Some(c) = self.db()
            && let Err(e) = local::mark_downloaded(&c, kind, id, version, name)
        {
            log::warn!("could not record the download: {e}");
        }
    }
}

/// Song folders to scan: the player's own plus the community songs folder (never saved to the
/// player's folder list).
pub fn scan_directories(configured: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut dirs = configured;
    if let Some(d) = download::community_songs_dir()
        && !dirs.contains(&d)
    {
        dirs.push(d);
    }
    dirs
}

#[cfg(test)]
mod testutil;
#[cfg(test)]
mod tests;
