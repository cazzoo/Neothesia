use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use super::database::{SongRepository, SqliteSongRepository};

/// Indexes song folders on a worker thread so startup is not blocked.
pub struct BackgroundScan {
    rx: Receiver<Result<usize, String>>,
    done: bool,
}

impl BackgroundScan {
    pub fn start(db_path: PathBuf, dirs: Vec<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("song-library-scan".into())
            .spawn({
                let tx = tx.clone();
                move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let repo = SqliteSongRepository::new(db_path).map_err(|e| e.to_string())?;
                        repo.scan_directories(&dirs).map_err(|e| e.to_string())?;
                        repo.song_count().map_err(|e| e.to_string())
                    }))
                    .unwrap_or_else(|_| Err("song scan panicked".to_string()));
                    let _ = tx.send(result);
                }
            });
        if let Err(e) = spawned {
            let _ = tx.send(Err(format!("could not start scan thread: {e}")));
        }
        Self { rx, done: false }
    }

    /// Non-blocking. Returns `Some` once, when the scan has finished.
    /// `Ok(n)` is the total number of songs in the library.
    pub fn poll(&mut self) -> Option<Result<usize, String>> {
        if self.done {
            return None;
        }
        match self.rx.try_recv() {
            Ok(r) => {
                self.done = true;
                Some(r)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.done = true;
                Some(Err("scan thread ended unexpectedly".to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_scan_reports_count() {
        let db = tempfile::tempdir().unwrap();
        let songs = tempfile::tempdir().unwrap();
        std::fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/../test.mid"),
            songs.path().join("a.mid"),
        )
        .unwrap();
        let mut scan = BackgroundScan::start(
            db.path().join("lib.db"),
            vec![songs.path().to_path_buf()],
        );
        for _ in 0..500 {
            if let Some(r) = scan.poll() {
                assert_eq!(r, Ok(1));
                assert!(scan.poll().is_none());
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("scan did not finish");
    }
}
