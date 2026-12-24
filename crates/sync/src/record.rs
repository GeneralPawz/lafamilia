//! Records and the operations that change them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Stamp;

/// What an operation does to its record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Change {
    /// Gives one field a value. `null` empties the field.
    Set { field: String, value: Value },
    /// Deletes the record: everything written before this moment is gone.
    /// A field set later brings the record back with that field alone.
    Delete,
}

/// One edit, as devices and server pass it on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Op {
    /// The record, by the id its creator gave it.
    pub record: String,
    pub stamp: Stamp,
    #[serde(flatten)]
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Field {
    value: Value,
    stamp: Stamp,
}

/// A record as the merge of every operation seen so far.
///
/// Applying operations is commutative and idempotent: the record depends on
/// which operations it has seen, not on their order or number.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    fields: BTreeMap<String, Field>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deleted: Option<Stamp>,
}

impl Record {
    /// Merges one operation in. Says whether the record changed; an
    /// operation that is older than what the record holds changes nothing.
    pub fn apply(&mut self, stamp: Stamp, change: &Change) -> bool {
        match change {
            Change::Set { field, value } => match self.fields.get_mut(field) {
                Some(held) if held.stamp >= stamp => false,
                Some(held) => {
                    *held = Field {
                        value: value.clone(),
                        stamp,
                    };
                    true
                }
                None => {
                    self.fields.insert(
                        field.clone(),
                        Field {
                            value: value.clone(),
                            stamp,
                        },
                    );
                    true
                }
            },
            Change::Delete => {
                if self.deleted.is_some_and(|held| held >= stamp) {
                    return false;
                }
                self.deleted = Some(stamp);
                true
            }
        }
    }

    /// Merges another copy of the record in.
    pub fn merge(&mut self, other: &Record) {
        for (name, field) in &other.fields {
            self.apply(
                field.stamp,
                &Change::Set {
                    field: name.clone(),
                    value: field.value.clone(),
                },
            );
        }
        if let Some(stamp) = other.deleted {
            self.apply(stamp, &Change::Delete);
        }
    }

