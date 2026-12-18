//! Preset lists read on worker threads (cached by path) and the Freeplay bank walk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

use super::bank::{piano_presets, read_presets, BankEntry, PresetInfo};

pub type PresetResult = Result<Vec<PresetInfo>, String>;

/// Reads preset headers off the UI thread. `get` is `None` until the worker is done.
pub struct PresetCache {
    map: HashMap<PathBuf, Option<PresetResult>>,
    tx: Sender<(PathBuf, PresetResult)>,
    rx: Receiver<(PathBuf, PresetResult)>,
}

impl Default for PresetCache {
    fn default() -> Self {
        Self::new()
    }
}

impl PresetCache {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            map: HashMap::new(),
            tx,
            rx,
        }
    }

    /// Starts reading `path` unless it is cached or already being read.
    pub fn request(&mut self, path: &Path) {
        if self.map.contains_key(path) {
            return;
        }
        self.map.insert(path.to_path_buf(), None);
        let tx = self.tx.clone();
        let path = path.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name("preset-reader".into())
            .spawn(move || {
                let result = read_presets(&path);
                tx.send((path, result)).ok();
            });
        if let Err(e) = spawned {
            log::error!("Could not start the preset reader: {e}");
        }
    }

    /// Forgets a path so the next `request` reads it again.
    pub fn forget(&mut self, path: &Path) {
        self.map.remove(path);
    }

    pub fn poll(&mut self) {
        while let Ok((path, result)) = self.rx.try_recv() {
            if let Some(slot) = self.map.get_mut(&path) {
                *slot = Some(result);
            }
        }
    }

    pub fn get(&self, path: &Path) -> Option<&PresetResult> {
        self.map.get(path).and_then(|r| r.as_ref())
    }
}

/// One (bank, first piano preset) pair per readable bank, in list order.
pub fn freeplay_list(banks: &[BankEntry], cache: &PresetCache) -> Vec<(PathBuf, (u16, u16))> {
    banks
        .iter()
        .filter_map(|b| {
            let Some(Ok(presets)) = cache.get(&b.path) else {
                return None;
            };
            let (shown, _) = piano_presets(presets, false);
            shown.first().map(|p| (b.path.clone(), (p.bank, p.program)))
        })
        .collect()
}

/// Steps through `list` from the bank at `current` (not found: from the start), wrapping.
pub fn walk_banks(
    list: &[(PathBuf, (u16, u16))],
    current: Option<&Path>,
    delta: i32,
) -> Option<(PathBuf, (u16, u16))> {
    if list.is_empty() {
        return None;
    }
    let len = list.len() as i32;
    let idx = match current.and_then(|c| list.iter().position(|(p, _)| p == c)) {
        Some(i) => (i as i32 + delta).rem_euclid(len),
        None if delta < 0 => len - 1,
        None => 0,
    };
    list.get(idx as usize).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<(PathBuf, (u16, u16))> {
        ["a", "b", "c"]
            .iter()
            .map(|n| (PathBuf::from(n), (0, 0)))
            .collect()
    }

    #[test]
    fn freeplay_next_bank_wraps() {
        let l = list();
        assert_eq!(walk_banks(&l, Some(Path::new("a")), 1).unwrap().0, PathBuf::from("b"));
        assert_eq!(walk_banks(&l, Some(Path::new("c")), 1).unwrap().0, PathBuf::from("a"));
        assert_eq!(walk_banks(&l, Some(Path::new("a")), -1).unwrap().0, PathBuf::from("c"));
        assert_eq!(walk_banks(&l, None, 1).unwrap().0, PathBuf::from("a"));
        assert_eq!(walk_banks(&l, Some(Path::new("gone")), -1).unwrap().0, PathBuf::from("c"));
        assert!(walk_banks(&[], None, 1).is_none());
    }

    #[test]
    fn cache_reads_on_a_worker() {
        let sin = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sin_wave.sf2");
        let mut cache = PresetCache::new();
        cache.request(&sin);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while cache.get(&sin).is_none() && std::time::Instant::now() < end {
            cache.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(cache.get(&sin), Some(Ok(p)) if !p.is_empty()));
    }
}
