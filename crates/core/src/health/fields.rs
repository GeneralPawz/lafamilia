//! What the fitness, illness and cycle modules share: opening the vault of an
//! area, reading the fields of a record without trusting them, and checking
//! what goes in.
//!
//! Records are `VaultEntry`s: a `kind` and plain fields. A record that is
//! malformed (a field of the wrong type, a day that is none, a kind this
//! version does not know) is left out of a list; it never fails the list.

use lafamilia_model::{Day, Time, local_day};
use serde_json::Value;

use super::{
    HealthArea, HealthProblem, HealthState, Session, Stored, VaultEntry, VaultHandle, keys, problem,
};
use crate::{Core, CoreError};

pub(super) const MS_PER_DAY: i64 = 86_400_000;
/// The last moment of 9999-12-31, the end of what a day can hold.
const MAX_MS: i64 = 253_402_300_799_999;
/// The longest range a list covers, in days.
pub(super) const MAX_RANGE_DAYS: i64 = 400;
pub(super) const MAX_NAME: usize = 80;
pub(super) const MAX_NOTE: usize = 500;
pub(super) const MAX_SOURCE: usize = 128;
/// The most people, times or symptoms a list field holds.
pub(super) const MAX_LIST: usize = 24;

pub(super) fn invalid(reason: impl Into<String>) -> CoreError {
    CoreError::Invalid {
        reason: reason.into(),
    }
}

pub(super) fn no_such(what: &str) -> CoreError {
    invalid(format!("there is no such {what}"))
}

pub(super) fn day_of(text: &str, what: &str) -> Result<Day, CoreError> {
    text.trim()
        .parse()
        .map_err(|_| invalid(format!("{what} is a day written YYYY-MM-DD")))
}

/// A day, or none when the text is empty.
pub(super) fn day_or_none(text: &str, what: &str) -> Result<String, CoreError> {
    match text.trim() {
        "" => Ok(String::new()),
        day => Ok(day_of(day, what)?.to_string()),
    }
}

/// A time of day as `HH:MM`.
pub(super) fn time_of(text: &str, what: &str) -> Result<String, CoreError> {
    text.trim()
        .parse::<Time>()
        .map(|time| time.to_string())
        .map_err(|_| invalid(format!("{what} is a time written HH:MM")))
}

/// Text as a person typed it: trimmed, at most `most` characters, no
/// control characters but line breaks.
pub(super) fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most || text.chars().any(|c| c.is_control() && c != '\n') {
        return Err(invalid(format!(
            "{what} has at most {most} characters and no control characters"
        )));
    }
    Ok(text.to_owned())
}

/// A name that must be there.
pub(super) fn name_of(text: &str, what: &str) -> Result<String, CoreError> {
    let name = short(text, MAX_NAME, what)?;
    if name.is_empty() {
        return Err(invalid(format!("{what} must not be empty")));
    }
    Ok(name)
}

/// A moment in milliseconds since 1970.
pub(super) fn moment(ms: i64, what: &str) -> Result<i64, CoreError> {
    if (0..=MAX_MS).contains(&ms) {
        Ok(ms)
    } else {
        Err(invalid(format!(
            "{what} is a moment in milliseconds since 1970"
        )))
    }
}

/// A number within `least..=most`.
pub(super) fn within(value: u32, least: u32, most: u32, what: &str) -> Result<u32, CoreError> {
    if (least..=most).contains(&value) {
        Ok(value)
    } else {
        Err(invalid(format!("{what} is {least} to {most}")))
    }
}

/// One of a fixed list of ids.
pub(super) fn one_of(text: &str, ids: &[&str], what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if ids.contains(&text) {
        Ok(text.to_owned())
    } else {
        Err(invalid(format!("`{text}` is not {what}")))
    }
}

/// The day a moment falls on where the person is.
pub(super) fn day_at(ms: i64, zone: &str) -> Option<Day> {
    local_day(ms, zone)
}

/// A range of days, both included, of at most [`MAX_RANGE_DAYS`].
pub(super) fn range(from: &str, to: &str) -> Result<(Day, Day), CoreError> {
    let (from, to) = (day_of(from, "the first day")?, day_of(to, "the last day")?);
    let days = to.days_since(from) + 1;
    if !(1..=MAX_RANGE_DAYS).contains(&days) {
        return Err(invalid(format!(
            "a range covers 1 to {MAX_RANGE_DAYS} days"
        )));
    }
    Ok((from, to))
}

pub(super) fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|id| (*id).to_owned()).collect()
}

/// What a record says, read without trusting it.
pub(super) struct Fields<'a>(pub &'a VaultEntry);

impl Fields<'_> {
    pub fn id(&self) -> String {
        self.0.id.clone()
    }

    pub fn has(&self, field: &str) -> bool {
        self.0.fields.contains_key(field)
    }

    pub fn kind(&self) -> &str {
        self.str("kind")
    }

    /// Text, or `""` when the field is not there or is not text.
    pub fn str(&self, field: &str) -> &str {
        self.0
            .fields
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    pub fn int(&self, field: &str) -> Option<i64> {
        self.0.fields.get(field)?.as_i64()
    }

    /// A number from 0 to `most`; anything else is not there.
    pub fn small(&self, field: &str, most: u32) -> Option<u32> {
        u32::try_from(self.int(field)?)
            .ok()
            .filter(|number| *number <= most)
    }

    pub fn flag(&self, field: &str) -> Option<bool> {
        self.0.fields.get(field)?.as_bool()
    }

    /// The texts of a list; what is not text is left out.
    pub fn list(&self, field: &str) -> Vec<String> {
        self.0
            .fields
            .get(field)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn day(&self, field: &str) -> Option<Day> {
        self.str(field).parse().ok()
    }

    /// A moment, if it is one.
    pub fn moment(&self, field: &str) -> Option<i64> {
        self.int(field).filter(|ms| (0..=MAX_MS).contains(ms))
    }
}

/// The records of a kind, in the order of their ids.
pub(super) fn of_kind<'a>(
    entries: &'a [VaultEntry],
    kind: &'a str,
) -> impl Iterator<Item = &'a VaultEntry> {
    entries
        .iter()
        .filter(move |entry| Fields(entry).kind() == kind)
}

