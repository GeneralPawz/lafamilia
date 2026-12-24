//! Grants (a vault key handed to a person with HPKE in Base mode) and the
//! previous-key box (the old key, sealed under the new one).
//!
//! A grant says nothing about who sealed it: a phone takes the key only if it
//! matches the key check of a roster it accepts (see `roster.rs`).
//!
//! The HPKE suite is X25519-HKDF-SHA256, HKDF-SHA256, ChaCha20-Poly1305.

use hpke::aead::ChaCha20Poly1305;
use hpke::kdf::HkdfSha256;
use hpke::{Deserializable, OpModeR, OpModeS, Serializable, setup_receiver, setup_sender};
use zeroize::Zeroizing;

use crate::context::{NONCE, TAG, VERSION, box_open, box_seal, ctx, random};
use crate::keys::{Kem, SealKey};
use crate::{CryptoError, Identity, PublicKey, VaultKey};

/// The HPKE suite, named once so that the tests open the RFC's vectors
/// through the same types.
pub(crate) type SuiteAead = ChaCha20Poly1305;
pub(crate) type SuiteKdf = HkdfSha256;

const GRANT_LABEL: &[u8] = b"lafamilia/grant/1";
const PREVIOUS_LABEL: &[u8] = b"lafamilia/previous/1";
const ENC: usize = 32;
/// `01 | enc | area u8 | vault key | tag`.
const GRANT_LEN: usize = 1 + ENC + 1 + 32 + TAG;
const PREVIOUS_LEN: usize = 1 + NONCE + 32 + TAG;

/// What a grant is about. All of it is bound into the HPKE info.
#[derive(Debug, Clone, Copy)]
pub struct GrantPlace<'a> {
    pub vault: &'a str,
    pub epoch: u32,
    pub recipient: &'a str,
}

impl GrantPlace<'_> {
    fn info(&self) -> Result<Vec<u8>, CryptoError> {
        ctx(&[
            GRANT_LABEL,
            self.vault.as_bytes(),
            &self.epoch.to_be_bytes(),
            self.recipient.as_bytes(),
        ])
    }
}

