//! Entries: one record of one device slot, sealed under the vault key.
//!
//! `01 | epoch be32 | nonce[24] | ct`, with the plaintext padded to a class
//! (see `context::pad`) and the place of the entry as associated data.

use zeroize::Zeroizing;

use crate::context::{
    NONCE, TAG, VERSION, box_open, box_seal, ctx, is_padded_len, pad, random, unpad,
};
use crate::{CryptoError, VaultKey};

const LABEL: &[u8] = b"lafamilia/entry/1";
const HEAD: usize = 1 + 4 + NONCE;

/// Where an entry lives. All of it is bound into the seal.
#[derive(Debug, Clone, Copy)]
pub struct EntryPlace<'a> {
    pub vault: &'a str,
    pub record: &'a str,
    pub slot: &'a str,
    pub epoch: u32,
}

impl EntryPlace<'_> {
    fn aad(&self) -> Result<Vec<u8>, CryptoError> {
        ctx(&[
            LABEL,
            self.vault.as_bytes(),
            self.record.as_bytes(),
            self.slot.as_bytes(),
            &self.epoch.to_be_bytes(),
        ])
    }
}

pub fn seal_entry(key: &VaultKey, at: &EntryPlace, plain: &[u8]) -> Result<Vec<u8>, CryptoError> {
    seal_entry_with(key, at, plain, random::<NONCE>()?)
}

pub(crate) fn seal_entry_with(
    key: &VaultKey,
    at: &EntryPlace,
    plain: &[u8],
    nonce: [u8; NONCE],
) -> Result<Vec<u8>, CryptoError> {
    let padded = pad(plain)?;
    let sealed = box_seal(key.as_bytes(), nonce, &at.aad()?, &padded)?;
    let mut out = Vec::with_capacity(HEAD + sealed.len());
    out.push(VERSION);
    out.extend_from_slice(&at.epoch.to_be_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// The epoch an entry says it is sealed under, after checking its version
/// and length class. Nothing is authenticated here.
pub fn entry_epoch(sealed: &[u8]) -> Result<u32, CryptoError> {
    if sealed.len() < HEAD + TAG {
        return Err(CryptoError::Format);
    }
    if sealed[0] != VERSION {
        return Err(CryptoError::Version);
    }
    if !is_padded_len(sealed.len() - HEAD) {
        return Err(CryptoError::Format);
    }
    let epoch = [sealed[1], sealed[2], sealed[3], sealed[4]];
    Ok(u32::from_be_bytes(epoch))
}

/// For the server, which holds no key: is this shaped like an entry? Gives
/// the epoch it claims.
pub fn looks_like_entry(sealed: &[u8]) -> Option<u32> {
    entry_epoch(sealed).ok()
}

pub fn open_entry(
    key: &VaultKey,
    at: &EntryPlace,
    sealed: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if entry_epoch(sealed)? != at.epoch {
        return Err(CryptoError::Open);
    }
    let padded = box_open(
        key.as_bytes(),
        &sealed[5..HEAD],
        &at.aad()?,
        &sealed[HEAD..],
    )?;
    unpad(padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: EntryPlace<'static> = EntryPlace {
        vault: "v",
        record: "r",
        slot: "s",
        epoch: 3,
    };

    #[test]
    fn an_entry_round_trips_with_the_length_of_its_class() {
        let key = VaultKey::generate().unwrap();
        let sealed = seal_entry(&key, &AT, b"{}").unwrap();
        assert_eq!(sealed.len(), 1 + 4 + 24 + 1024 + 16);
        assert_eq!(looks_like_entry(&sealed), Some(3));
        assert_eq!(*open_entry(&key, &AT, &sealed).unwrap(), b"{}");
        let big = vec![b'x'; 1100];
        assert_eq!(
            seal_entry(&key, &AT, &big).unwrap().len(),
            1 + 4 + 24 + 2048 + 16
        );
    }

    #[test]
    fn a_wrong_shape_is_refused_without_a_panic() {
        assert_eq!(looks_like_entry(&[]), None);
        assert_eq!(looks_like_entry(&[1; 40]), None);
        let key = VaultKey::generate().unwrap();
        let mut sealed = seal_entry(&key, &AT, b"{}").unwrap();
        sealed[0] = 2;
        assert_eq!(entry_epoch(&sealed), Err(CryptoError::Version));
        assert_eq!(open_entry(&key, &AT, &sealed), Err(CryptoError::Version));
    }
}