    /// The value of a field, unless it is empty or was deleted.
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.live()
            .find(|(name, _)| *name == field)
            .map(|(_, value)| value)
    }

    /// The fields that have a value, by name.
    pub fn live(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.live_at().map(|(name, value, _)| (name, value))
    }

    /// The fields that have a value, by name, with the stamp of each.
    pub fn live_at(&self) -> impl Iterator<Item = (&str, &Value, Stamp)> {
        self.fields
            .iter()
            .filter(|(_, field)| {
                !field.value.is_null() && self.deleted.is_none_or(|deleted| field.stamp > deleted)
            })
            .map(|(name, field)| (name.as_str(), &field.value, field.stamp))
    }

    /// Every field with its stamp, live or not, and the deletion under the
    /// empty name. Two records with the same versions hold the same
    /// operations, so it tells whether something read from a record is
    /// still current.
    pub fn versions(&self) -> Vec<(String, Stamp)> {
        let deleted = self.deleted.map(|stamp| (String::new(), stamp));
        deleted
            .into_iter()
            .chain(
                self.fields
                    .iter()
                    .map(|(name, field)| (name.clone(), field.stamp)),
            )
            .collect()
    }

    /// Whether nothing of the record is left to show.
    pub fn is_gone(&self) -> bool {
        self.live().next().is_none()
    }

    /// Gives the edit made at `old` another stamp, as if it had been made
    /// then: for a device whose clock was wrong. An edit is stamped once and
    /// only once, so nothing else changes.
    pub fn restamp(&mut self, old: Stamp, new: Stamp) {
        for field in self.fields.values_mut() {
            if field.stamp == old {
                field.stamp = new;
            }
        }
        if self.deleted == Some(old) {
            self.deleted = Some(new);
        }
    }

    /// Like [`Record::restamp`], and the field the edit set gets another
    /// value too: for a sealed field that was sealed again with the new
    /// stamp inside.
    pub fn restamp_with(&mut self, old: Stamp, new: Stamp, field: &str, value: Value) {
        self.restamp(old, new);
        if let Some(held) = self.fields.get_mut(field)
            && held.stamp == new
        {
            held.value = value;
        }
    }

    /// The operations of `device` that the record is made of, by stamp: its
    /// fields (also emptied ones) and its deletion. Sending them again to
    /// somebody who has them changes nothing.
    pub fn ops_of(&self, device: u64) -> Vec<(Stamp, Change)> {
        let mut ops: Vec<(Stamp, Change)> = self
            .fields
            .iter()
            .filter(|(_, field)| field.stamp.device == device)
            .map(|(name, field)| {
                (
                    field.stamp,
                    Change::Set {
                        field: name.clone(),
                        value: field.value.clone(),
                    },
                )
            })
            .collect();
        if let Some(stamp) = self.deleted.filter(|stamp| stamp.device == device) {
            ops.push((stamp, Change::Delete));
        }
        ops.sort_by_key(|(stamp, _)| *stamp);
        ops
    }

    /// The operations of every device that the record is made of, by stamp.
    pub fn all_ops(&self) -> Vec<(Stamp, Change)> {
        let devices: std::collections::BTreeSet<u64> = self
            .versions()
            .into_iter()
            .map(|(_, stamp)| stamp.device)
            .collect();
        let mut ops: Vec<(Stamp, Change)> = devices
            .into_iter()
            .flat_map(|device| self.ops_of(device))
            .collect();
        ops.sort_by_key(|(stamp, _)| *stamp);
        ops
    }

    /// The latest stamp the record has seen.
    pub fn latest(&self) -> Option<Stamp> {
        self.fields
            .values()
            .map(|field| field.stamp)
            .chain(self.deleted)
            .max()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_record_gives_the_operations_of_one_device() {
        let (one, two) = (at(10, 1), at(20, 2));
        let mut record = Record::default();
        let set = |field: &str, value: Value| Change::Set {
            field: field.to_owned(),
            value,
        };
        record.apply(one, &set("a", json!("x")));
        record.apply(at(15, 1), &set("b", Value::Null));
        record.apply(two, &set("c", json!("y")));
        record.apply(at(30, 1), &Change::Delete);
        let own = record.ops_of(1);
        assert_eq!(
            own,
            vec![
                (one, set("a", json!("x"))),
                (at(15, 1), set("b", Value::Null)),
                (at(30, 1), Change::Delete),
            ]
        );
        // Applying them to an empty record gives the same record for them.
        let mut again = Record::default();
        for (stamp, change) in &own {
            again.apply(*stamp, change);
        }
        assert_eq!(again.ops_of(1), own);
        assert_eq!(record.ops_of(2), vec![(two, set("c", json!("y")))]);
    }

    fn at(millis: u64, device: u64) -> Stamp {
        Stamp {
            millis,
            counter: 0,
            device,
        }
    }

    fn set(field: &str, value: Value) -> Change {
        Change::Set {
            field: field.to_owned(),
            value,
        }
    }

    #[test]
    fn the_later_edit_of_a_field_wins_and_other_fields_are_kept() {
        let mut record = Record::default();
        assert!(record.apply(at(10, 1), &set("title", json!("Take out the bins"))));
        assert!(record.apply(at(12, 2), &set("done", json!(true))));
        assert!(record.apply(at(11, 2), &set("title", json!("Take out the rubbish"))));
        assert!(!record.apply(at(9, 3), &set("title", json!("an older idea"))));
        assert_eq!(record.get("title"), Some(&json!("Take out the rubbish")));
        assert_eq!(record.get("done"), Some(&json!(true)));
    }

    #[test]
    fn at_the_same_instant_the_device_decides() {
        let (mut a, mut b) = (Record::default(), Record::default());
        let one = (at(10, 1), set("title", json!("one")));
        let two = (at(10, 2), set("title", json!("two")));
        a.apply(one.0, &one.1);
        a.apply(two.0, &two.1);
        b.apply(two.0, &two.1);
        b.apply(one.0, &one.1);
        assert_eq!(a, b);
        assert_eq!(a.get("title"), Some(&json!("two")));
    }

    #[test]
    fn deleting_removes_what_was_before_and_spares_what_comes_after() {
        let mut record = Record::default();
        record.apply(at(10, 1), &set("title", json!("Old")));
        record.apply(at(20, 1), &Change::Delete);
        assert!(record.is_gone());
        // An edit from before the deletion, arriving late, stays deleted.
        record.apply(at(15, 2), &set("note", json!("late")));
        assert!(record.is_gone());
        record.apply(at(25, 2), &set("title", json!("New")));
        assert_eq!(
            record.live().collect::<Vec<_>>(),
            [("title", &json!("New"))]
        );
    }

    #[test]
    fn restamping_moves_one_edit_and_swaps_the_value_of_the_field_it_set() {
        let mut record = Record::default();
        record.apply(at(900, 1), &set("a", json!("sealed a")));
        record.apply(at(10, 1), &set("b", json!("sealed b")));
        record.restamp_with(at(900, 1), at(20, 1), "a", json!("sealed again"));
        assert_eq!(record.get("a"), Some(&json!("sealed again")));
        assert_eq!(record.get("b"), Some(&json!("sealed b")));
        assert_eq!(record.latest(), Some(at(20, 1)));
        // A field that another edit has since replaced keeps its value.
        record.apply(at(30, 2), &set("a", json!("newer")));
        record.restamp_with(at(20, 1), at(25, 1), "a", json!("stale"));
        assert_eq!(record.get("a"), Some(&json!("newer")));
        // A deletion is moved too.
        record.apply(at(800, 1), &Change::Delete);
        record.restamp_with(at(800, 1), at(40, 1), "a", json!("unused"));
        assert_eq!(record.latest(), Some(at(40, 1)));
    }

    #[test]
    fn null_empties_a_field() {
        let mut record = Record::default();
        record.apply(at(10, 1), &set("note", json!("x")));
        record.apply(at(11, 1), &set("note", Value::Null));
        assert_eq!(record.get("note"), None);
        assert!(record.is_gone());
        assert_eq!(record.latest(), Some(at(11, 1)));
    }

    #[test]
    fn versions_list_every_field_and_the_deletion() {
        let mut record = Record::default();
        assert!(record.versions().is_empty());
        record.apply(at(10, 1), &set("title", json!("Old")));
        record.apply(at(11, 1), &set("note", Value::Null));
        record.apply(at(12, 1), &Change::Delete);
        assert!(record.is_gone());
        assert_eq!(
            record.versions(),
            [
                (String::new(), at(12, 1)),
                ("note".to_owned(), at(11, 1)),
                ("title".to_owned(), at(10, 1)),
            ]
        );
        // Only what is live comes with its stamp.
        record.apply(at(13, 2), &set("title", json!("New")));
        assert_eq!(
            record.live_at().collect::<Vec<_>>(),
            [("title", &json!("New"), at(13, 2))]
        );
    }

    #[test]
    fn an_operation_reads_as_one_flat_object() {
        let op = Op {
            record: "r1".to_owned(),
            stamp: at(255, 1),
            change: set("title", json!("Hi")),
        };
        let text = serde_json::to_string(&op).unwrap();
        assert_eq!(
            text,
            r#"{"record":"r1","stamp":"0000000000ff-00000000-0000000000000001","op":"set","field":"title","value":"Hi"}"#
        );
        assert_eq!(serde_json::from_str::<Op>(&text).unwrap(), op);
    }
}
