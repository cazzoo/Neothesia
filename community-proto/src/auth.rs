//! Ed25519 identity and request signing.

use crate::api::ApiErrorCode;
use data_encoding::{BASE32_NOPAD, HEXLOWER};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

/// The three signature headers of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    /// `X-Key`: hex public key.
    pub key: String,
    /// `X-Time`: unix seconds.
    pub time: i64,
    /// `X-Sig`: hex signature.
    pub sig: String,
}

/// A player's signing identity.
pub struct Identity {
    key: SigningKey,
}

impl Identity {
    pub fn generate() -> Identity {
        Identity { key: SigningKey::generate(&mut rand_core::OsRng) }
    }

    /// Parse a recovery code: base32, hyphens and case ignored.
    pub fn from_recovery_code(code: &str) -> Result<Identity, String> {
        let cleaned: String = code
            .chars()
            .filter(|c| *c != '-' && !c.is_whitespace())
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let bytes = BASE32_NOPAD
            .decode(cleaned.as_bytes())
            .map_err(|_| "not a valid recovery code".to_string())?;
        let seed: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "recovery code has the wrong length".to_string())?;
        Ok(Identity { key: SigningKey::from_bytes(&seed) })
    }

    /// Base32 without padding, groups of 4 joined by `-`.
    pub fn recovery_code(&self) -> String {
        let s = BASE32_NOPAD.encode(&self.key.to_bytes());
        s.as_bytes()
            .chunks(4)
            .map(|c| std::str::from_utf8(c).expect("base32 is ascii"))
            .collect::<Vec<_>>()
            .join("-")
    }

    pub fn public_hex(&self) -> String {
        HEXLOWER.encode(self.key.verifying_key().as_bytes())
    }

    pub fn sign_request(&self, method: &str, path: &str, time: i64, body: &[u8]) -> SignedHeaders {
        let sig = self.key.sign(canonical(method, path, time, body).as_bytes());
        SignedHeaders {
            key: self.public_hex(),
            time,
            sig: HEXLOWER.encode(&sig.to_bytes()),
        }
    }
}

/// `METHOD\nPATH\nTIME\nhex(sha256(body))`.
pub fn canonical(method: &str, path: &str, time: i64, body: &[u8]) -> String {
    format!("{method}\n{path}\n{time}\n{}", HEXLOWER.encode(&Sha256::digest(body)))
}

/// Check the signature only; clock skew and replay are the server's concern.
pub fn verify_request(
    key_hex: &str,
    time: i64,
    sig_hex: &str,
    method: &str,
    path: &str,
    body: &[u8],
) -> Result<(), ApiErrorCode> {
    fn bad<E>(_: E) -> ApiErrorCode {
        ApiErrorCode::BadSignature
    }
    let key: [u8; 32] = HEXLOWER
        .decode(key_hex.to_ascii_lowercase().as_bytes())
        .map_err(bad)?
        .try_into()
        .map_err(|_| ApiErrorCode::BadSignature)?;
    // Exactly 128 lower-case hex chars: one spelling per signature (the replay cache keys on it).
    if sig_hex.len() != 128 || !sig_hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(ApiErrorCode::BadSignature);
    }
    let sig: [u8; 64] = HEXLOWER
        .decode(sig_hex.as_bytes())
        .map_err(bad)?
        .try_into()
        .map_err(|_| ApiErrorCode::BadSignature)?;
    let key = VerifyingKey::from_bytes(&key).map_err(bad)?;
    key.verify(canonical(method, path, time, body).as_bytes(), &Signature::from_bytes(&sig))
        .map_err(bad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_code_round_trips() {
        let id = Identity::generate();
        let code = id.recovery_code();
        assert!(code.split('-').all(|g| g.len() <= 4));
        let back = Identity::from_recovery_code(&code).unwrap();
        assert_eq!(back.public_hex(), id.public_hex());
        let lower = code.to_lowercase();
        assert_eq!(Identity::from_recovery_code(&lower).unwrap().public_hex(), id.public_hex());
        let bare = code.replace('-', "");
        assert_eq!(Identity::from_recovery_code(&bare).unwrap().public_hex(), id.public_hex());
        assert!(Identity::from_recovery_code("nope").is_err());
    }

    #[test]
    fn signature_verifies_and_rejects_tampered_body() {
        let id = Identity::generate();
        let h = id.sign_request("POST", "/v1/songs", 1000, b"body");
        assert_eq!(verify_request(&h.key, h.time, &h.sig, "POST", "/v1/songs", b"body"), Ok(()));
        assert_eq!(
            verify_request(&h.key, h.time, &h.sig, "POST", "/v1/songs", b"bodY"),
            Err(ApiErrorCode::BadSignature)
        );
        assert_eq!(
            verify_request(&h.key, h.time + 1, &h.sig, "POST", "/v1/songs", b"body"),
            Err(ApiErrorCode::BadSignature)
        );
        assert_eq!(
            verify_request("zz", h.time, &h.sig, "POST", "/v1/songs", b"body"),
            Err(ApiErrorCode::BadSignature)
        );
    }

    #[test]
    fn empty_body_signs_sha_of_empty() {
        assert!(canonical("GET", "/v1/info", 5, b"")
            .ends_with("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"));
        let id = Identity::generate();
        let h = id.sign_request("GET", "/v1/info", 5, b"");
        assert_eq!(verify_request(&h.key, 5, &h.sig, "GET", "/v1/info", b""), Ok(()));
    }
}
