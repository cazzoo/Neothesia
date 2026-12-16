//! Bank catalogue: discovery of sound banks, header-only preset listing,
//! piano preset filtering, and import/remove of user banks.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankSource {
    Bundled,
    Imported,
    Folder,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BankFormat {
    Sf2,
    Sf3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetInfo {
    pub name: String,
    pub bank: u16,
    pub program: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BankEntry {
    pub path: PathBuf,
    /// File stem.
    pub name: String,
    pub source: BankSource,
    pub format: BankFormat,
}

fn format_of(path: &Path) -> Option<BankFormat> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "sf2" => Some(BankFormat::Sf2),
        "sf3" => Some(BankFormat::Sf3),
        _ => None,
    }
}

fn entry_for(path: &Path, source: BankSource) -> Option<BankEntry> {
    let format = format_of(path)?;
    Some(BankEntry {
        path: path.to_path_buf(),
        name: path.file_stem()?.to_string_lossy().into_owned(),
        source,
        format,
    })
}

fn scan_dir(dir: &Path, source: BankSource) -> Vec<BankEntry> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|p| entry_for(p, source))
        .collect()
}

/// Bundled bank first, then imported, then folders; de-duplicated by canonical path.
pub fn list_banks(
    bundled: Option<&Path>,
    imported_dir: &Path,
    folders: &[PathBuf],
) -> Vec<BankEntry> {
    let mut all = Vec::new();
    if let Some(b) = bundled {
        all.extend(entry_for(b, BankSource::Bundled));
        // The bundled font's own folder is also searched.
        if let Some(parent) = b.parent() {
            all.extend(scan_dir(parent, BankSource::Bundled));
        }
    }
    all.extend(scan_dir(imported_dir, BankSource::Imported));
    for f in folders {
        all.extend(scan_dir(f, BankSource::Folder));
    }

    let mut seen = std::collections::HashSet::new();
    all.retain(|e| {
        let key = std::fs::canonicalize(&e.path).unwrap_or_else(|_| e.path.clone());
        seen.insert(key)
    });
    all
}

fn io_err(e: std::io::Error) -> String {
    e.to_string()
}

/// Reads only the `pdta/phdr` chunk of a RIFF `sfbk` file.
pub fn read_presets(path: &Path) -> Result<Vec<PresetInfo>, String> {
    let mut f = File::open(path).map_err(io_err)?;
    let file_len = f.metadata().map_err(io_err)?.len();

    let mut head = [0u8; 12];
    f.read_exact(&mut head)
        .map_err(|_| "not a soundfont".to_string())?;
    if &head[0..4] != b"RIFF" || &head[8..12] != b"sfbk" {
        return Err("not a soundfont".into());
    }

    let mut pos = 12u64;
    while pos + 8 <= file_len {
        f.seek(SeekFrom::Start(pos)).map_err(io_err)?;
        let mut ch = [0u8; 12];
        let mut hdr = [0u8; 8];
        f.read_exact(&mut hdr).map_err(io_err)?;
        let size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        let next = pos + 8 + size + (size & 1);
        if &hdr[0..4] == b"LIST" && size >= 4 {
            f.read_exact(&mut ch[0..4]).map_err(io_err)?;
            if &ch[0..4] == b"pdta" {
                // A corrupt size must not reach past the file (it bounds later allocations).
                return read_pdta(&mut f, pos + 12, (pos + 8 + size).min(file_len));
            }
        }
        pos = next;
    }
    Err("no preset headers found".into())
}

fn read_pdta(f: &mut File, mut pos: u64, end: u64) -> Result<Vec<PresetInfo>, String> {
    while pos + 8 <= end {
        f.seek(SeekFrom::Start(pos)).map_err(io_err)?;
        let mut hdr = [0u8; 8];
        f.read_exact(&mut hdr).map_err(io_err)?;
        let size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
        if &hdr[0..4] == b"phdr" {
            if pos + 8 + size > end || !size.is_multiple_of(38) {
                return Err("corrupt preset header".into());
            }
            let mut buf = vec![0u8; size as usize];
            f.read_exact(&mut buf).map_err(io_err)?;
            let mut out = Vec::new();
            let count = buf.len() / 38;
            // The final record is the terminal "EOP" sentinel.
            for rec in buf.chunks_exact(38).take(count.saturating_sub(1)) {
                let name_end = rec[..20].iter().position(|&b| b == 0).unwrap_or(20);
                let name = String::from_utf8_lossy(&rec[..name_end]).trim().to_string();
                out.push(PresetInfo {
                    name,
                    program: u16::from_le_bytes([rec[20], rec[21]]),
                    bank: u16::from_le_bytes([rec[22], rec[23]]),
                });
            }
            return Ok(out);
        }
        pos += 8 + size + (size & 1);
    }
    Err("no preset headers found".into())
}

fn is_piano_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    ["piano", "pno", "grand", "rhodes", "keys"]
        .iter()
        .any(|k| n.contains(k))
}

/// GM programs 0-7 in bank 0, plus presets named like a piano, sorted by
/// (bank, program). With `show_all`, or when nothing matches, returns every
/// preset. The bool reports whether any piano preset was found.
pub fn piano_presets(all: &[PresetInfo], show_all: bool) -> (Vec<PresetInfo>, bool) {
    let mut piano: Vec<PresetInfo> = all
        .iter()
        .filter(|p| (p.bank == 0 && p.program <= 7) || is_piano_name(&p.name))
        .cloned()
        .collect();
    piano.sort_by_key(|p| (p.bank, p.program));
    let found = !piano.is_empty();
    if show_all || !found {
        let mut every = all.to_vec();
        every.sort_by_key(|p| (p.bank, p.program));
        return (every, found);
    }
    (piano, found)
}

