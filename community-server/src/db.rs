//! SQLite schema (v1) and small shared queries.

use rusqlite::{Connection, OptionalExtension, params};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS accounts(
    public_key TEXT PRIMARY KEY,
    nickname TEXT NOT NULL UNIQUE COLLATE NOCASE,
    created_at INTEGER NOT NULL,
    deleted_at INTEGER,
    banned INTEGER NOT NULL DEFAULT 0,
    upload_blocked INTEGER NOT NULL DEFAULT 0
);
-- hidden = moderator hide (reversible); owner_deleted = the uploader removed it.
CREATE TABLE IF NOT EXISTS items(
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    title TEXT NOT NULL,
    subtitle TEXT NOT NULL,
    difficulty INTEGER NOT NULL,
    tags_json TEXT NOT NULL,
    uploader_key TEXT NOT NULL,
    file_sha TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 1,
    downloads INTEGER NOT NULL DEFAULT 0,
    uploaded_at INTEGER NOT NULL,
    rights_confirmed_at INTEGER NOT NULL,
    hidden INTEGER NOT NULL DEFAULT 0,
    owner_deleted INTEGER NOT NULL DEFAULT 0,
    taken_down_at INTEGER,
    takedown_reason TEXT,
    takedown_note TEXT,
    PRIMARY KEY(kind, id)
);
CREATE INDEX IF NOT EXISTS items_sha ON items(file_sha);
CREATE TABLE IF NOT EXISTS course_songs(
    course_id TEXT NOT NULL,
    song_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS reports(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    item_id TEXT NOT NULL,
    reason TEXT NOT NULL,
    note TEXT NOT NULL,
    reporter_key TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    closed_at INTEGER
);
CREATE TABLE IF NOT EXISTS download_marks(
    kind TEXT NOT NULL,
    item_id TEXT NOT NULL,
    who TEXT NOT NULL,
    day INTEGER NOT NULL,
    PRIMARY KEY(kind, item_id, who, day)
);
CREATE TABLE IF NOT EXISTS struck(
    file_sha TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    taken_down_at INTEGER NOT NULL
);
";

pub fn open(path: &std::path::Path) -> rusqlite::Result<Connection> {
    let c = Connection::open(path)?;
    init(&c)?;
    Ok(c)
}

/// Idempotent schema creation.
pub fn init(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(SCHEMA)?;
    // Databases from before `owner_deleted` existed; the error is "duplicate column" on new ones.
    let _ = c.execute("ALTER TABLE items ADD COLUMN owner_deleted INTEGER NOT NULL DEFAULT 0", []);
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AccountRow {
    pub public_key: String,
    pub nickname: String,
    pub deleted_at: Option<i64>,
    pub banned: bool,
    pub upload_blocked: bool,
}

fn account_row(r: &rusqlite::Row) -> rusqlite::Result<AccountRow> {
    Ok(AccountRow {
        public_key: r.get(0)?,
        nickname: r.get(1)?,
        deleted_at: r.get(2)?,
        banned: r.get::<_, i64>(3)? != 0,
        upload_blocked: r.get::<_, i64>(4)? != 0,
    })
}

const ACCOUNT_COLS: &str = "public_key, nickname, deleted_at, banned, upload_blocked";

pub fn account_by_key(c: &Connection, key: &str) -> rusqlite::Result<Option<AccountRow>> {
    c.query_row(
        &format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE public_key = ?1"),
        params![key],
        account_row,
    )
    .optional()
}

pub fn account_by_nickname(c: &Connection, nick: &str) -> rusqlite::Result<Option<AccountRow>> {
    c.query_row(
        &format!("SELECT {ACCOUNT_COLS} FROM accounts WHERE nickname = ?1"),
        params![nick],
        account_row,
    )
    .optional()
}
