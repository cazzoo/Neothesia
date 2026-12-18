//! The player's signing key, stored as its recovery code in the config directory.

use community_proto::auth::Identity;
use std::io;
use std::path::{Path, PathBuf};

/// `<dir>/community_key`.
pub fn key_path_in(dir: &Path) -> PathBuf {
    dir.join("community_key")
}

/// `<config dir>/neothesia/community_key`.
pub fn key_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| key_path_in(&d.join("neothesia")))
}

pub fn load_at(path: &Path) -> Option<Identity> {
    let text = std::fs::read_to_string(path).ok()?;
    Identity::from_recovery_code(text.trim()).ok()
}

pub fn save_at(path: &Path, id: &Identity) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Created owner-only from the start, so the key is never briefly world-readable.
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        opts.mode(0o600);
        // An older file may already exist with looser permissions.
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        }
    }
    io::Write::write_all(&mut opts.open(path)?, id.recovery_code().as_bytes())
}

pub fn forget_at(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

pub fn load() -> Option<Identity> {
    load_at(&key_path()?)
}

/// `Identity` is not `Clone`; round-trip through the recovery code.
pub fn duplicate(id: &Identity) -> Identity {
    Identity::from_recovery_code(&id.recovery_code()).expect("own recovery code parses")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keystore_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = key_path_in(dir.path());
        assert!(load_at(&path).is_none());
        let id = Identity::generate();
        save_at(&path, &id).unwrap();
        assert_eq!(load_at(&path).unwrap().public_hex(), id.public_hex());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        forget_at(&path).unwrap();
        assert!(load_at(&path).is_none());
        forget_at(&path).unwrap();
    }
}