pub fn imported_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("neothesia")
        .join("banks")
}

/// Copies `src` into `dir`; on a name clash saves as `name (2).ext`, `(3)`...
pub fn import_bank(src: &Path, dir: &Path) -> Result<PathBuf, String> {
    format_of(src).ok_or_else(|| "not an .sf2/.sf3 file".to_string())?;
    std::fs::create_dir_all(dir).map_err(io_err)?;
    let stem = src
        .file_stem()
        .ok_or("invalid file name")?
        .to_string_lossy()
        .into_owned();
    let ext = src
        .extension()
        .ok_or("invalid file name")?
        .to_string_lossy()
        .into_owned();

    let mut dest = dir.join(format!("{stem}.{ext}"));
    let mut n = 2;
    while dest.exists() {
        dest = dir.join(format!("{stem} ({n}).{ext}"));
        n += 1;
    }
    std::fs::copy(src, &dest).map_err(io_err)?;
    Ok(dest)
}

/// Deletes an imported bank. Refuses anything that is not `Imported`.
pub fn remove_bank(entry: &BankEntry) -> Result<(), String> {
    if entry.source != BankSource::Imported {
        return Err("only imported banks can be removed".into());
    }
    std::fs::remove_file(&entry.path).map_err(io_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sin_wave() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../sin_wave.sf2")
    }

    fn p(bank: u16, program: u16, name: &str) -> PresetInfo {
        PresetInfo { name: name.into(), bank, program }
    }

    #[test]
    fn corrupt_chunk_sizes_are_capped_at_file_length() {
        let mut data = Vec::new();
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(b"sfbk");
        data.extend_from_slice(b"LIST");
        data.extend_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        data.extend_from_slice(b"pdta");
        data.extend_from_slice(b"phdr");
        data.extend_from_slice(&(38u32 * 100_000_000).to_le_bytes());
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("bad.sf2");
        std::fs::write(&f, data).unwrap();
        assert_eq!(read_presets(&f).unwrap_err(), "corrupt preset header");
    }

    #[test]
    fn list_orders_sources_and_filters_ext() {
        let bundled_dir = tempfile::tempdir().unwrap();
        let imported = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let b = bundled_dir.path().join("default.sf2");
        std::fs::copy(sin_wave(), &b).unwrap();
        std::fs::copy(sin_wave(), imported.path().join("imp.sf2")).unwrap();
        std::fs::copy(sin_wave(), folder.path().join("UP.SF2")).unwrap();
        std::fs::write(folder.path().join("notes.txt"), b"x").unwrap();

        let list = list_banks(Some(&b), imported.path(), &[folder.path().to_path_buf()]);
        let sources: Vec<_> = list.iter().map(|e| e.source).collect();
        assert_eq!(
            sources,
            vec![BankSource::Bundled, BankSource::Imported, BankSource::Folder]
        );
        assert_eq!(list[2].name, "UP");
        assert_eq!(list[2].format, BankFormat::Sf2);
    }

    #[test]
    fn list_dedups_same_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::copy(sin_wave(), d.path().join("a.sf2")).unwrap();
        let list = list_banks(
            None,
            d.path(),
            &[d.path().to_path_buf(), d.path().to_path_buf()],
        );
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].source, BankSource::Imported);
    }

    #[test]
    fn read_presets_sin_wave() {
        let presets = read_presets(&sin_wave()).unwrap();
        assert!(!presets.is_empty());
        assert!(presets.iter().all(|p| !p.name.is_empty()));
    }

    #[test]
    fn read_presets_garbage_is_err() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("bad.sf2");
        let bytes: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        std::fs::write(&f, bytes).unwrap();
        assert!(read_presets(&f).is_err());
        assert!(read_presets(&d.path().join("missing.sf2")).is_err());
    }

    #[test]
    fn piano_filter_gm_and_names() {
        let all = vec![p(0, 0, "Grand"), p(0, 40, "Violin"), p(0, 4, "EP"), p(8, 0, "Pno Bright")];
        let (list, found) = piano_presets(&all, false);
        let keys: Vec<_> = list.iter().map(|x| (x.bank, x.program)).collect();
        assert_eq!(keys, vec![(0, 0), (0, 4), (8, 0)]);
        assert!(found);
    }

    #[test]
    fn no_piano_returns_all() {
        let all = vec![p(0, 40, "Violin")];
        let (list, found) = piano_presets(&all, false);
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].bank, list[0].program), (0, 40));
        assert!(!found);
    }

    #[test]
    fn import_renames_on_clash() {
        let d = tempfile::tempdir().unwrap();
        let first = import_bank(&sin_wave(), d.path()).unwrap();
        std::fs::write(&first, b"original").unwrap();
        let second = import_bank(&sin_wave(), d.path()).unwrap();
        assert_eq!(second.file_name().unwrap(), "sin_wave (2).sf2");
        assert_eq!(std::fs::read(&first).unwrap(), b"original");
        let third = import_bank(&sin_wave(), d.path()).unwrap();
        assert_eq!(third.file_name().unwrap(), "sin_wave (3).sf2");
    }

    #[test]
    fn remove_only_imported() {
        let d = tempfile::tempdir().unwrap();
        let path = import_bank(&sin_wave(), d.path()).unwrap();
        let mut e = entry_for(&path, BankSource::Folder).unwrap();
        assert!(remove_bank(&e).is_err());
        assert!(path.exists());
        e.source = BankSource::Imported;
        remove_bank(&e).unwrap();
        assert!(!path.exists());
    }
}
