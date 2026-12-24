//! Rosters: who looks after a vault, who reads it and which key belongs to
//! one epoch, signed by a keeper (docs/health-vaults.md).
//!
//! A vault has one roster per key epoch, each naming the digest of the one
//! before, so the rosters form a chain. A keeper of roster N signs roster
//! N + 1. What is signed is the exact text; it is stored, hashed and checked
//! as it was sent, and never written out again.

use ed25519_dalek::Signature;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::context::{b64, ctx, hex, unb64};
use crate::{CryptoError, Identity, PublicKey, VaultKey};

const ROSTER_LABEL: &[u8] = b"lafamilia/roster/1";
const DIGEST_LABEL: &[u8] = b"lafamilia/roster-digest/1";
const KEY_CHECK_LABEL: &[u8] = b"lafamilia/key-check/1";
const MAX_TEXT: usize = 16 * 1024;
const MAX_MEMBERS: usize = 64;
const HEX_LEN: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    pub v: u8,
    pub vault: String,
    pub subject: String,
    pub epoch: u32,
    /// The digest of the roster before; empty at epoch 1.
    pub previous: String,
    /// See [`key_check`].
    pub key_check: String,
    /// The person who signs this roster.
    pub signer: String,
    pub members: Vec<RosterMember>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RosterMember {
    pub person: String,
    /// The member's [`PublicKey`] as text.
    pub key: String,
    /// Whether the member looks after the vault, and so may sign the next
    /// roster, rather than only reads it.
    pub manages: bool,
    /// Whether the member was given this epoch's key.
    pub given: bool,
}

/// A verified chain: the rosters from epoch 1 on, and the digest of each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    pub rosters: Vec<Roster>,
    pub digests: Vec<String>,
}

fn signed_message(text: &str) -> Result<Vec<u8>, CryptoError> {
    ctx(&[ROSTER_LABEL, text.as_bytes()])
}

fn digest_of(text: &str) -> Result<String, CryptoError> {
    Ok(hex(&Sha256::digest(ctx(&[DIGEST_LABEL, text.as_bytes()])?)))
}

/// The digest the next roster names as its `previous`, for a text as it was
/// signed.
pub fn roster_digest(text: &str) -> Result<String, CryptoError> {
    digest_of(text)
}