impl Core {
    /// The vault of an area, with a tidy reason when it cannot be had: the
    /// phone is locked, there are no keys, or no key was given for it.
    pub(super) fn area(&self, person: &str, area: HealthArea) -> Result<VaultHandle, CoreError> {
        match self.vault_of(person, area) {
            Err(CoreError::Health {
                problem: HealthProblem::Locked,
            }) => Err(problem(match self.health_state()? {
                HealthState::NotSetUp => HealthProblem::NotSetUp,
                HealthState::KeysElsewhere
                | HealthState::WaitingForLink { .. }
                | HealthState::KeysReplaced => HealthProblem::NoKeys,
                HealthState::Locked | HealthState::Unlocked { .. } => HealthProblem::Locked,
            })),
            other => other,
        }
    }

    /// Everything of the area's vault: the handle and its records.
    pub(super) fn area_records(
        &self,
        person: &str,
        area: HealthArea,
    ) -> Result<(VaultHandle, Vec<VaultEntry>), CoreError> {
        let vault = self.area(person, area)?;
        let read = self.vault_records(&vault)?;
        Ok((vault, read.records))
    }

    /// Writes a record of `kind`: a new one when `id` is empty, else the
    /// existing record of that kind. Returns its id.
    pub(super) fn put_kind(
        &self,
        vault: &VaultHandle,
        entries: &[VaultEntry],
        kind: &str,
        id: &str,
        mut fields: Vec<(String, Value)>,
    ) -> Result<String, CoreError> {
        let id = if id.is_empty() {
            self.new_record_id()?
        } else {
            if !of_kind(entries, kind).any(|entry| entry.id == id) {
                return Err(no_such(kind));
            }
            id.to_owned()
        };
        fields.push(("kind".to_owned(), Value::from(kind)));
        self.vault_put(vault, &id, fields)?;
        Ok(id)
    }

    /// Deletes a record of `kind`.
    pub(super) fn delete_kind(
        &self,
        vault: &VaultHandle,
        entries: &[VaultEntry],
        kind: &str,
        id: &str,
    ) -> Result<(), CoreError> {
        if !of_kind(entries, kind).any(|entry| entry.id == id) {
            return Err(no_such(kind));
        }
        self.vault_delete(vault, id)
    }

    /// Runs `f` with the unlocked session if the phone is unlocked, and
    /// else with a temporary one made from the identity in the secure
    /// store, which is dropped when `f` is done: what it read is kept
    /// nowhere. `f` must not call anything that takes the session itself:
    /// not `area`, `area_records`, `put_kind` or `delete_kind`, but
    /// `records_in`, `put_in` and `delete_in`, which are given it.
    pub(super) fn with_keys<T>(
        &self,
        f: impl FnOnce(&mut Session, &mut Stored) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        if self.live().session.is_some() {
            return self.unlocked(f);
        }
        let mut stored = self.peek()?;
        let identity = keys::read_identity(self, &stored.person)?
            .ok_or_else(|| problem(HealthProblem::NoKeys))?;
        if stored.mine() != Some(identity.public().to_text().as_str()) {
            return Err(problem(HealthProblem::KeyChanged));
        }
        let mut session = Session::new(identity);
        session.load(&mut stored);
        f(&mut session, &mut stored)
    }

    /// Everything a vault holds, read with the session the caller has.
    pub(super) fn records_in(
        &self,
        session: &mut Session,
        vault: &str,
    ) -> Result<Vec<VaultEntry>, CoreError> {
        Ok(self.read_all(session, vault)?.records)
    }

    /// Writes a record of `kind` with the session the caller has: a new one
    /// when `id` is empty, else the existing record of that kind. Returns
    /// its id.
    pub(super) fn put_in(
        &self,
        session: &mut Session,
        stored: &Stored,
        held: &Held<'_>,
        kind: &str,
        id: &str,
        mut fields: Vec<(String, Value)>,
    ) -> Result<String, CoreError> {
        let id = if id.is_empty() {
            self.new_record_id()?
        } else {
            if !of_kind(held.entries, kind).any(|entry| entry.id == id) {
                return Err(no_such(kind));
            }
            id.to_owned()
        };
        fields.push(("kind".to_owned(), Value::from(kind)));
        self.seal_put(session, stored, held.vault, &id, fields)?;
        Ok(id)
    }

    /// Deletes a record of `kind` with the session the caller has.
    pub(super) fn delete_in(
        &self,
        session: &Session,
        stored: &Stored,
        held: &Held<'_>,
        kind: &str,
        id: &str,
    ) -> Result<(), CoreError> {
        if !of_kind(held.entries, kind).any(|entry| entry.id == id) {
            return Err(no_such(kind));
        }
        self.seal_remove(session, stored, held.vault, id)
    }
}

/// A vault the caller has open and what it holds.
pub(super) struct Held<'a> {
    pub vault: &'a str,
    pub entries: &'a [VaultEntry],
}

/// Fields and what they are set to.
pub(super) type Pairs = Vec<(String, Value)>;

/// Pairs of a field and what it is set to.
pub(super) fn pairs<const N: usize>(items: [(&str, Value); N]) -> Vec<(String, Value)> {
    items
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}
