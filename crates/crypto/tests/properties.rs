//! What must hold for every input, not just the fixed vectors.

use lafamilia_crypto::*;
use lafamilia_sync::{Change, Clock, Record, Stamp};
use proptest::prelude::*;
use serde_json::Value;

const ALPHABET: &[u8] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

fn place<'a>(vault: &'a str, record: &'a str, slot: &'a str, epoch: u32) -> EntryPlace<'a> {
    EntryPlace {
        vault,
        record,
        slot,
        epoch,
    }
}

fn gplace<'a>(vault: &'a str, epoch: u32, who: &'a str) -> GrantPlace<'a> {
    GrantPlace {
        vault,
        epoch,
        subject: who,
        sender: "ada",
        recipient: "bea",
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn an_entry_round_trips_and_its_length_is_its_class(
        plain in prop::collection::vec(any::<u8>(), 0..3000),
        epoch in any::<u32>(),
    ) {
        let key = VaultKey::generate().unwrap();
        let at = place("v", "r", "s", epoch);
        let sealed = seal_entry(&key, &at, &plain).unwrap();
        let class = [1024usize, 2048, 4096].into_iter().find(|c| plain.len() < *c).unwrap();
        prop_assert_eq!(sealed.len(), 1 + 4 + 24 + class + 16);
        prop_assert_eq!(looks_like_entry(&sealed), Some(epoch));
        prop_assert_eq!(&**open_entry(&key, &at, &sealed).unwrap(), &plain);
    }

    #[test]
    fn a_flipped_bit_or_a_changed_place_fails_an_entry(
        plain in prop::collection::vec(any::<u8>(), 0..64),
        bit in 0usize..(8 * 1069),
    ) {
        let key = VaultKey::generate().unwrap();
        let at = place("v", "r", "s", 1);
        let sealed = seal_entry(&key, &at, &plain).unwrap();
        let mut bad = sealed.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        prop_assert!(open_entry(&key, &at, &bad).is_err());
        for other in [
            place("w", "r", "s", 1),
            place("v", "q", "s", 1),
            place("v", "r", "t", 1),
            place("v", "r", "s", 2),
        ] {
            prop_assert!(open_entry(&key, &other, &sealed).is_err());
        }
        prop_assert!(open_entry(&VaultKey::generate().unwrap(), &at, &sealed).is_err());
    }

    #[test]
    fn a_grant_round_trips_and_fails_when_anything_changes(
        area in any::<u8>(),
        bit in 0usize..(8 * 82),
    ) {
        let (a, b) = (Identity::generate().unwrap(), Identity::generate().unwrap());
        let key = VaultKey::generate().unwrap();
        let at = gplace("v", 4, "ada");
        let sealed = seal_grant(&key, area, &at, &a, b.public()).unwrap();
        let (got_area, got) = open_grant(&sealed, &at, &b, a.public()).unwrap();
        prop_assert_eq!((got_area, got), (area, key));
        let mut bad = sealed.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        prop_assert!(open_grant(&bad, &at, &b, a.public()).is_err());
        for other in [gplace("w", 4, "ada"), gplace("v", 5, "ada"), gplace("v", 4, "bea")] {
            prop_assert!(open_grant(&sealed, &other, &b, a.public()).is_err());
        }
        prop_assert!(open_grant(&sealed, &at, &a, a.public()).is_err());
    }

    #[test]
    fn a_previous_box_and_an_identity_box_fail_on_any_change(
        bit in 0usize..(8 * 73),
        epoch in 2u32..1000,
    ) {
        let (new, old) = (VaultKey::generate().unwrap(), VaultKey::generate().unwrap());
        let sealed = seal_previous(&new, &old, "v", epoch).unwrap();
        prop_assert!(open_previous(&new, "v", epoch, &sealed).unwrap() == old);
        prop_assert!(open_previous(&new, "v", epoch + 1, &sealed).is_err());
        prop_assert!(open_previous(&new, "w", epoch, &sealed).is_err());
        let mut bad = sealed.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        prop_assert!(open_previous(&new, "v", epoch, &bad).is_err());

        let (r, id) = (RecoveryKey::generate().unwrap(), Identity::generate().unwrap());
        let sealed = seal_identity(&r, "ada", &id).unwrap();
        let back = open_identity(&r, "ada", id.public(), &sealed).unwrap();
        prop_assert_eq!(back.secret(), id.secret());
        let mut bad = sealed.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        prop_assert!(open_identity(&r, "ada", id.public(), &bad).is_err());
        prop_assert!(open_identity(&r, "bea", id.public(), &sealed).is_err());
    }

    #[test]
    fn a_link_payload_round_trips_and_fails_when_changed(
        payload in prop::collection::vec(any::<u8>(), 0..2000),
        bit in 0usize..(8 * 100),
    ) {
        let offer = LinkOffer::new().unwrap();
        let target = LinkTarget::parse(&offer.text()).unwrap();
        let sealed = target.seal("ada", &payload).unwrap();
        let class = if payload.len() < 1024 { 1024 } else { 2048 };
        prop_assert_eq!(sealed.len(), 1 + 32 + class + 16);
        prop_assert_eq!(&**offer.open("ada", &sealed).unwrap(), &payload);
        let mut bad = sealed.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        prop_assert!(offer.open("ada", &bad).is_err());
        prop_assert!(offer.open("bea", &sealed).is_err());
    }

    #[test]
    fn a_recovery_text_survives_case_spacing_and_lookalikes(
        seed in any::<u8>(),
        lower in any::<bool>(),
    ) {
        let key = RecoveryKey::generate().unwrap();
        let text = key.to_text();
        let mut typed = text.replace('-', if seed % 2 == 0 { " " } else { "" });
        typed = typed.replace('1', if seed % 3 == 0 { "l" } else { "I" });
        typed = typed.replace('0', "o");
        if lower {
            typed = typed.to_lowercase();
        }
        let parsed = RecoveryKey::parse(&typed).unwrap();
        let again = parsed.to_text();
        prop_assert_eq!(again.as_str(), text.as_str());
    }

    #[test]
    fn one_wrong_character_is_refused(at in 0usize..32, shift in 1usize..32) {
        let key = RecoveryKey::generate().unwrap();
        let mut chars: Vec<u8> = key.to_text().bytes().filter(|c| *c != b'-').collect();
        let old = ALPHABET.iter().position(|c| *c == chars[at]).unwrap();
        chars[at] = ALPHABET[(old + shift) % 32];
        let text = String::from_utf8(chars).unwrap();
        prop_assert!(RecoveryKey::parse(&text).is_err());
    }

    #[test]
    fn nothing_that_reads_bytes_panics(
        bytes in prop::collection::vec(any::<u8>(), 0..1200),
        text in ".{0,200}",
    ) {
        let (a, key) = (Identity::generate().unwrap(), VaultKey::generate().unwrap());
        let (r, offer) = (RecoveryKey::generate().unwrap(), LinkOffer::new().unwrap());
        let _ = entry_epoch(&bytes);
        let _ = looks_like_entry(&bytes);
        let _ = open_entry(&key, &place("v", "r", "s", 1), &bytes);
        let _ = open_grant(&bytes, &gplace("v", 1, "ada"), &a, a.public());
        let _ = open_previous(&key, "v", 2, &bytes);
        let _ = open_identity(&r, "ada", a.public(), &bytes);
        let _ = offer.open("ada", &bytes);
        let _ = LinkTarget::parse(&text);
        let _ = read_verify_text(&text);
        let _ = RecoveryKey::parse(&text);
        let _ = PublicKey::from_text(&text);
        // Shaped like the real thing, with the right version byte and length.
        for len in [73, 82, 1069, 1073] {
            let mut shaped = bytes.clone();
            shaped.resize(len, 0);
            shaped[0] = 1;
            let _ = open_entry(&key, &place("v", "r", "s", 1), &shaped);
            let _ = open_grant(&shaped, &gplace("v", 1, "ada"), &a, a.public());
            let _ = open_previous(&key, "v", 2, &shaped);
            let _ = open_identity(&r, "ada", a.public(), &shaped);
            let _ = offer.open("ada", &shaped);
        }
    }
}

/// Edits by three devices, each read-merge-write into its own slot, end in
/// the record that plain merging of the same edits gives.
fn change() -> impl Strategy<Value = Change> {
    let field = prop_oneof![Just("title"), Just("done"), Just("note")];
    let value = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::from),
        "[a-c]{0,2}".prop_map(Value::from)
    ];
    prop_oneof![
        8 => (field, value).prop_map(|(field, value)| Change::Set { field: field.to_owned(), value }),
        1 => Just(Change::Delete),
    ]
}

