//! Moving an identity to a new phone, and the code that checks a person's
//! key in person.
//!
//! The new phone makes an ephemeral key and shows it as a QR
//! (`lafamilia-link:1:<b64url pk>`). The old phone seals the payload to it
//! with HPKE Base: `01 | enc | ct`, padded like an entry.

use hpke::{OpModeR, OpModeS};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::context::{VERSION, ctx, hex, is_padded_len, pad, unpad};
use crate::grant::{hpke_open, hpke_seal};
use crate::keys::SealKey;
use crate::{CryptoError, Identity, PublicKey};

const LINK_LABEL: &[u8] = b"lafamilia/link/1";
const LINK_ID_LABEL: &[u8] = b"lafamilia/link-id/1";
const LINK_PREFIX: &str = "lafamilia-link:";
const VERIFY_PREFIX: &str = "lafamilia-verify:";

fn info(person: &str, pk: &SealKey) -> Result<Vec<u8>, CryptoError> {
    ctx(&[LINK_LABEL, person.as_bytes(), pk.as_bytes()])
}

fn id_of(pk: &SealKey) -> Result<String, CryptoError> {
    Ok(hex(&Sha256::digest(ctx(&[LINK_ID_LABEL, pk.as_bytes()])?)))
}

/// The new phone's side: holds the ephemeral secret, in memory only.
#[derive(Debug)]
pub struct LinkOffer(Identity);

impl LinkOffer {
    pub fn new() -> Result<Self, CryptoError> {
        Ok(Self(Identity::generate()?))
    }

    #[cfg(test)]
    pub(crate) fn from_identity(id: Identity) -> Self {
        Self(id)
    }

    /// What the QR shows.
    pub fn text(&self) -> String {
        format!("{LINK_PREFIX}1:{}", self.0.public().seal_key().to_text())
    }

    /// Where the relay keeps the sealed payload: the hex of a hash, so the
    /// server never sees the ephemeral key.
    pub fn id(&self) -> Result<String, CryptoError> {
        id_of(&self.0.public().seal_key())
    }

    pub fn open(&self, person: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
        if sealed.len() < 1 + 32 || !is_padded_len(sealed.len() - 1 - 32) {
            return Err(CryptoError::Format);
        }
        if sealed[0] != VERSION {
            return Err(CryptoError::Version);
        }
        let padded = hpke_open(
            &OpModeR::Base,
            &self.0,
            &info(person, &self.0.public().seal_key())?,
            &sealed[1..],
        )?;
        unpad(padded)
    }
}

/// The old phone's side: what it scanned.
#[derive(Debug, Clone, Copy)]
pub struct LinkTarget(SealKey);

impl LinkTarget {
    pub fn parse(text: &str) -> Result<Self, CryptoError> {
        let rest = text.strip_prefix(LINK_PREFIX).ok_or(CryptoError::Format)?;
        let key = rest.strip_prefix("1:").ok_or(CryptoError::Version)?;
        Ok(Self(SealKey::from_text(key)?))
    }

    pub fn id(&self) -> Result<String, CryptoError> {
        id_of(&self.0)
    }

    pub fn seal(&self, person: &str, payload: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let padded = pad(payload)?;
        let sealed = hpke_seal(&OpModeS::Base, &self.0, &info(person, &self.0)?, &padded)?;
        let mut out = vec![VERSION];
        out.extend_from_slice(&sealed);
        Ok(out)
    }
}

/// `lafamilia-verify:1:<person>:<b64url pk>`, the code shown to be scanned
/// by somebody who wants to check this person's key.
pub fn verify_text(person: &str, key: &PublicKey) -> String {
    format!("{VERIFY_PREFIX}1:{person}:{}", key.to_text())
}

pub fn read_verify_text(text: &str) -> Result<(String, PublicKey), CryptoError> {
    let rest = text
        .strip_prefix(VERIFY_PREFIX)
        .ok_or(CryptoError::Format)?;
    let rest = rest.strip_prefix("1:").ok_or(CryptoError::Version)?;
    let (person, key) = rest.rsplit_once(':').ok_or(CryptoError::Format)?;
    if person.is_empty() {
        return Err(CryptoError::Format);
    }
    Ok((person.to_owned(), PublicKey::from_text(key)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_travels_from_the_old_phone_to_the_new_one() {
        let offer = LinkOffer::new().unwrap();
        let target = LinkTarget::parse(&offer.text()).unwrap();
        assert_eq!(target.id().unwrap(), offer.id().unwrap());
        let sealed = target.seal("ada", b"{\"v\":1}").unwrap();
        assert_eq!(sealed.len(), 1 + 32 + 1024 + 16);
        assert_eq!(*offer.open("ada", &sealed).unwrap(), b"{\"v\":1}");
        assert!(offer.open("bea", &sealed).is_err());
        assert!(LinkOffer::new().unwrap().open("ada", &sealed).is_err());
    }

    #[test]
    fn link_text_with_another_version_or_shape_is_refused() {
        let text = LinkOffer::new().unwrap().text();
        assert!(LinkTarget::parse(&text.replace(":1:", ":2:")).is_err());
        assert!(LinkTarget::parse("lafamilia-link:1:abc").is_err());
        assert!(LinkTarget::parse("https://example.org").is_err());
    }

    #[test]
    fn a_verify_code_round_trips() {
        let key = *Identity::generate().unwrap().public();
        let text = verify_text("bea:1", &key);
        assert_eq!(read_verify_text(&text).unwrap(), ("bea:1".to_owned(), key));
        assert!(read_verify_text("lafamilia-verify:1::AAAA").is_err());
        assert!(read_verify_text("lafamilia-verify:2:bea:AAAA").is_err());
    }
}
