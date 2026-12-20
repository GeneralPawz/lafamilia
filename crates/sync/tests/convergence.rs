//! The promise of the merge, tried on random edits: devices that have seen
//! the same operations show the same record, in whatever order and however
//! often the operations reached them.

use lafamilia_sync::{Change, Clock, Record, Stamp};
use proptest::prelude::*;
use serde_json::{Value, json};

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

/// Edits by three devices whose wall clocks disagree, each stamped by its
/// own clock.
fn history() -> impl Strategy<Value = Vec<(Stamp, Change)>> {
    prop::collection::vec((0..3u64, 0..50u64, change()), 0..40).prop_map(|edits| {
        let mut clocks = [Clock::new(0), Clock::new(1), Clock::new(2)];
        edits
            .into_iter()
            .map(|(device, now, change)| (clocks[device as usize].tick(now), change))
            .collect()
    })
}

fn replay(ops: &[(Stamp, Change)]) -> Record {
    let mut record = Record::default();
    for (stamp, change) in ops {
        record.apply(*stamp, change);
    }
    record
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2000))]

    #[test]
    fn the_order_of_arrival_does_not_matter((ops, shuffled) in history().prop_flat_map(|ops| {
        let shuffled = Just(ops.clone()).prop_shuffle();
        (Just(ops), shuffled)
    })) {
        prop_assert_eq!(replay(&ops), replay(&shuffled));
    }

    #[test]
    fn seeing_an_operation_again_changes_nothing(ops in history(), again in prop::collection::vec(any::<prop::sample::Index>(), 0..20)) {
        let mut record = replay(&ops);
        let before = record.clone();
        for index in again.iter().filter(|_| !ops.is_empty()) {
            let (stamp, change) = index.get(&ops);
            prop_assert!(!record.apply(*stamp, change));
        }
        prop_assert_eq!(record, before);
    }

    #[test]
    fn devices_that_exchange_their_copies_agree(ops in history(), split in any::<prop::sample::Index>()) {
        // Two devices each saw a part of the history, with an overlap.
        let cut = split.index(ops.len() + 1);
        let mut left = replay(&ops[..cut]);
        let mut right = replay(&ops[cut.saturating_sub(3)..]);
        let (l, r) = (left.clone(), right.clone());
        left.merge(&r);
        right.merge(&l);
        prop_assert_eq!(&left, &right);
        prop_assert_eq!(left, replay(&ops));
    }

    #[test]
    fn a_stamp_survives_being_written_down(millis in 0..(1u64 << 48), counter: u32, device: u64) {
        let stamp = Stamp { millis, counter, device };
        prop_assert_eq!(stamp.to_string().parse::<Stamp>().unwrap(), stamp);
        prop_assert_eq!(serde_json::from_value::<Stamp>(json!(stamp.to_string())).unwrap(), stamp);
    }
}
