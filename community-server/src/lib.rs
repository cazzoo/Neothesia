//! Community library server: accounts, signed requests, songs and courses.

pub mod admin;
pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod limits;
pub mod routes;
pub mod validate;

use axum::Router;
use config::Config;
use error::ApiResult;
use limits::{Limiter, ReplayCache};
use rusqlite::Connection;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone)]
pub struct AppState {
    db: Arc<Mutex<Connection>>,
    pub config: Arc<Config>,
    /// Unix seconds; injectable so tests control the clock.
    pub now: Arc<dyn Fn() -> i64 + Send + Sync>,
    replay: Arc<Mutex<ReplayCache>>,
    limiter: Arc<Mutex<Limiter>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn system_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl AppState {
    /// Open (creating if needed) the data dir and database.
    pub fn open(config: Config) -> Result<AppState, String> {
        AppState::with_clock(config, Arc::new(system_now))
    }

    pub fn with_clock(
        config: Config,
        now: Arc<dyn Fn() -> i64 + Send + Sync>,
    ) -> Result<AppState, String> {
        std::fs::create_dir_all(config.files_dir()).map_err(|e| e.to_string())?;
        let conn = db::open(&config.db_path()).map_err(|e| e.to_string())?;
        Ok(AppState {
            db: Arc::new(Mutex::new(conn)),
            config: Arc::new(config),
            now,
            replay: Default::default(),
            limiter: Default::default(),
        })
    }

    pub fn now(&self) -> i64 {
        (self.now)()
    }

    /// Run `f` with the database locked. The closure is synchronous, so the lock can never be
    /// held across an `.await`.
    pub fn with_db<T>(&self, f: impl FnOnce(&Connection) -> ApiResult<T>) -> ApiResult<T> {
        f(&lock(&self.db))
    }

    pub(crate) fn limiter(&self) -> MutexGuard<'_, Limiter> {
        lock(&self.limiter)
    }

    pub(crate) fn replay(&self) -> MutexGuard<'_, ReplayCache> {
        lock(&self.replay)
    }

    pub fn file_path(&self, sha: &str) -> std::path::PathBuf {
        self.config.files_dir().join(sha)
    }
}

pub fn app(state: AppState) -> Router {
    routes::router().with_state(state)
}

pub async fn serve(config: Config) -> Result<(), String> {
    let bind: SocketAddr = config.bind;
    let state = AppState::open(config)?;
    let listener = tokio::net::TcpListener::bind(bind).await.map_err(|e| e.to_string())?;
    log::info!("community server listening on {bind}");
    axum::serve(listener, app(state).into_make_service_with_connect_info::<SocketAddr>())
        .await
        .map_err(|e| e.to_string())
}

