//! The fixed vectors of docs/health-vaults.md section 8, made by an
//! independent implementation. They are never adjusted to fit the code.

use hpke::{Deserializable, OpModeR, setup_receiver};
use sha2::{Digest, Sha256};

use crate::context::{b64, hex};
use crate::entry::seal_entry_with;
use crate::grant::{SuiteAead, SuiteKdf, seal_previous_with};
use crate::keys::{Kem, SealKey};
use crate::recovery::seal_identity_with;
use crate::{
    EntryPlace, GrantPlace, Identity, LinkOffer, RecoveryKey, VaultKey, open_entry, open_grant,
    open_identity, open_previous,
};

const VAULT: &str = "00000000000000000000000000000001";
const RECORD: &str = "00000000000000000000000000000002";
const SLOT: &str = "00000000000000ff";

fn unhex(text: &str) -> Vec<u8> {
    let text: String = text.split_whitespace().collect();
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn nonce() -> [u8; 24] {
    std::array::from_fn(|i| i as u8)
}

fn id(byte: u8) -> Identity {
    Identity::from_secret([byte; 32]).unwrap()
}

fn key(byte: u8) -> VaultKey {
    VaultKey::from_bytes([byte; 32])
}

#[test]
fn the_public_keys() {
    // The X25519 half is what the keys were before the signing key.
    assert_eq!(
        hex(&id(0x11).public().as_bytes()[..32]),
        "7b4e909bbe7ffe44c465a220037d608ee35897d31ef972f07f74892cb0f73f13"
    );
    assert_eq!(
        hex(&id(0x22).public().as_bytes()[..32]),
        "0faa684ed28867b97f4a6a2dee5df8ce974e76b7018e3f22a1c4cf2678570f20"
    );
    assert_eq!(
        hex(&id(0x33).public().as_bytes()[..32]),
        "7b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b14"
    );
}

#[test]
fn the_entry() {
    let at = EntryPlace {
        vault: VAULT,
        record: RECORD,
        slot: SLOT,
        epoch: 1,
    };
    let sealed = seal_entry_with(&key(0x44), &at, br#"{"fields":{}}"#, nonce()).unwrap();
    assert_eq!(sealed.len(), 1069);
    assert_eq!(
        hex(&Sha256::digest(&sealed)),
        "bad8e9b008ffbf6ce1ab085eb1ee5a3e51a7b190cb53a8b8f564126ddc05e113"
    );
    assert_eq!(
        *open_entry(&key(0x44), &at, &sealed).unwrap(),
        br#"{"fields":{}}"#
    );
}

#[test]
fn the_previous_key() {
    let expected = unhex(
        "01000102030405060708090a0b0c0d0e0f10111213141516170325fd52012a3807806f679302d87e6f6865b79e7b2479e93b74d0830c0fb1a896454b62854711eea00af50ac67f634e",
    );
    let sealed = seal_previous_with(&key(0x55), &key(0x44), VAULT, 2, nonce()).unwrap();
    assert_eq!(sealed, expected);
    assert_eq!(
        open_previous(&key(0x55), VAULT, 2, &expected).unwrap(),
        key(0x44)
    );
}

#[test]
fn the_grant() {
    let sealed = unhex(
        "017b0d47d93427f8311160781c7c733fd89f88970aef490d8aa0ee19a4cb8a1b14d21cfd41199051c35612d43e5823bc4a516570c186bedf72d35a550430c65654804092a353ecb4af4b67c2e08b6a920d3b",
    );
    let at = GrantPlace {
        vault: VAULT,
        epoch: 1,
        subject: "ada",
        sender: "ada",
        recipient: "bea",
    };
    let (area, opened) = open_grant(&sealed, &at, &id(0x22), id(0x11).public()).unwrap();
    assert_eq!(area, 3);
    assert_eq!(opened, key(0x44));
}

fn recovery() -> RecoveryKey {
    RecoveryKey::from_bytes(std::array::from_fn(|i| i as u8))
}

#[test]
fn the_recovery_key_and_its_wrap_key() {
    const TEXT: &str = "000G-40R4-0M30-E209-185G-R38E-1YTW-4545";
    assert_eq!(recovery().to_text().as_str(), TEXT);
    let parsed = RecoveryKey::parse(TEXT).unwrap();
    assert_eq!(
        hex(parsed.wrap_key("ada").unwrap().as_slice()),
        "ce023bc4f7117b52e652a265a0eb0a5e67d1e23cd31725275b833c87990e0269"
    );
}

#[test]
fn the_identity_box() {
    let expected = unhex(
        "01000102030405060708090a0b0c0d0e0f10111213141516178e7dad51e7e327a4f0c772f6aa2e907729d1b945a14981520a6edf23717ec2e05caa334b8689e8e586b534c3019a03ef",
    );
    let a = id(0x11);
    assert_eq!(
        seal_identity_with(&recovery(), "ada", &a, nonce()).unwrap(),
        expected
    );
    let opened = open_identity(&recovery(), "ada", a.public(), &expected).unwrap();
    assert_eq!(opened.secret(), a.secret());
}

#[test]
fn the_link_id() {
    assert_eq!(
        LinkOffer::from_identity(id(0x33)).id().unwrap(),
        "55edbaf57aae4ed6ec150e340b5113e7b85f9e5a564a724b24cf77409fd3733f"
    );
}

/// RFC 9180 A.2.1 (Base) and A.2.3 (Auth): the first ciphertext of each,
/// opened through the suite types the crate uses.
#[test]
fn rfc_9180_a_2_1_and_a_2_3() {
    let info = unhex("4f6465206f6e2061204772656369616e2055726e");
    let pt = unhex("4265617574792069732074727574682c20747275746820626561757479");
    let aad = unhex("436f756e742d30");

    // A.2.1, Base mode.
    let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(&unhex(
        "8057991eef8f1f1af18f4a9491d16a1ce333f695d4db8e38da75975c4478e0fb",
    ))
    .unwrap();
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(&unhex(
        "1afa08d3dec047a643885163f1180476fa7ddb54c6a8029ea33f95796bf2ac4a",
    ))
    .unwrap();
    let mut ctx =
        setup_receiver::<SuiteAead, SuiteKdf, Kem>(&OpModeR::Base, &sk, &enc, &info).unwrap();
    let ct = unhex(
        "1c5250d8034ec2b784ba2cfd69dbdb8af406cfe3ff938e131f0def8c8b60b4db21993c62ce81883d2dd1b51a28",
    );
    assert_eq!(ctx.open(&ct, &aad).unwrap(), pt);

    // A.2.3, Auth mode.
    let sk = <Kem as hpke::Kem>::PrivateKey::from_bytes(&unhex(
        "3ca22a6d1cda1bb9480949ec5329d3bf0b080ca4c45879c95eddb55c70b80b82",
    ))
    .unwrap();
    let enc = <Kem as hpke::Kem>::EncappedKey::from_bytes(&unhex(
        "f7674cc8cd7baa5872d1f33dbaffe3314239f6197ddf5ded1746760bfc847e0e",
    ))
    .unwrap();
    let sender = SealKey::from_text(&b64(&unhex(
        "f0f4f9e96c54aeed3f323de8534fffd7e0577e4ce269896716bcb95643c8712b",
    )))
    .unwrap();
    let mode = OpModeR::Auth(sender.to_hpke().unwrap());
    let mut ctx = setup_receiver::<SuiteAead, SuiteKdf, Kem>(&mode, &sk, &enc, &info).unwrap();
    let ct = unhex(
        "ab1a13c9d4f01a87ec3440dbd756e2677bd2ecf9df0ce7ed73869b98e00c09be111cb9fdf077347aeb88e61bdf",
    );
    assert_eq!(ctx.open(&ct, &aad).unwrap(), pt);
}
