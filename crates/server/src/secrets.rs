//! Random tokens, their digests, and the server's own key.
//!
//! The database keeps only SHA-256 digests of tokens, so a copy of it signs
//! nobody in. Provider secrets are sealed with a key that lives in the data
//! folder beside the database, not in it.

use std::io::Write;
use std::net::IpAddr;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use sha2::{Digest, Sha256};

/// 32 random bytes as base64url, behind a prefix that says what they are.
pub fn new_token(prefix: &str) -> String {
    format!("{prefix}{}", URL_SAFE_NO_PAD.encode(random::<32>()))
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    // Without randomness nothing here is safe, so there is no fallback.
    getrandom::fill(&mut bytes).expect("the system has no source of randomness");
    bytes
}

/// A random id for a row, as a UUID (version 4) in its usual form.
pub fn new_id() -> String {
    let mut b = random::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// What the database keeps of a token.
pub fn digest(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// The S256 code challenge of a PKCE verifier (RFC 7636).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// The key that seals provider secrets at rest.
#[derive(Clone)]
pub struct ServerKey(Key);

#[derive(Debug, thiserror::Error)]
pub enum KeyError {
    #[error("cannot use the key file {path}: {reason}")]
    File { path: String, reason: String },
    #[error("the sealed value cannot be opened with this server's key")]
    Open,
}

impl ServerKey {
    /// Reads `keys/server.key` in the data folder, without making it.
    pub fn load(data_dir: &Path) -> Result<Self, KeyError> {
        let path = data_dir.join("keys").join("server.key");
        let fail = |reason: String| KeyError::File {
            path: path.display().to_string(),
            reason,
        };
        let bytes = std::fs::read(&path).map_err(|e| fail(e.to_string()))?;
        Self::from_bytes(bytes).ok_or_else(|| fail("it does not hold exactly 32 bytes".to_owned()))
    }

    fn from_bytes(bytes: Vec<u8>) -> Option<Self> {
        let key: [u8; 32] = bytes.try_into().ok()?;
        Some(Self(Key::from(key)))
    }

    /// Reads `keys/server.key` in the data folder, or makes it on first use
    /// (32 random bytes, readable by the owner only).
    pub fn load_or_create(data_dir: &Path) -> Result<Self, KeyError> {
        let dir = data_dir.join("keys");
        let path = dir.join("server.key");
        let fail = |reason: String| KeyError::File {
            path: path.display().to_string(),
            reason,
        };
        match std::fs::read(&path) {
            Ok(bytes) => Self::from_bytes(bytes)
                .ok_or_else(|| fail("it does not hold exactly 32 bytes".to_owned())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir_all(&dir).map_err(|e| fail(e.to_string()))?;
                let key = random::<32>();
                let mut options = std::fs::OpenOptions::new();
                options.write(true).create_new(true);
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    options.mode(0o600);
                }
                let mut file = options.open(&path).map_err(|e| fail(e.to_string()))?;
                file.write_all(&key).map_err(|e| fail(e.to_string()))?;
                file.sync_all().map_err(|e| fail(e.to_string()))?;
                Ok(Self(Key::from(key)))
            }
            Err(e) => Err(fail(e.to_string())),
        }
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self(Key::from(random::<32>()))
    }

    /// Seals a secret: a random nonce, then the ciphertext. `context` binds
    /// the result to its place, so a sealed value moved to another row does
    /// not open.
    pub fn seal(&self, context: &str, secret: &str) -> Vec<u8> {
        let nonce = random::<24>();
        let cipher = XChaCha20Poly1305::new(&self.0);
        let sealed = cipher
            .encrypt(
                &XNonce::from(nonce),
                chacha20poly1305::aead::Payload {
                    msg: secret.as_bytes(),
                    aad: context.as_bytes(),
                },
            )
            .expect("sealing a short secret cannot fail");
        [nonce.as_slice(), &sealed].concat()
    }

    /// A keyed digest of a request's source (HMAC-SHA256 under a key derived
    /// from this one), so the database counts sources without holding an
    /// address that anybody could read off a copy of it.
    pub fn source_digest(&self, source: IpAddr) -> Vec<u8> {
        let mut key = Sha256::new()
            .chain_update(b"lafamilia/source-digest")
            .chain_update(self.0.as_slice())
            .finalize()
            .to_vec();
        key.resize(64, 0);
        let pad = |byte: u8| key.iter().map(|k| k ^ byte).collect::<Vec<u8>>();
        let inner = Sha256::new()
            .chain_update(pad(0x36))
            .chain_update(source.to_string().as_bytes())
            .finalize();
        Sha256::new()
            .chain_update(pad(0x5c))
            .chain_update(inner)
            .finalize()
            .to_vec()
    }

    pub fn open(&self, context: &str, sealed: &[u8]) -> Result<String, KeyError> {
        if sealed.len() < 24 {
            return Err(KeyError::Open);
        }
        let (nonce, ciphertext) = sealed.split_at(24);
        let nonce = XNonce::try_from(nonce).map_err(|_| KeyError::Open)?;
        let cipher = XChaCha20Poly1305::new(&self.0);
        let plain = cipher
            .decrypt(
                &nonce,
                chacha20poly1305::aead::Payload {
                    msg: ciphertext,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| KeyError::Open)?;
        String::from_utf8(plain).map_err(|_| KeyError::Open)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_has_one_digest_under_one_key() {
        let key = ServerKey::for_tests();
        let a: IpAddr = "192.0.2.1".parse().unwrap();
        let b: IpAddr = "192.0.2.2".parse().unwrap();
        assert_eq!(key.source_digest(a), key.source_digest(a));
        assert_ne!(key.source_digest(a), key.source_digest(b));
        assert_ne!(
            key.source_digest(a),
            ServerKey::for_tests().source_digest(a)
        );
        assert_eq!(key.source_digest(a).len(), 32);
    }

    #[test]
    fn tokens_are_long_distinct_and_prefixed() {
        let a = new_token("lfa_");
        let b = new_token("lfa_");
        assert!(a.starts_with("lfa_"));
        assert_eq!(a.len(), 4 + 43);
        assert_ne!(a, b);
        assert_ne!(digest(&a), digest(&b));
    }

    #[test]
    fn the_pkce_challenge_matches_the_example_of_rfc_7636() {
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn ids_look_like_uuids() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(id.as_bytes()[14], b'4');
    }

    #[test]
    fn a_sealed_secret_opens_only_in_its_place() {
        let key = ServerKey::for_tests();
        let sealed = key.seal("provider:keycloak", "hunter2");
        assert_eq!(key.open("provider:keycloak", &sealed).unwrap(), "hunter2");
        assert!(key.open("provider:other", &sealed).is_err());
        assert!(
            ServerKey::for_tests()
                .open("provider:keycloak", &sealed)
                .is_err()
        );
    }

    #[test]
    fn the_key_file_is_made_once_and_kept_private() {
        let dir = tempfile::tempdir().unwrap();
        let first = ServerKey::load_or_create(dir.path()).unwrap();
        let sealed = first.seal("x", "y");
        let second = ServerKey::load_or_create(dir.path()).unwrap();
        assert_eq!(second.open("x", &sealed).unwrap(), "y");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join("keys/server.key"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    /// Sealed by the code before chacha20poly1305 0.11, with the key 32 x `07`.
    /// The format must not change, or every stored provider secret is lost.
    #[test]
    fn a_secret_sealed_before_the_upgrade_still_opens() {
        const OLD: &str = "1aeacce916e4dad64886261ef74d9e92514008a7c0e22f51fd233c453bfd4d7fdf397b18a2078a52641cbe403097eb";
        let sealed: Vec<u8> = (0..OLD.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&OLD[i..i + 2], 16).unwrap())
            .collect();
        let key = ServerKey(Key::from([7u8; 32]));
        assert_eq!(key.open("provider:keycloak", &sealed).unwrap(), "hunter2");
        assert!(key.open("provider:other", &sealed).is_err());
    }
}