fn read_all(key: &VaultKey, slots: &[Option<Vec<u8>>]) -> Record {
    let mut merged = Record::default();
    for (device, slot) in slots.iter().enumerate() {
        let Some(sealed) = slot else { continue };
        let name = format!("{device:016x}");
        let plain = open_entry(key, &place("v", "r", &name, 1), sealed).unwrap();
        merged.merge(&serde_json::from_slice(&plain).unwrap());
    }
    merged
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn slots_merge_like_plain_records(
        edits in prop::collection::vec((0..3usize, 0..50u64, change()), 0..24)
    ) {
        let key = VaultKey::generate().unwrap();
        let mut clocks = [Clock::new(0), Clock::new(1), Clock::new(2)];
        let mut slots: Vec<Option<Vec<u8>>> = vec![None; 3];
        let mut plain = Record::default();
        for (device, now, change) in edits {
            let stamp: Stamp = clocks[device].tick(now);
            plain.apply(stamp, &change);
            let mut view = read_all(&key, &slots);
            view.apply(stamp, &change);
            let name = format!("{device:016x}");
            let json = serde_json::to_vec(&view).unwrap();
            slots[device] = Some(seal_entry(&key, &place("v", "r", &name, 1), &json).unwrap());
        }
        prop_assert_eq!(read_all(&key, &slots), plain);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn a_signed_roster_reads_back_and_a_changed_one_does_not(
        readers in 0..5usize,
        subject in "[a-z]{1,12}",
        flip in any::<prop::sample::Index>(),
    ) {
        let keeper = Identity::generate().unwrap();
        let mut members = vec![RosterMember {
            person: "keeper".to_owned(),
            key: keeper.public().to_text(),
            manages: true,
            given: true,
        }];
        for i in 0..readers {
            members.push(RosterMember {
                person: format!("reader{i}"),
                key: Identity::generate().unwrap().public().to_text(),
                manages: false,
                given: i % 2 == 0,
            });
        }
        let vault = "00000000000000000000000000000001";
        let roster = Roster {
            v: 1,
            vault: vault.to_owned(),
            subject,
            epoch: 1,
            previous: String::new(),
            key_check: key_check(&VaultKey::generate().unwrap(), 1, vault, 1).unwrap(),
            signer: "keeper".to_owned(),
            members,
        };
        let (text, signature) = roster.sign(&keeper).unwrap();
        let chain = read_chain([(text.as_str(), signature.as_str())]).unwrap();
        prop_assert_eq!(&chain.rosters, &[roster]);
        let mut bytes = text.clone().into_bytes();
        let at = flip.index(bytes.len());
        bytes[at] ^= 1;
        if let Ok(bad) = String::from_utf8(bytes) {
            prop_assert!(read_chain([(bad.as_str(), signature.as_str())]).is_err());
        }
    }
}
