//! Background bank loader: parses sound banks on a worker thread so the UI and
//! the audio thread never wait on file I/O.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use super::bank::read_presets;

/// A parsed font plus the presets it holds (for channel routing).
pub struct BankPayload {
    pub font: oxisynth::SoundFont,
    pub presets: Arc<HashSet<(u16, u16)>>,
}

/// One parsed font per synth connection (a font cannot be cloned).
pub struct LoadedBank {
    pub path: PathBuf,
    pub song: BankPayload,
    pub keyboard: BankPayload,
}

fn parse(path: &Path) -> Result<oxisynth::SoundFont, String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    // A corrupt file must never take the worker down.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        oxisynth::SoundFont::load(&mut file)
    }))
    .map_err(|_| "corrupt sound bank".to_string())?
    .map_err(|e| e.to_string())
}

/// Parses `path` twice: once for each synth connection.
pub fn load_bank(path: &Path) -> Result<LoadedBank, String> {
    let presets: Arc<HashSet<(u16, u16)>> = Arc::new(
        read_presets(path)?
            .into_iter()
            .map(|p| (p.bank, p.program))
            .collect(),
    );
    let song = BankPayload {
        font: parse(path)?,
        presets: presets.clone(),
    };
    let keyboard = BankPayload {
        font: parse(path)?,
        presets,
    };
    Ok(LoadedBank {
        path: path.to_path_buf(),
        song,
        keyboard,
    })
}

type Done = (u64, PathBuf, Result<LoadedBank, String>);

pub struct BankLoader {
    latest: Arc<AtomicU64>,
    tx: Sender<(u64, PathBuf)>,
    rx: Receiver<Done>,
}

impl Default for BankLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl BankLoader {
    pub fn new() -> Self {
        let latest = Arc::new(AtomicU64::new(0));
        let (tx, req_rx) = channel::<(u64, PathBuf)>();
        let (done_tx, rx) = channel::<Done>();
        let worker_latest = latest.clone();
        let spawned = std::thread::Builder::new()
            .name("bank-loader".into())
            .spawn(move || {
                while let Ok(mut req) = req_rx.recv() {
                    // Skip to the newest request already queued.
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    let (seq, path) = req;
                    if seq != worker_latest.load(Ordering::SeqCst) {
                        continue;
                    }
                    let result = load_bank(&path);
                    if done_tx.send((seq, path, result)).is_err() {
                        break;
                    }
                }
            });
        if let Err(e) = spawned {
            log::error!("Could not start the bank loader: {e}");
        }
        Self { latest, tx, rx }
    }

    /// Newest request wins; results of older requests are discarded.
    pub fn request(&mut self, path: PathBuf) {
        let seq = self.latest.fetch_add(1, Ordering::SeqCst) + 1;
        self.tx.send((seq, path)).ok();
    }

    /// Drops whatever is loading (its result will never be delivered).
    pub fn cancel(&mut self) {
        self.latest.fetch_add(1, Ordering::SeqCst);
    }

    pub fn poll(&mut self) -> Option<(PathBuf, Result<LoadedBank, String>)> {
        while let Ok((seq, path, result)) = self.rx.try_recv() {
            if seq == self.latest.load(Ordering::SeqCst) {
                return Some((path, result));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn sin_wave() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sin_wave.sf2")
    }

    fn wait(loader: &mut BankLoader) -> Option<(PathBuf, Result<LoadedBank, String>)> {
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            if let Some(r) = loader.poll() {
                return Some(r);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        None
    }

    #[test]
    fn loader_sin_wave_ok() {
        let mut l = BankLoader::new();
        l.request(sin_wave());
        let (path, res) = wait(&mut l).expect("result");
        assert_eq!(path, sin_wave());
        let bank = res.ok().expect("loads");
        assert!(!bank.song.presets.is_empty());
    }

    #[test]
    fn loader_garbage_is_err() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.sf2");
        std::fs::write(&bad, b"this is not a sound bank").unwrap();
        let mut l = BankLoader::new();
        l.request(bad.clone());
        let (path, res) = wait(&mut l).expect("result");
        assert_eq!(path, bad);
        assert!(res.is_err());
    }

    #[test]
    fn loader_newest_request_wins() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.sf2");
        std::fs::write(&a, b"garbage").unwrap();
        let b = sin_wave();
        let mut l = BankLoader::new();
        l.request(a);
        l.request(b.clone());
        let (path, res) = wait(&mut l).expect("result");
        assert_eq!(path, b);
        assert!(res.is_ok());
        std::thread::sleep(Duration::from_millis(100));
        assert!(l.poll().is_none(), "older request must not be delivered");
    }
}
