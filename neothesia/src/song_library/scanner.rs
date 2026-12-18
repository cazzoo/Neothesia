use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Default)]
pub struct ScanSummary {
    pub songs_added: usize,
    pub songs_updated: usize,
    pub songs_skipped: usize,
    pub errors: Vec<String>,
}

pub trait ProgressCallback: Send + Sync {
    fn on_progress(&self, current: usize, total: usize, message: &str);
    fn on_file_scanned(&self, file: &std::path::Path);
}

pub struct SongScanner {
    parser: Arc<dyn crate::song_library::parser::MidiParser>,
}

impl SongScanner {
    pub fn new() -> Self {
        Self {
            parser: Arc::new(crate::song_library::parser::MidiFileParser),
        }
    }

    pub fn scan_directories(&self, directories: &[PathBuf]) -> Vec<PathBuf> {
        let mut midi_files = Vec::new();
        let mut seen = HashSet::new();
        let mut visited_dirs = HashSet::new();

        for dir in directories {
            if let Ok(entries) = std::fs::read_dir(dir) {
                if let Ok(c) = std::fs::canonicalize(dir) {
                    visited_dirs.insert(c);
                }
                for entry in entries.flatten() {
                    self.scan_entry(&entry.path(), &mut midi_files, &mut seen, &mut visited_dirs);
                }
            }
        }

        midi_files
    }

    fn scan_entry(
        &self,
        path: &std::path::Path,
        midi_files: &mut Vec<PathBuf>,
        seen: &mut HashSet<PathBuf>,
        visited_dirs: &mut HashSet<PathBuf>,
    ) {
        if path.is_dir() {
            // Enter each real directory once so symlink cycles terminate.
            let canonical = match std::fs::canonicalize(path) {
                Ok(c) => c,
                Err(_) => return,
            };
            if !visited_dirs.insert(canonical) {
                return;
            }
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    self.scan_entry(&entry.path(), midi_files, seen, visited_dirs);
                }
            }
        } else if path.is_file() {
            if let Some(ext) = path.extension() {
                if ext.eq_ignore_ascii_case("mid") || ext.eq_ignore_ascii_case("midi") {
                    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                    if seen.insert(canonical.clone()) {
                        midi_files.push(canonical);
                    }
                }
            }
        }
    }

    pub fn index_directories(
        &self,
        directories: &[PathBuf],
        repository: &dyn crate::song_library::database::SongRepository,
        progress: Option<&dyn ProgressCallback>,
    ) -> ScanSummary {
        let files = self.scan_directories(directories);
        let total = files.len();
        let mut summary = ScanSummary::default();

        for (idx, path) in files.iter().enumerate() {
            if let Some(prog) = progress {
                prog.on_file_scanned(path);
                prog.on_progress(idx + 1, total, &path.display().to_string());
            }

            match self.parser.parse_metadata(path) {
                Ok(metadata) => {
                    match repository.upsert_song(&metadata, path) {
                        Ok(_) => summary.songs_added += 1,
                        Err(e) => summary.errors.push(format!("{}: {}", path.display(), e)),
                    }
                }
                Err(e) => {
                    summary.errors.push(format!("{}: {}", path.display(), e));
                    summary.songs_skipped += 1;
                }
            }
        }

        summary
    }
}

impl Default for SongScanner {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::song_library::database::{SongRepository, SqliteSongRepository};

    const TEST_MID: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../test.mid");

    fn repo() -> (tempfile::TempDir, SqliteSongRepository) {
        let dir = tempfile::tempdir().unwrap();
        let repo = SqliteSongRepository::new(dir.path().join("lib.db")).unwrap();
        (dir, repo)
    }

    fn song_dir_with_valid() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::copy(TEST_MID, d.path().join("a.mid")).unwrap();
        d
    }

    #[test]
    fn index_adds_midi_files() {
        let (_db, repo) = repo();
        let d = song_dir_with_valid();
        let s = SongScanner::new().index_directories(&[d.path().to_path_buf()], &repo, None);
        assert_eq!(s.songs_added, 1);
        assert_eq!(repo.song_count().unwrap(), 1);
    }

    #[test]
    fn rescan_does_not_duplicate() {
        let (_db, repo) = repo();
        let d = song_dir_with_valid();
        let dirs = [d.path().to_path_buf()];
        SongScanner::new().index_directories(&dirs, &repo, None);
        SongScanner::new().index_directories(&dirs, &repo, None);
        assert_eq!(repo.song_count().unwrap(), 1);
    }

    #[test]
    fn corrupt_midi_is_skipped() {
        let (_db, repo) = repo();
        let d = song_dir_with_valid();
        std::fs::write(d.path().join("bad.mid"), b"not midi").unwrap();
        let s = SongScanner::new().index_directories(&[d.path().to_path_buf()], &repo, None);
        assert_eq!(s.songs_skipped, 1);
        assert_eq!(repo.song_count().unwrap(), 1);
    }

    #[test]
    fn missing_dir_is_ignored() {
        let (_db, repo) = repo();
        let d = song_dir_with_valid();
        let dirs = [
            d.path().join("does_not_exist"),
            d.path().to_path_buf(),
        ];
        SongScanner::new().index_directories(&dirs, &repo, None);
        assert_eq!(repo.song_count().unwrap(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_cycle_terminates() {
        let (_db, repo) = repo();
        let d = song_dir_with_valid();
        std::os::unix::fs::symlink(d.path(), d.path().join("loop")).unwrap();
        SongScanner::new().index_directories(&[d.path().to_path_buf()], &repo, None);
        assert_eq!(repo.song_count().unwrap(), 1);
    }
}
