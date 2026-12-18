//! What the player has downloaded from the community, kept in the song-library database.

use super::download::community_songs_dir;
use community_proto::api::ItemKind;
use rusqlite::{Connection, OptionalExtension, params};
use std::path::{Path, PathBuf};

/// Created by the schema migration and for fresh databases.
pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS community_items (
    kind TEXT NOT NULL,
    server_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    file_name TEXT NOT NULL,
    PRIMARY KEY (kind, server_id)
);";

fn kind_str(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::Song => "song",
        ItemKind::Course => "course",
    }
}

pub fn mark_downloaded(
    c: &Connection,
    kind: ItemKind,
    server_id: &str,
    version: u32,
    file_name: &str,
) -> rusqlite::Result<()> {
    c.execute(
        "INSERT INTO community_items(kind, server_id, version, file_name) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(kind, server_id) DO UPDATE SET version = ?3, file_name = ?4",
        params![kind_str(kind), server_id, version, file_name],
    )?;
    Ok(())
}

/// Version downloaded last, if the item was ever downloaded.
#[allow(dead_code)] // the list reads all versions at once; kept for single lookups and tests
pub fn version_of(c: &Connection, kind: ItemKind, server_id: &str) -> Option<u32> {
    c.query_row(
        "SELECT version FROM community_items WHERE kind = ?1 AND server_id = ?2",
        params![kind_str(kind), server_id],
        |r| r.get::<_, i64>(0),
    )
    .optional()
    .ok()
    .flatten()
    .map(|v| v as u32)
}

/// Every downloaded item with its version, for marking rows in the list.
pub fn all_versions(c: &Connection, kind: ItemKind) -> Vec<(String, u32)> {
    let Ok(mut stmt) = c.prepare("SELECT server_id, version FROM community_items WHERE kind = ?1")
    else {
        return Vec::new();
    };
    stmt.query_map(params![kind_str(kind)], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u32)))
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// True for a song file that lives in the community songs folder.
pub fn is_community_file(path: &Path) -> bool {
    community_songs_dir().is_some_and(|d| path.starts_with(d))
}

/// Local file of a downloaded community song (`None` when it is not on disk).
pub fn song_path(id: &str) -> Option<PathBuf> {
    song_path_in(&community_songs_dir()?, id)
}

pub fn song_path_in(dir: &Path, id: &str) -> Option<PathBuf> {
    if id.len() != 64 || !id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    let p = dir.join(format!("{id}.mid"));
    p.is_file().then_some(p)
}

/// Local ids of a course downloaded from the community start with this.
pub const LOCAL_ID_PREFIX: &str = "community.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mark_and_read_versions() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(SCHEMA).unwrap();
        assert_eq!(version_of(&c, ItemKind::Course, "bob/x"), None);
        mark_downloaded(&c, ItemKind::Course, "bob/x", 1, "bob__x.ron").unwrap();
        mark_downloaded(&c, ItemKind::Course, "bob/x", 2, "bob__x.ron").unwrap();
        assert_eq!(version_of(&c, ItemKind::Course, "bob/x"), Some(2));
        assert_eq!(version_of(&c, ItemKind::Song, "bob/x"), None);
        assert_eq!(all_versions(&c, ItemKind::Course), vec![("bob/x".to_string(), 2)]);
    }

    #[test]
    fn song_path_rejects_non_hex_ids() {
        assert!(song_path("../../etc/passwd").is_none());
        assert!(song_path(&"A".repeat(64)).is_none());
    }
}