/// HPKE seal to `to`: `enc | ct`. `hpke` panics when randomness fails, so
/// the system is asked first.
pub(crate) fn hpke_seal(
    mode: &OpModeS<Kem>,
    to: &SealKey,
    info: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, CryptoError> {
    drop(Zeroizing::new(random::<32>()?));
    let (enc, mut ctx) = setup_sender::<SuiteAead, SuiteKdf, Kem>(mode, &to.to_hpke()?, info)
        .map_err(|_| CryptoError::Format)?;
    let ct = ctx.seal(plain, &[]).map_err(|_| CryptoError::Format)?;
    let mut out = enc.to_bytes().to_vec();
    out.extend_from_slice(&ct);
    Ok(out)
}

/// The opposite of [`hpke_seal`]; `enc_ct` is `enc | ct`.
pub(crate) fn hpke_open(
    mode: &OpModeR<Kem>,
    me: &Identity,
    info: &[u8],
    enc_ct: &[u8],
) -> Result<Zeroizing<Vec<u8>>, CryptoError> {
    if enc_ct.len() < ENC + TAG {
        return Err(CryptoError::Format);
    }
    let (enc, ct) = enc_ct.split_at(ENC);
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(enc).map_err(|_| CryptoError::Format)?;
    let (sk, _) = me.to_hpke()?;
    let mut ctx = setup_receiver::<SuiteAead, SuiteKdf, Kem>(mode, &sk, &enc, info)
        .map_err(|_| CryptoError::Open)?;
    ctx.open(ct, &[])
        .map(Zeroizing::new)
        .map_err(|_| CryptoError::Open)
}

pub fn seal_grant(
    key: &VaultKey,
    area: u8,
    at: &GrantPlace,
    to: &PublicKey,
) -> Result<Vec<u8>, CryptoError> {
    let mut plain = Zeroizing::new(Vec::with_capacity(33));
    plain.push(area);
    plain.extend_from_slice(key.as_bytes());
    let sealed = hpke_seal(&OpModeS::Base, &to.seal_key(), &at.info()?, &plain)?;
    let mut out = vec![VERSION];
    out.extend_from_slice(&sealed);
    Ok(out)
}

pub fn open_grant(
    sealed: &[u8],
    at: &GrantPlace,
    me: &Identity,
) -> Result<(u8, VaultKey), CryptoError> {
    if sealed.len() != GRANT_LEN {
        return Err(CryptoError::Format);
    }
    if sealed[0] != VERSION {
        return Err(CryptoError::Version);
    }
    let plain = hpke_open(&OpModeR::Base, me, &at.info()?, &sealed[1..])?;
    let (area, key) = plain.split_first().ok_or(CryptoError::Format)?;
    let key: [u8; 32] = key.try_into().map_err(|_| CryptoError::Format)?;
    Ok((*area, VaultKey::from_bytes(key)))
}

fn previous_aad(vault: &str, new_epoch: u32) -> Result<Vec<u8>, CryptoError> {
    ctx(&[PREVIOUS_LABEL, vault.as_bytes(), &new_epoch.to_be_bytes()])
}

/// Seals the old key under the new one, so a reader of epoch N reaches
/// every older epoch.
pub fn seal_previous(
    new: &VaultKey,
    old: &VaultKey,
    vault: &str,
    new_epoch: u32,
) -> Result<Vec<u8>, CryptoError> {
    seal_previous_with(new, old, vault, new_epoch, random::<NONCE>()?)
}

pub(crate) fn seal_previous_with(
    new: &VaultKey,
    old: &VaultKey,
    vault: &str,
    new_epoch: u32,
    nonce: [u8; NONCE],
) -> Result<Vec<u8>, CryptoError> {
    let sealed = box_seal(
        new.as_bytes(),
        nonce,
        &previous_aad(vault, new_epoch)?,
        old.as_bytes(),
    )?;
    let mut out = vec![VERSION];
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

pub fn open_previous(
    new: &VaultKey,
    vault: &str,
    new_epoch: u32,
    sealed: &[u8],
) -> Result<VaultKey, CryptoError> {
    if sealed.len() != PREVIOUS_LEN {
        return Err(CryptoError::Format);
    }
    if sealed[0] != VERSION {
        return Err(CryptoError::Version);
    }
    let plain = box_open(
        new.as_bytes(),
        &sealed[1..1 + NONCE],
        &previous_aad(vault, new_epoch)?,
        &sealed[1 + NONCE..],
    )?;
    let key: [u8; 32] = plain
        .as_slice()
        .try_into()
        .map_err(|_| CryptoError::Format)?;
    Ok(VaultKey::from_bytes(key))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: GrantPlace<'static> = GrantPlace {
        vault: "v",
        epoch: 2,
        recipient: "bea",
    };

    #[test]
    fn a_grant_round_trips_and_is_82_bytes() {
        let b = Identity::generate().unwrap();
        let key = VaultKey::generate().unwrap();
        let sealed = seal_grant(&key, 3, &PLACE, b.public()).unwrap();
        assert_eq!(sealed.len(), 82);
        let (area, opened) = open_grant(&sealed, &PLACE, &b).unwrap();
        assert_eq!((area, opened), (3, key));
    }

    #[test]
    fn a_grant_for_another_place_or_person_does_not_open() {
        let (b, c) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let key = VaultKey::generate().unwrap();
        let sealed = seal_grant(&key, 1, &PLACE, b.public()).unwrap();
        assert_eq!(
            open_grant(&sealed, &PLACE, &c).unwrap_err(),
            CryptoError::Open
        );
        let elsewhere = GrantPlace { epoch: 3, ..PLACE };
        assert_eq!(
            open_grant(&sealed, &elsewhere, &b).unwrap_err(),
            CryptoError::Open
        );
        let other = GrantPlace {
            recipient: "cy",
            ..PLACE
        };
        assert_eq!(
            open_grant(&sealed, &other, &b).unwrap_err(),
            CryptoError::Open
        );
    }

    #[test]
    fn a_previous_box_is_73_bytes_and_bound_to_its_epoch() {
        let (new, old) = (VaultKey::generate().unwrap(), VaultKey::generate().unwrap());
        let sealed = seal_previous(&new, &old, "v", 2).unwrap();
        assert_eq!(sealed.len(), 73);
        assert_eq!(open_previous(&new, "v", 2, &sealed).unwrap(), old);
        assert_eq!(
            open_previous(&new, "v", 3, &sealed).unwrap_err(),
            CryptoError::Open
        );
    }
}
