//! Which community server the game talks to. It is not a setting:
//! - `--community-local` on the command line uses a server on this computer ([`LOCAL_URL`]), for
//!   development;
//! - otherwise the address built into the binary: release builds set
//!   `SONICTHESIA_COMMUNITY_URL=https://… cargo build --release`;
//! - a build without it has no community features.

use std::sync::OnceLock;

/// Address used with `--community-local` (the server's default bind port).
pub const LOCAL_URL: &str = "http://localhost:8080";
/// What the game shows when this build has no community server.
pub const UNAVAILABLE: &str = "Community isn't available in this build";

/// Command-line flag that selects [`LOCAL_URL`].
pub const LOCAL_FLAG: &str = "--community-local";

/// The server for these command-line arguments and this built-in address.
pub fn resolve<S: AsRef<str>>(args: &[S], built_in: Option<&str>) -> Option<String> {
    if args.iter().any(|a| a.as_ref() == LOCAL_FLAG) {
        return Some(LOCAL_URL.to_string());
    }
    built_in.map(str::trim).filter(|u| !u.is_empty()).map(str::to_string)
}

/// The server of this run (resolved once).
pub fn server_url() -> Option<&'static str> {
    static URL: OnceLock<Option<String>> = OnceLock::new();
    URL.get_or_init(|| {
        let args: Vec<String> = std::env::args().collect();
        resolve(&args, option_env!("SONICTHESIA_COMMUNITY_URL"))
    })
    .as_deref()
}

/// True when this run uses the local development server.
pub fn is_local() -> bool {
    server_url() == Some(LOCAL_URL) && std::env::args().any(|a| a == LOCAL_FLAG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_flag_wins_over_built_in() {
        assert_eq!(resolve(&["game", LOCAL_FLAG], Some("https://c.example")).as_deref(), Some(LOCAL_URL));
    }

    #[test]
    fn built_in_used_without_flag() {
        assert_eq!(resolve(&["game"], Some(" https://c.example ")).as_deref(), Some("https://c.example"));
    }

    #[test]
    fn no_server_without_flag_or_built_in() {
        assert_eq!(resolve(&["game"], None), None);
        assert_eq!(resolve(&["game"], Some("  ")), None);
    }
}
