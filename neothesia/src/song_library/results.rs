use super::database::{DatabaseError, Result, SongRepository};
use super::parser::{MidiFileParser, MidiParser};
use std::path::Path;
use crate::scoring_data::ScoreData;

/// Find the library id for `path`, indexing the file first if it is not yet known.
pub fn resolve_song_id(repo: &dyn SongRepository, path: &Path) -> Result<i64> {
    if let Some(id) = repo.find_song_id_by_path(path)? {
        return Ok(id);
    }
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let metadata = MidiFileParser
        .parse_metadata(&canonical)
        .map_err(|e| DatabaseError::InitializationFailed(e.to_string()))?;
    repo.upsert_song(&metadata, &canonical)
}

/// Persist a finished play-through: high score entry plus play stats.
pub fn record_result(repo: &dyn SongRepository, song_id: i64, score: &ScoreData) -> Result<()> {
    repo.save_high_score(
        song_id,
        score.score,
        score.accuracy,
        score.max_streak,
        score.stars,
        score.perfect_count,
        score.good_count,
        score.okay_count,
        score.missed_notes as u32,
    )?;
    repo.update_stats(song_id, Some(score.accuracy as f32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_library::database::SqliteSongRepository;
    use crate::song_library::models::SongMetadata;

    fn repo_with_song() -> (tempfile::TempDir, SqliteSongRepository, i64) {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("lib.db")).unwrap();
        let metadata = SongMetadata {
            name: "Test".to_string(),
            duration_secs: 10,
            track_count: 1,
            note_count: 10,
            tempo_changes: 1,
            genre: None,
            labels: Vec::new(),
        };
        let id = repo.upsert_song(&metadata, Path::new("/x/test.mid")).unwrap();
        (dir, repo, id)
    }

    fn sample_score() -> ScoreData {
        ScoreData {
            score: 1234,
            accuracy: 87.5,
            stars: 3,
            max_streak: 20,
            ..Default::default()
        }
    }

    #[test]
    fn resolve_song_id_indexes_unknown_file_then_reuses_id() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("lib.db")).unwrap();
        let mid = dir.path().join("t.mid");
        std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../test.mid"), &mid).unwrap();
        let id = resolve_song_id(&repo, &mid).unwrap();
        assert_eq!(resolve_song_id(&repo, &mid).unwrap(), id);
        assert_eq!(repo.song_count().unwrap(), 1);
    }

    #[test]
    fn resolve_song_id_fails_for_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("lib.db")).unwrap();
        assert!(resolve_song_id(&repo, &dir.path().join("none.mid")).is_err());
    }

    #[test]
    fn record_result_saves_high_score() {
        let (_d, repo, id) = repo_with_song();
        record_result(&repo, id, &sample_score()).unwrap();
        let best = repo.get_best_score(id).unwrap().unwrap();
        assert_eq!(best.score, 1234);
        assert_eq!(best.stars, 3);
    }

    #[test]
    fn record_result_updates_play_count() {
        let (_d, repo, id) = repo_with_song();
        record_result(&repo, id, &sample_score()).unwrap();
        record_result(&repo, id, &sample_score()).unwrap();
        assert_eq!(repo.get_song(id).unwrap().unwrap().play_count, 2);
    }
}