fn is_hex_digest(text: &str) -> bool {
    text.len() == HEX_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

impl Roster {
    /// The text to send and the signature of it, base64url. Only the shape
    /// of the roster is the caller's to get right: a reader checks the rest.
    pub fn sign(&self, id: &Identity) -> Result<(String, String), CryptoError> {
        let text = serde_json::to_string(self).map_err(|_| CryptoError::Format)?;
        let signature = id.sign(&signed_message(&text)?);
        Ok((text, b64(&signature)))
    }

    /// Reads a roster's text. Checks the shape only, not who signed it.
    pub fn parse(text: &str) -> Result<Self, CryptoError> {
        if text.len() > MAX_TEXT {
            return Err(CryptoError::Format);
        }
        let roster: Self = serde_json::from_str(text).map_err(|_| CryptoError::Format)?;
        roster.check_shape()?;
        Ok(roster)
    }

    fn check_shape(&self) -> Result<(), CryptoError> {
        if self.v != 1
            || self.epoch == 0
            || !is_hex_digest(&self.key_check)
            || self.members.is_empty()
            || self.members.len() > MAX_MEMBERS
        {
            return Err(CryptoError::Format);
        }
        let previous_fits = if self.epoch == 1 {
            self.previous.is_empty()
        } else {
            is_hex_digest(&self.previous)
        };
        if !previous_fits {
            return Err(CryptoError::Format);
        }
        for (i, member) in self.members.iter().enumerate() {
            PublicKey::from_text(&member.key)?;
            if self.members[..i].iter().any(|m| m.person == member.person) {
                return Err(CryptoError::Format);
            }
        }
        match self.member(&self.signer) {
            Some(signer) if signer.manages && signer.given => Ok(()),
            _ => Err(CryptoError::Format),
        }
    }

    pub fn member(&self, person: &str) -> Option<&RosterMember> {
        self.members.iter().find(|m| m.person == person)
    }
}

/// Checks a vault's rosters, `(text, signature)` from epoch 1 on, and
/// returns them parsed. Epochs run 1, 2, 3 and so on; the vault and the
/// subject stay the same; each roster names the digest of the one before;
/// and each is signed by somebody who kept the vault in the roster before
/// (at epoch 1, by a keeper it names itself), with the key that roster
/// listed.
pub fn read_chain<'a>(
    links: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Chain, CryptoError> {
    let mut rosters: Vec<Roster> = Vec::new();
    let mut digests: Vec<String> = Vec::new();
    for (text, signature) in links {
        let roster = Roster::parse(text)?;
        let expected_epoch = u32::try_from(rosters.len() + 1).map_err(|_| CryptoError::Format)?;
        if roster.epoch != expected_epoch {
            return Err(CryptoError::Format);
        }
        let signer = roster
            .member(&roster.signer)
            .ok_or(CryptoError::Format)?
            .key
            .clone();
        if let (Some(before), Some(digest)) = (rosters.last(), digests.last()) {
            if roster.vault != before.vault
                || roster.subject != before.subject
                || roster.previous != *digest
            {
                return Err(CryptoError::Format);
            }
            match before.member(&roster.signer) {
                Some(keeper) if keeper.manages && keeper.key == signer => {}
                _ => return Err(CryptoError::Open),
            }
        }
        let signature: [u8; 64] = unb64(signature)?
            .try_into()
            .map_err(|_| CryptoError::Format)?;
        PublicKey::from_text(&signer)?
            .verifying_key()?
            .verify_strict(&signed_message(text)?, &Signature::from_bytes(&signature))
            .map_err(|_| CryptoError::Open)?;
        digests.push(digest_of(text)?);
        rosters.push(roster);
    }
    if rosters.is_empty() {
        return Err(CryptoError::Format);
    }
    Ok(Chain { rosters, digests })
}

/// What a roster says about its key without giving it away: hex SHA-256 of
/// the key with the place it is for. A phone takes a key only if this
/// matches the roster, whoever sealed the key.
pub fn key_check(key: &VaultKey, area: u8, vault: &str, epoch: u32) -> Result<String, CryptoError> {
    Ok(hex(&Sha256::digest(ctx(&[
        KEY_CHECK_LABEL,
        vault.as_bytes(),
        &epoch.to_be_bytes(),
        &[area],
        key.as_bytes(),
    ])?)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::hex;

    const VAULT: &str = "00000000000000000000000000000001";

    fn id(byte: u8) -> Identity {
        Identity::from_secret([byte; 32]).unwrap()
    }

    fn member(who: &str, id: &Identity, manages: bool) -> RosterMember {
        RosterMember {
            person: who.to_owned(),
            key: id.public().to_text(),
            manages,
            given: true,
        }
    }

    /// The first roster of the vectors: Ada keeps it, Bea reads.
    fn first() -> Roster {
        Roster {
            v: 1,
            vault: VAULT.to_owned(),
            subject: "ada".to_owned(),
            epoch: 1,
            previous: String::new(),
            key_check: key_check(&VaultKey::from_bytes([0x44; 32]), 3, VAULT, 1).unwrap(),
            signer: "ada".to_owned(),
            members: vec![
                member("ada", &id(0x11), true),
                member("bea", &id(0x22), false),
            ],
        }
    }

    /// The roster after `before`: another epoch, its digest and a signer.
    fn next(before: &str, epoch: u32, signer: &str, members: Vec<RosterMember>) -> Roster {
        Roster {
            epoch,
            previous: digest_of(before).unwrap(),
            signer: signer.to_owned(),
            members,
            ..first()
        }
    }

    fn links(signed: &[(String, String)]) -> Vec<(&str, &str)> {
        signed
            .iter()
            .map(|(t, s)| (t.as_str(), s.as_str()))
            .collect()
    }

    #[test]
    fn the_vectors() {
        let (a, b) = (id(0x11), id(0x22));
        assert_eq!(
            hex(&a.public().as_bytes()[32..]),
            "2293e68c466c0c391829b58f18d22fe0d8d64cef2052f42190495400a0866d4e"
        );
        assert_eq!(
            hex(&b.public().as_bytes()[32..]),
            "d818b1c34aa83d698dae56a2427b4df4d7227af7f3fe76a3d0e73e216308323c"
        );
        assert_eq!(
            a.public().to_text(),
            "e06Qm75__kTEZaIgA31gjuNYl9Me-XLwf3SJLLD3PxMik-aMRmwMORgptY8Y0i_g2NZM7yBS9CGQSVQAoIZtTg"
        );
        assert_eq!(
            b.public().to_text(),
            "D6poTtKIZ7l_Smot7l34zpdOdrcBjj8iocTPJnhXDyDYGLHDSqg9aY2uVqJCe0301yJ69_P-dqPQ5z4hYwgyPA"
        );
        let check = key_check(&VaultKey::from_bytes([0x44; 32]), 3, VAULT, 1).unwrap();
        assert_eq!(
            check,
            "602507170a0012e55f1cf6af809479411ccc8d1e8094f3e3e37c4ef28b0aeff1"
        );
        let (text, signature) = first().sign(&a).unwrap();
        assert_eq!(
            text,
            r#"{"v":1,"vault":"00000000000000000000000000000001","subject":"ada","epoch":1,"previous":"","key_check":"602507170a0012e55f1cf6af809479411ccc8d1e8094f3e3e37c4ef28b0aeff1","signer":"ada","members":[{"person":"ada","key":"e06Qm75__kTEZaIgA31gjuNYl9Me-XLwf3SJLLD3PxMik-aMRmwMORgptY8Y0i_g2NZM7yBS9CGQSVQAoIZtTg","manages":true,"given":true},{"person":"bea","key":"D6poTtKIZ7l_Smot7l34zpdOdrcBjj8iocTPJnhXDyDYGLHDSqg9aY2uVqJCe0301yJ69_P-dqPQ5z4hYwgyPA","manages":false,"given":true}]}"#
        );
        assert_eq!(
            hex(&unb64(&signature).unwrap()),
            "62309a02454a2f02a606352f5d3d396d2247a78e6dfcd2472b5951d6f05ce810b75c60a00b0a1409ea1ac091f4892385c178e767919350a2fc8a678d98dd4902"
        );
        assert_eq!(
            digest_of(&text).unwrap(),
            "1a7b2c45c2d481641afc161eaaacdfc69e4c86370134550d3fb1f3c024ad3b8a"
        );
        let chain = read_chain([(text.as_str(), signature.as_str())]).unwrap();
        assert_eq!(chain.rosters, [first()]);
        assert_eq!(chain.digests, [digest_of(&text).unwrap()]);
    }

    /// Ada signs 1; she adds Cy as a keeper in 2; Cy alone signs 3.
    fn three() -> Vec<(String, String)> {
        let (a, b, c) = (id(0x11), id(0x22), id(0x33));
        let one = first().sign(&a).unwrap();
        let members = vec![
            member("ada", &a, true),
            member("bea", &b, false),
            member("cy", &c, true),
        ];
        let two = next(&one.0, 2, "ada", members.clone()).sign(&a).unwrap();
        let three = next(&two.0, 3, "cy", members).sign(&c).unwrap();
        vec![one, two, three]
    }

    #[test]
    fn a_keeper_added_at_two_signs_three() {
        let signed = three();
        let chain = read_chain(links(&signed)).unwrap();
        assert_eq!(chain.rosters.len(), 3);
        assert_eq!(chain.rosters[2].signer, "cy");
        assert_eq!(chain.digests.len(), 3);
        assert_eq!(chain.rosters[2].previous, chain.digests[1]);
        // Every prefix is a chain too.
        assert_eq!(read_chain(links(&signed[..2])).unwrap().rosters.len(), 2);
    }

    #[test]
    fn nothing_is_not_a_chain() {
        assert!(read_chain([]).is_err());
    }

    #[test]
    fn a_reader_cannot_sign() {
        let (a, b) = (id(0x11), id(0x22));
        let one = first().sign(&a).unwrap();
        // Bea only reads in roster 1, and signs 2 naming herself a keeper.
        let members = vec![member("ada", &a, true), member("bea", &b, true)];
        let two = next(&one.0, 2, "bea", members).sign(&b).unwrap();
        assert_eq!(
            read_chain(links(&[one.clone(), two])).unwrap_err(),
            CryptoError::Open
        );
        // She cannot make herself a keeper of roster 1 either: the signer
        // of roster 1 is named by roster 1, and must keep it.
        let mut own = first();
        own.signer = "bea".to_owned();
        assert_eq!(
            read_chain(links(&[own.sign(&b).unwrap()])).unwrap_err(),
            CryptoError::Format
        );
    }

    #[test]
    fn a_keeper_who_was_removed_cannot_sign_again() {
        let signed = three();
        let (a, b, c) = (id(0x11), id(0x22), id(0x33));
        // Roster 4 keeps Cy as a reader only.
        let readers = vec![
            member("ada", &a, true),
            member("bea", &b, false),
            member("cy", &c, false),
        ];
        let four = next(&signed[2].0, 4, "ada", readers.clone())
            .sign(&a)
            .unwrap();
        let mut all = signed.clone();
        all.push(four.clone());
        assert_eq!(read_chain(links(&all)).unwrap().rosters.len(), 4);
        // Cy signs 5 and lists himself as a keeper: roster 4 says he is not.
        let mut members = readers.clone();
        members[2].manages = true;
        all.push(next(&four.0, 5, "cy", members).sign(&c).unwrap());
        assert_eq!(read_chain(links(&all)).unwrap_err(), CryptoError::Open);
        // Left out of roster 5 altogether, he cannot sign it.
        all.pop();
        all.push(
            next(&four.0, 5, "cy", readers[..2].to_vec())
                .sign(&c)
                .unwrap(),
        );
        assert!(read_chain(links(&all)).is_err());
    }

    #[test]
    fn a_gap_is_refused() {
        let signed = three();
        assert!(read_chain(links(&[signed[0].clone(), signed[2].clone()])).is_err());
        assert!(read_chain(links(&signed[1..])).is_err());
        // The same roster twice is not the next epoch.
        assert!(read_chain(links(&[signed[0].clone(), signed[0].clone()])).is_err());
    }

    #[test]
    fn a_wrong_previous_is_refused() {
        let (a, b) = (id(0x11), id(0x22));
        let one = first().sign(&a).unwrap();
        let mut two = next(&one.0, 2, "ada", first().members);
        two.previous = "0".repeat(64);
        assert!(read_chain(links(&[one.clone(), two.sign(&a).unwrap()])).is_err());
        // A digest of another roster of the same epoch.
        let mut other = first();
        other.members.pop();
        other.members.push(member("cy", &b, false));
        let other = other.sign(&a).unwrap();
        let two = next(&other.0, 2, "ada", first().members).sign(&a).unwrap();
        assert!(read_chain(links(&[one, two])).is_err());
        // Empty at epoch 2, and set at epoch 1.
        let mut two = next("", 2, "ada", first().members);
        two.previous = String::new();
        assert!(Roster::parse(&two.sign(&a).unwrap().0).is_err());
        let mut one = first();
        one.previous = "0".repeat(64);
        assert!(Roster::parse(&one.sign(&a).unwrap().0).is_err());
    }

    #[test]
    fn the_vault_and_the_subject_stay_the_same() {
        let a = id(0x11);
        let one = first().sign(&a).unwrap();
        let mut moved = next(&one.0, 2, "ada", first().members);
        moved.subject = "bea".to_owned();
        assert!(read_chain(links(&[one.clone(), moved.sign(&a).unwrap()])).is_err());
        let mut moved = next(&one.0, 2, "ada", first().members);
        moved.vault = "00000000000000000000000000000002".to_owned();
        assert!(read_chain(links(&[one, moved.sign(&a).unwrap()])).is_err());
    }

    #[test]
    fn a_field_the_format_does_not_know_is_refused() {
        let a = id(0x11);
        let (text, _) = first().sign(&a).unwrap();
        let extra = text.replacen(r#""v":1"#, r#""v":1,"admin":true"#, 1);
        let signature = b64(&a.sign(&signed_message(&extra).unwrap()));
        assert!(Roster::parse(&extra).is_err());
        assert!(read_chain([(extra.as_str(), signature.as_str())]).is_err());
        let extra = text.replacen(r#""given":true"#, r#""given":true,"x":1"#, 1);
        assert!(Roster::parse(&extra).is_err());
        assert!(Roster::parse(&text).is_ok());
    }

    #[test]
    fn a_flipped_bit_in_the_text_or_the_signature_is_refused() {
        let (text, signature) = first().sign(&id(0x11)).unwrap();
        assert!(read_chain([(text.as_str(), signature.as_str())]).is_ok());
        // Flip one bit of each byte of the text that stays valid JSON text.
        for i in 0..text.len() {
            let mut bytes = text.clone().into_bytes();
            bytes[i] ^= 1;
            if let Ok(bad) = String::from_utf8(bytes) {
                assert!(
                    read_chain([(bad.as_str(), signature.as_str())]).is_err(),
                    "text byte {i}"
                );
            }
        }
        let raw = unb64(&signature).unwrap();
        for i in 0..raw.len() * 8 {
            let mut bad = raw.clone();
            bad[i / 8] ^= 1 << (i % 8);
            assert!(
                read_chain([(text.as_str(), b64(&bad).as_str())]).is_err(),
                "signature bit {i}"
            );
        }
        // Signed by somebody else.
        let forged = b64(&id(0x22).sign(&signed_message(&text).unwrap()));
        assert!(read_chain([(text.as_str(), forged.as_str())]).is_err());
        assert!(read_chain([(text.as_str(), "abc")]).is_err());
    }

    #[test]
    fn a_person_twice_is_refused() {
        let a = id(0x11);
        let mut roster = first();
        roster.members.push(member("bea", &id(0x33), true));
        let (text, signature) = roster.sign(&a).unwrap();
        assert!(Roster::parse(&text).is_err());
        assert!(read_chain([(text.as_str(), signature.as_str())]).is_err());
    }

    #[test]
    fn a_signer_whose_key_changed_between_two_rosters_is_refused() {
        let (a, a2) = (id(0x11), id(0x55));
        let one = first().sign(&a).unwrap();
        // Ada signs 2 with a new key, listed in 2 but not in 1.
        let mut members = first().members;
        members[0] = member("ada", &a2, true);
        let two = next(&one.0, 2, "ada", members).sign(&a2).unwrap();
        assert_eq!(
            read_chain(links(&[one.clone(), two])).unwrap_err(),
            CryptoError::Open
        );
        // The old key signing a roster that lists the new one fails the same.
        let mut members = first().members;
        members[0] = member("ada", &a2, true);
        let two = next(&one.0, 2, "ada", members).sign(&a).unwrap();
        assert!(read_chain(links(&[one, two])).is_err());
    }

    #[test]
    fn the_shape_has_limits() {
        let a = id(0x11);
        let sign = |r: &Roster| r.sign(&a).unwrap().0;
        let mut roster = first();
        roster.v = 2;
        assert!(Roster::parse(&sign(&roster)).is_err());
        let mut roster = first();
        roster.key_check = "ABC".to_owned();
        assert!(Roster::parse(&sign(&roster)).is_err());
        let mut roster = first();
        roster.key_check = roster.key_check.to_uppercase();
        assert!(Roster::parse(&sign(&roster)).is_err());
        let mut roster = first();
        roster.members[1].key = "abc".to_owned();
        assert!(Roster::parse(&sign(&roster)).is_err());
        let mut roster = first();
        roster.members.clear();
        assert!(Roster::parse(&sign(&roster)).is_err());
        let mut roster = first();
        for i in 0..MAX_MEMBERS {
            roster
                .members
                .push(member(&format!("p{i}"), &id(0x66), false));
        }
        assert!(Roster::parse(&sign(&roster)).is_err());
        // The signer must be given the key as well as keep the vault.
        let mut roster = first();
        roster.members[0].given = false;
        assert!(Roster::parse(&sign(&roster)).is_err());
        let mut roster = first();
        roster.subject = "x".repeat(MAX_TEXT);
        assert!(Roster::parse(&sign(&roster)).is_err());
        assert!(Roster::parse("").is_err());
    }

    #[test]
    fn a_key_whose_signing_half_is_no_point_fails_when_verifying() {
        let a = id(0x11);
        let mut bad = *a.public().as_bytes();
        // y = 2 is not on the curve.
        bad[32..].fill(0);
        bad[32] = 2;
        let mut roster = first();
        roster.members[0].key = PublicKey::from_bytes(bad).to_text();
        let signed = roster.sign(&a).unwrap();
        assert!(Roster::parse(&signed.0).is_ok());
        assert!(read_chain(links(&[signed])).is_err());
    }

    #[test]
    fn a_key_check_belongs_to_one_key_place_and_area() {
        let key = VaultKey::from_bytes([0x44; 32]);
        let base = key_check(&key, 3, VAULT, 1).unwrap();
        assert_ne!(
            base,
            key_check(&VaultKey::from_bytes([0x45; 32]), 3, VAULT, 1).unwrap()
        );
        assert_ne!(base, key_check(&key, 2, VAULT, 1).unwrap());
        assert_ne!(base, key_check(&key, 3, VAULT, 2).unwrap());
        assert_ne!(
            base,
            key_check(&key, 3, "00000000000000000000000000000002", 1).unwrap()
        );
    }
}
