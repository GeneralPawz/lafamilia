//! The recovery key (128 bits on paper) and the identity box it opens.
//!
//! Text: 16 random bytes, then the first 4 bytes of
//! `SHA-256(ctx("lafamilia/recovery-check/1", secret))`, as Crockford base32
//! in 8 groups of 4. Input ignores case, spaces and hyphens, and reads `I`
//! and `L` as `1`, `O` as `0`.

use std::fmt;

use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::context::{NONCE, TAG, VERSION, box_open, box_seal, ctx, random};
use crate::{CryptoError, Identity, PublicKey};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CHECK_LABEL: &[u8] = b"lafamilia/recovery-check/1";
const WRAP_LABEL: &[u8] = b"lafamilia/recovery/1";
const IDENTITY_LABEL: &[u8] = b"lafamilia/identity/1";
const IDENTITY_LEN: usize = 1 + NONCE + 32 + TAG;

pub struct RecoveryKey(Zeroizing<[u8; 16]>);

impl RecoveryKey {
    pub fn generate() -> Result<Self, CryptoError> {
        Ok(Self(Zeroizing::new(random::<16>()?)))
    }

    #[cfg(test)]
    pub(crate) fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    fn check(secret: &[u8; 16]) -> [u8; 4] {
        // The label and the secret are far below the u16 limit.
        let input = Zeroizing::new(ctx(&[CHECK_LABEL, secret]).unwrap_or_default());
        let digest = Sha256::digest(input.as_slice());
        [digest[0], digest[1], digest[2], digest[3]]
    }

    /// `XXXX-XXXX-...`, 32 characters in 8 groups.
    pub fn to_text(&self) -> Zeroizing<String> {
        let mut bytes = Zeroizing::new([0u8; 20]);
        bytes[..16].copy_from_slice(self.0.as_slice());
        bytes[16..].copy_from_slice(&Self::check(&self.0));
        let mut text = Zeroizing::new(String::with_capacity(39));
        for (i, chunk) in bytes.chunks(5).enumerate() {
            let mut bits = 0u64;
            for byte in chunk {
                bits = (bits << 8) | u64::from(*byte);
            }
            for j in 0..8 {
                if (i * 8 + j) % 4 == 0 && !text.is_empty() {
                    text.push('-');
                }
                text.push(char::from(ALPHABET[((bits >> (35 - 5 * j)) & 31) as usize]));
            }
        }
        text
    }

    /// Reads what a person typed or scanned. Any character outside the
    /// alphabet, a wrong length or a failing check is `RecoveryKey`.
    pub fn parse(text: &str) -> Result<Self, CryptoError> {
        let mut bytes = Zeroizing::new([0u8; 20]);
        let (mut bits, mut have, mut at, mut count) = (0u32, 0u32, 0usize, 0usize);
        for c in text.chars() {
            if c == '-' || c.is_whitespace() {
                continue;
            }
            let c = match c.to_ascii_uppercase() {
                'I' | 'L' => '1',
                'O' => '0',
                other => other,
            };
            let value = u8::try_from(c)
                .ok()
                .and_then(|b| ALPHABET.iter().position(|a| *a == b))
                .ok_or(CryptoError::RecoveryKey)?;
            count += 1;
            if count > 32 {
                return Err(CryptoError::RecoveryKey);
            }
            bits = (bits << 5) | value as u32;
            have += 5;
            if have >= 8 {
                have -= 8;
                bytes[at] = (bits >> have) as u8;
                at += 1;
                bits &= (1 << have) - 1;
            }
        }
        if count != 32 {
            return Err(CryptoError::RecoveryKey);
        }
        let mut secret = Zeroizing::new([0u8; 16]);
        secret.copy_from_slice(&bytes[..16]);
        if !bool::from(bytes[16..].ct_eq(&Self::check(&secret))) {
            return Err(CryptoError::RecoveryKey);
        }
        Ok(Self(secret))
    }

    /// The key that seals the identity box: HKDF-SHA256 with no salt, the
    /// secret as input and the person in the info.
    pub(crate) fn wrap_key(&self, person: &str) -> Result<Zeroizing<[u8; 32]>, CryptoError> {
        let info = ctx(&[WRAP_LABEL, person.as_bytes()])?;
        let mut key = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(None, self.0.as_slice())
            .expand(&info, key.as_mut_slice())
            .map_err(|_| CryptoError::Format)?;
        Ok(key)
    }
}

impl fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoveryKey(hidden)")
    }
}

fn identity_aad(person: &str, public: &PublicKey) -> Result<Vec<u8>, CryptoError> {
    ctx(&[
        IDENTITY_LABEL,
        person.as_bytes(),
        public.seal_key().as_bytes(),
    ])
}

pub fn seal_identity(r: &RecoveryKey, person: &str, id: &Identity) -> Result<Vec<u8>, CryptoError> {
    seal_identity_with(r, person, id, random::<NONCE>()?)
}

pub(crate) fn seal_identity_with(
    r: &RecoveryKey,
    person: &str,
    id: &Identity,
    nonce: [u8; NONCE],
) -> Result<Vec<u8>, CryptoError> {
    let wrap = r.wrap_key(person)?;
    let sealed = box_seal(
        &wrap,
        nonce,
        &identity_aad(person, id.public())?,
        id.secret(),
    )?;
    let mut out = vec![VERSION];
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Opens the box and checks that the secret inside belongs to `public`.
pub fn open_identity(
    r: &RecoveryKey,
    person: &str,
    public: &PublicKey,
    sealed: &[u8],
) -> Result<Identity, CryptoError> {
    if sealed.len() != IDENTITY_LEN {
        return Err(CryptoError::Format);
    }
    if sealed[0] != VERSION {
        return Err(CryptoError::Version);
    }
    let wrap = r.wrap_key(person)?;
    let plain = box_open(
        &wrap,
        &sealed[1..1 + NONCE],
        &identity_aad(person, public)?,
        &sealed[1 + NONCE..],
    )?;
    let secret: [u8; 32] = plain
        .as_slice()
        .try_into()
        .map_err(|_| CryptoError::Format)?;
    let id = Identity::from_secret(secret)?;
    if id.public() != public {
        return Err(CryptoError::Open);
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recovery_key_survives_its_text() {
        let key = RecoveryKey::generate().unwrap();
        let text = key.to_text();
        assert_eq!(text.len(), 39);
        assert_eq!(*RecoveryKey::parse(&text).unwrap().0, *key.0);
        assert!(RecoveryKey::parse("").is_err());
        assert!(RecoveryKey::parse(&format!("{}0", text.as_str())).is_err());
        assert!(RecoveryKey::parse("U000-0000").is_err());
    }

    #[test]
    fn an_identity_box_opens_only_with_its_key_person_and_public_key() {
        let (key, id) = (
            RecoveryKey::generate().unwrap(),
            Identity::generate().unwrap(),
        );
        let sealed = seal_identity(&key, "ada", &id).unwrap();
        assert_eq!(sealed.len(), 73);
        let back = open_identity(&key, "ada", id.public(), &sealed).unwrap();
        assert_eq!(back.secret(), id.secret());
        let other = Identity::generate().unwrap();
        assert!(open_identity(&key, "bea", id.public(), &sealed).is_err());
        assert!(open_identity(&key, "ada", other.public(), &sealed).is_err());
        assert!(
            open_identity(
                &RecoveryKey::generate().unwrap(),
                "ada",
                id.public(),
                &sealed
            )
            .is_err()
        );
    }
}
