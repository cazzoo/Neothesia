//! Ids and nickname rules.

use crate::api::ApiErrorCode;
use data_encoding::HEXLOWER;
use sha2::{Digest, Sha256};

/// Song id: lowercase hex sha256 of the MIDI bytes.
pub fn song_id(bytes: &[u8]) -> String {
    HEXLOWER.encode(&Sha256::digest(bytes))
}

/// 3-20 chars of `[A-Za-z0-9_-]`; returns the lower-cased nickname.
pub fn validate_nickname(s: &str) -> Result<String, ApiErrorCode> {
    let len = s.chars().count();
    let ok = (3..=20).contains(&len)
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ok {
        Ok(s.to_ascii_lowercase())
    } else {
        Err(ApiErrorCode::NicknameInvalid)
    }
}

/// A course's own id: `[A-Za-z0-9_-][A-Za-z0-9_.-]{0,63}` (so never `.`, `..` or a dotfile).
pub fn validate_course_id(s: &str) -> bool {
    let mut it = s.chars();
    let first_ok = it.next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    first_ok && s.len() <= 64 && it.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Server-side id of a course: `<nickname>/<course id>`.
pub fn course_server_id(nick: &str, course_id: &str) -> String {
    format!("{nick}/{course_id}")
}

/// Id prefix a downloaded course gets locally: `community.<nick>.<course id>`.
pub fn local_course_prefix(nick: &str, course_id: &str) -> String {
    format!("community.{nick}.{course_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn song_id_is_hex_sha256() {
        assert_eq!(
            song_id(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn nickname_rules() {
        assert_eq!(validate_nickname("ab"), Err(ApiErrorCode::NicknameInvalid));
        assert_eq!(validate_nickname("Ab_c-1").unwrap(), "ab_c-1");
        assert_eq!(validate_nickname("a b c"), Err(ApiErrorCode::NicknameInvalid));
        assert_eq!(validate_nickname(&"a".repeat(21)), Err(ApiErrorCode::NicknameInvalid));
        assert!(validate_nickname(&"a".repeat(20)).is_ok());
    }

    #[test]
    fn course_id_rules() {
        assert!(validate_course_id("scales-1.v2"));
        assert!(!validate_course_id(""));
        assert!(!validate_course_id("."));
        assert!(!validate_course_id(".."));
        assert!(!validate_course_id(".hidden"));
        assert!(!validate_course_id("a/b"));
        assert!(!validate_course_id("a\\b"));
        assert!(!validate_course_id(&"a".repeat(65)));
        assert!(validate_course_id(&"a".repeat(64)));
    }

    #[test]
    fn course_ids() {
        assert_eq!(course_server_id("bob", "scales"), "bob/scales");
        assert_eq!(local_course_prefix("bob", "scales"), "community.bob.scales");
    }
}
