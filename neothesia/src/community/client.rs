//! Blocking HTTP client for the community server. Always called from the worker thread.

use community_proto::api::{
    Account, ApiError, ApiErrorCode, CreateAccount, ItemKind, ItemSummary, ListPage, ListQuery,
    Report, ServerInfo, ShareMeta, Sort,
};
use community_proto::auth::Identity;
use serde::de::DeserializeOwned;
use std::sync::atomic::Ordering;
use std::time::Duration;

pub const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_DOWNLOAD: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum ClientError {
    /// No answer from the server (refused, DNS, timeout).
    Unreachable,
    Api(ApiError),
    BadResponse(String),
}

pub type ClientResult<T> = Result<T, ClientError>;

pub struct Client {
    base: String,
    identity: Option<Identity>,
    agent: ureq::Agent,
    /// Last signing time: two identical requests must never share a signature (replay check).
    last_time: std::sync::atomic::AtomicI64,
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn kind_path(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Song => "songs",
        ItemKind::Course => "courses",
    }
}

/// Percent-encode everything but unreserved characters.
fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Build the multipart body of an upload: a JSON `meta` part and the `file` part.
pub fn multipart(file: &[u8], meta: &ShareMeta) -> (String, Vec<u8>) {
    let boundary = format!("sonic{}", community_proto::ids::song_id(file));
    let meta_json = serde_json::to_vec(meta).expect("meta serialises");
    let mut body = Vec::with_capacity(file.len() + meta_json.len() + 256);
    body.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"meta\"\r\n\
             Content-Type: application/json\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(&meta_json);
    body.extend_from_slice(
        format!(
            "\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"file\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

impl Client {
    pub fn new(base: String, identity: Option<Identity>) -> Client {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        Client { base: base.trim().trim_end_matches('/').to_string(), identity, agent, last_time: 0.into() }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn identity(&self) -> Option<&Identity> {
        self.identity.as_ref()
    }

    pub fn set_identity(&mut self, id: Option<Identity>) {
        self.identity = id;
    }

    /// Send a request (signed when `sign` is set) and return its successful body.
    fn send(
        &self,
        method: &str,
        path: &str,
        sign: bool,
        content_type: Option<&str>,
        body: &[u8],
    ) -> ClientResult<Vec<u8>> {
        let (route, _) = path.split_once('?').unwrap_or((path, ""));
        let url = format!("{}{}", self.base, path);
        let mut headers: Vec<(&str, String)> = Vec::new();
        if sign {
            let id = self.identity.as_ref().ok_or_else(|| {
                ClientError::Api(ApiError {
                    code: ApiErrorCode::NotFound,
                    message: "no account on this computer".into(),
                    existing: None,
                })
            })?;
            let t = now().max(self.last_time.load(Ordering::SeqCst) + 1);
            self.last_time.store(t, Ordering::SeqCst);
            let h = id.sign_request(method, route, t, body);
            headers.push(("X-Key", h.key));
            headers.push(("X-Time", h.time.to_string()));
            headers.push(("X-Sig", h.sig));
        }
        let result = match method {
            "GET" | "DELETE" => {
                let mut r = if method == "GET" { self.agent.get(&url) } else { self.agent.delete(&url) };
                for (k, v) in &headers {
                    r = r.header(*k, v);
                }
                r.call()
            }
            _ => {
                let mut r = self.agent.post(&url);
                for (k, v) in &headers {
                    r = r.header(*k, v);
                }
                if let Some(ct) = content_type {
                    r = r.header("Content-Type", ct);
                }
                r.send(body)
            }
        };
        let mut resp = match result {
            Ok(r) => r,
            Err(ureq::Error::BadUri(e)) => return Err(ClientError::BadResponse(e)),
            Err(_) => return Err(ClientError::Unreachable),
        };
        let status = resp.status().as_u16();
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(MAX_DOWNLOAD)
            .read_to_vec()
            .map_err(|_| ClientError::Unreachable)?;
        if (200..300).contains(&status) {
            return Ok(bytes);
        }
        match serde_json::from_slice::<ApiError>(&bytes) {
            Ok(e) => Err(ClientError::Api(e)),
            Err(_) => Err(ClientError::BadResponse(format!("server answered HTTP {status}"))),
        }
    }

    fn json<T: DeserializeOwned>(bytes: &[u8]) -> ClientResult<T> {
        serde_json::from_slice(bytes).map_err(|e| ClientError::BadResponse(e.to_string()))
    }

    pub fn info(&self) -> ClientResult<ServerInfo> {
        Self::json(&self.send("GET", "/v1/info", false, None, b"")?)
    }

    pub fn create_account(&self, nick: &str) -> ClientResult<Account> {
        let body = serde_json::to_vec(&CreateAccount { nickname: nick.to_string() })
            .expect("serialises");
        Self::json(&self.send("POST", "/v1/accounts", true, Some("application/json"), &body)?)
    }

    /// The account registered for this identity's key.
    pub fn account_for_key(&self) -> ClientResult<Account> {
        let key = self
            .identity
            .as_ref()
            .map(|i| i.public_hex())
            .ok_or(ClientError::BadResponse("no key".into()))?;
        Self::json(&self.send("GET", &format!("/v1/accounts/by-key/{key}"), false, None, b"")?)
    }

    pub fn delete_account(&self) -> ClientResult<()> {
        self.send("DELETE", "/v1/accounts/me", true, None, b"").map(|_| ())
    }

    pub fn list(&self, kind: ItemKind, q: &ListQuery) -> ClientResult<ListPage> {
        let sort = match q.sort {
            Sort::New => "new",
            Sort::Popular => "popular",
        };
        let mut path = format!("/v1/{}?sort={sort}&page={}", kind_path(kind), q.page);
        if let Some(text) = q.q.as_deref().filter(|t| !t.trim().is_empty()) {
            path.push_str(&format!("&q={}", enc(text.trim())));
        }
        Self::json(&self.send("GET", &path, false, None, b"")?)
    }

    pub fn download(&self, kind: ItemKind, id: &str) -> ClientResult<Vec<u8>> {
        let id = match kind {
            ItemKind::Song => enc(id),
            // `<nick>/<course id>`: the slash separates two path segments.
            ItemKind::Course => id.split('/').map(enc).collect::<Vec<_>>().join("/"),
        };
        self.send("GET", &format!("/v1/{}/{id}/file", kind_path(kind)), false, None, b"")
    }

    pub fn share(&self, kind: ItemKind, file: Vec<u8>, meta: &ShareMeta) -> ClientResult<ItemSummary> {
        let (ct, body) = multipart(&file, meta);
        let path = format!("/v1/{}", kind_path(kind));
        Self::json(&self.send("POST", &path, true, Some(&ct), &body)?)
    }

    pub fn report(&self, report: &Report) -> ClientResult<()> {
        let body = serde_json::to_vec(report).expect("serialises");
        self.send("POST", "/v1/reports", true, Some("application/json"), &body).map(|_| ())
    }
}
