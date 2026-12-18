//! Server configuration: TOML file plus environment overrides.

use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Limits {
    pub max_midi_bytes: usize,
    pub max_course_bytes: usize,
    pub max_title_chars: usize,
    pub max_tags: usize,
    pub max_tag_chars: usize,
    pub uploads_per_key_per_day: u32,
    pub requests_per_key_per_min: u32,
    pub accounts_per_ip_per_day: u32,
    pub reports_per_key_per_day: u32,
    /// Copyright takedowns of one uploader that block further uploads.
    pub copyright_strikes_to_block: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_midi_bytes: 2 * 1024 * 1024,
            max_course_bytes: 256 * 1024,
            max_title_chars: 80,
            max_tags: 8,
            max_tag_chars: 24,
            uploads_per_key_per_day: 20,
            requests_per_key_per_min: 60,
            accounts_per_ip_per_day: 5,
            reports_per_key_per_day: 20,
            copyright_strikes_to_block: 3,
        }
    }
}

impl Limits {
    /// Largest request body the server reads (file plus multipart overhead).
    pub fn max_body(&self) -> usize {
        self.max_midi_bytes.max(self.max_course_bytes) + 64 * 1024
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    pub admin_keys: Vec<String>,
    pub takedown_contact: Option<String>,
    /// Header that carries the client address behind a reverse proxy
    /// (for example `x-forwarded-for`). Only its salted hash is ever used.
    pub real_ip_header: Option<String>,
    pub limits: Limits,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            bind: "0.0.0.0:8080".parse().expect("valid default address"),
            data_dir: PathBuf::from("data"),
            admin_keys: Vec::new(),
            takedown_contact: None,
            real_ip_header: None,
            limits: Limits::default(),
        }
    }
}

impl Config {
    /// Load the TOML file if it exists (a missing default file is fine), then apply env overrides.
    pub fn load(path: &Path) -> Result<Config, String> {
        let mut cfg = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(format!("{}: {e}", path.display())),
        };
        if let Ok(v) = std::env::var("COMMUNITY_BIND") {
            cfg.bind = v.parse().map_err(|e| format!("COMMUNITY_BIND: {e}"))?;
        }
        if let Ok(v) = std::env::var("COMMUNITY_DATA_DIR") {
            cfg.data_dir = PathBuf::from(v);
        }
        if let Ok(v) = std::env::var("COMMUNITY_TAKEDOWN_CONTACT") {
            cfg.takedown_contact = Some(v);
        }
        Ok(cfg)
    }

    pub fn files_dir(&self) -> PathBuf {
        self.data_dir.join("files")
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("community.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_partial_toml() {
        let c: Config = toml::from_str("bind = \"127.0.0.1:9\"\n[limits]\nmax_tags = 3\n").unwrap();
        assert_eq!(c.bind.port(), 9);
        assert_eq!(c.limits.max_tags, 3);
        assert_eq!(c.limits.max_tag_chars, 24);
    }
}
