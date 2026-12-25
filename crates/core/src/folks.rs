//! The family's people and papers: an address book, the documents with
//! where they lie and when they run out, and a feed of who did what.
//!
//! Contacts and documents are records like everything else. The activity
//! feed has no records of its own: it is read from what the other modules
//! already say about who did what when.

use std::collections::{HashMap, HashSet};

use lafamilia_model::Day;
use serde_json::{Value, json};

use crate::home::{named, number, text};
use crate::photos::{photo_change, photo_in, photo_of};
use crate::{Core, CoreError, PlaceStep};

const CONTACT: &str = "contact";
const DOCUMENT: &str = "document";

/// The groups of contacts, in the order they are shown. The names are the
/// texts `folks_group_<id>`.
const GROUPS: &[&str] = &[
    "emergency",
    "doctor",
    "school",
    "family",
    "craft",
    "neighbour",
    "other",
];

/// What papers can be, in the order they are shown. The names are the
/// texts `folks_document_<id>`.
const DOCUMENT_TYPES: &[&str] = &[
    "passport",
    "id_card",
    "insurance",
    "contract",
    "warranty",
    "vehicle",
    "certificate",
    "other",
];

const MAX_PHONES: usize = 6;
const MAX_ABOUT: usize = 32;
const DEFAULT_REMIND_DAYS: u32 = 60;
const MAX_REMIND_DAYS: u32 = 365;
/// Bought entries of one person this close together are one item.
const BOUGHT_TOGETHER_MS: i64 = 30 * 60 * 1000;
const MOST_ACTIVITY: u32 = 500;

/// One phone number of a contact.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PhoneNumber {
    /// What it is: mobile, work. May be empty.
    pub label: String,
    /// As it was written.
    pub number: String,
}

/// A phone number with what a dialler takes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PhoneInfo {
    pub label: String,
    pub number: String,
    /// The number with only `+` and digits.
    pub dial: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContactInfo {
    pub id: String,
    pub name: String,
    /// One of [`contact_groups`].
    pub group: String,
    pub phones: Vec<PhoneInfo>,
    pub email: String,
    pub address: String,
    pub note: String,
    /// The people it concerns, such as the child whose paediatrician this
    /// is; empty: everybody.
    pub about: Vec<String>,
}

/// A contact as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ContactDraft {
    pub id: String,
    pub name: String,
    pub group: String,
    pub phones: Vec<PhoneNumber>,
    pub email: String,
    pub address: String,
    pub note: String,
    pub about: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DocumentState {
    Expired,
    /// Runs out within its reminder days.
    Soon,
    Valid,
    /// It has no end.
    Endless,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DocumentInfo {
    pub id: String,
    pub name: String,
    /// One of [`document_types`].
    pub kind: String,
    /// The people it belongs to; empty: everybody.
    pub who: Vec<String>,
    pub number: String,
    /// The last day it is valid, `YYYY-MM-DD`; empty: it has no end.
    pub valid_until: String,
    pub remind_days: u32,
    /// The inventory place it lies in; empty: none.
    pub place: String,
    /// Where that is, from the room down to the place; empty when it has
    /// none or the place is gone.
    pub place_path: Vec<PlaceStep>,
    pub note: String,
    /// Days from today to the last day; negative once it has passed.
    pub days_left: Option<i32>,
    pub state: DocumentState,
    /// The name of its photo (see [`Core::photo_path`]); empty: none.
    pub photo: String,
}

/// A document as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DocumentDraft {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub who: Vec<String>,
    pub number: String,
    /// `YYYY-MM-DD`, or empty.
    pub valid_until: String,
    /// 0 to 365 days.
    pub remind_days: u32,
    pub place: String,
    pub note: String,
    /// The name of its photo from [`Core::add_photo`]; empty: none. Saving
    /// with another one replaces it, so a paper that has a photo is saved
    /// with it.
    pub photo: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ActivityKind {
    TaskDone,
    /// An adult confirmed a completion; the person is the adult.
    ChoreConfirmed,
    NotePinned,
    /// Entries of the shopping list ticked off.
    Bought,
    Cooked,
    RecipeAdded,
    Payout,
    Reading,
    Maintenance,
}

/// One thing somebody did.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ActivityInfo {
    /// Milliseconds since 1970.
    pub at: i64,
    /// Who did it; empty when the record does not say.
    pub person: String,
    pub kind: ActivityKind,
    pub title: String,
    /// The record it comes from.
    pub id: String,
    /// How many were done together: bought entries within half an hour.
    pub count: u32,
}

/// A document that runs out, for the calendar.
pub(crate) struct DocumentDue {
    pub id: String,
    pub name: String,
    pub who: Vec<String>,
    pub valid_until: Day,
    pub remind_days: u32,
}

/// What contacts can be grouped as, in the order they are shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn contact_groups() -> Vec<String> {
    GROUPS.iter().map(|group| (*group).to_owned()).collect()
}

/// What papers can be, in the order they are shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn document_types() -> Vec<String> {
    DOCUMENT_TYPES
        .iter()
        .map(|kind| (*kind).to_owned())
        .collect()
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

pub(crate) fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(invalid(&format!("{what} has at most {most} characters")));
    }
    Ok(text.to_owned())
}

fn day_of(text: &str, what: &str) -> Result<Day, CoreError> {
    text.trim()
        .parse()
        .map_err(|_| invalid(&format!("{what} is a day written YYYY-MM-DD")))
}

fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// A number as a dialler takes it: `+` and digits.
fn dial(number: &str) -> String {
    number
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect()
}

pub(crate) fn phone_of(phone: &PhoneNumber) -> Result<PhoneNumber, CoreError> {
    let number = phone.number.trim();
    if number.chars().count() > 32
        || !number
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '/' | '-' | '(' | ')'))
        || number.rfind('+').is_some_and(|at| at > 0)
        || digits(number).is_empty()
    {
        return Err(invalid(
            "a phone number has digits, and only + (first), spaces, / - ( ) besides",
        ));
    }
    Ok(PhoneNumber {
        label: short(&phone.label, 40, "a phone's label")?,
        number: number.to_owned(),
    })
}

/// Only whether it can be an address: one `@`, something either side, a
/// dot in the domain.
fn email_of(email: &str) -> Result<String, CoreError> {
    let email = email.trim();
    if email.is_empty() {
        return Ok(String::new());
    }
    let plausible = email.chars().count() <= 254
        && !email.chars().any(char::is_whitespace)
        && email.split_once('@').is_some_and(|(local, domain)| {
            !local.is_empty()
                && !domain.contains('@')
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        });
    if plausible {
        Ok(email.to_owned())
    } else {
        Err(invalid("that is not an email address"))
    }
}

/// Person ids: each one to 64 characters, no repeats.
fn people_of(people: &[String]) -> Result<Vec<String>, CoreError> {
    let mut seen = HashSet::new();
    let mut list = Vec::new();
    for person in people {
        let person = person.trim();
        if person.is_empty() || person.chars().count() > 64 {
            return Err(invalid("a person's id has 1 to 64 characters"));
        }
        if seen.insert(person.to_owned()) {
            list.push(person.to_owned());
        }
    }
    if list.len() > MAX_ABOUT {
        return Err(invalid(&format!("at most {MAX_ABOUT} people")));
    }
    Ok(list)
}

fn people(record: &lafamilia_sync::Record, field: &str) -> Vec<String> {
    record
        .get(field)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|person| person.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

pub(crate) fn phones(record: &lafamilia_sync::Record) -> Vec<PhoneInfo> {
    record
        .get("phones")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|phone| {
                    let number = phone.get("number")?.as_str()?.to_owned();
                    Some(PhoneInfo {
                        label: phone
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        dial: dial(&number),
                        number,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn contact_of(id: String, record: &lafamilia_sync::Record) -> ContactInfo {
    let group = text(record, "group")
        .filter(|group| GROUPS.contains(&group.as_str()))
        .unwrap_or_else(|| "other".to_owned());
    ContactInfo {
        id,
        name: text(record, "name").unwrap_or_default(),
        group,
        phones: phones(record),
        email: text(record, "email").unwrap_or_default(),
        address: text(record, "address").unwrap_or_default(),
        note: text(record, "note").unwrap_or_default(),
        about: people(record, "about"),
    }
}

/// Whether every word of the query is in the contact. A word of digits and
/// the usual signs of a number also matches the digits of a phone number.
fn matches(contact: &ContactInfo, query: &str) -> bool {
    let mut haystack = vec![
        contact.name.as_str(),
        contact.group.as_str(),
        contact.email.as_str(),
        contact.address.as_str(),
        contact.note.as_str(),
    ];
    for phone in &contact.phones {
        haystack.push(&phone.label);
        haystack.push(&phone.number);
    }
    let haystack = haystack.join("\n").to_lowercase();
    let numbers: Vec<String> = contact.phones.iter().map(|p| digits(&p.number)).collect();
    query.split_whitespace().all(|word| {
        let word_digits = digits(word);
        let numeric = !word_digits.is_empty()
            && word
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '+' | '/' | '-' | '(' | ')'));
        haystack.contains(&word.to_lowercase())
            || (numeric && numbers.iter().any(|number| number.contains(&word_digits)))
    })
}

fn document_state(days_left: Option<i32>, remind_days: u32) -> DocumentState {
    match days_left {
        None => DocumentState::Endless,
        Some(days) if days < 0 => DocumentState::Expired,
        Some(days) if i64::from(days) <= i64::from(remind_days) => DocumentState::Soon,
        Some(_) => DocumentState::Valid,
    }
}

fn remind_days_of(record: &lafamilia_sync::Record) -> u32 {
    number(record, "remind_days").map_or(DEFAULT_REMIND_DAYS, |days| {
        days.round().clamp(0.0, f64::from(MAX_REMIND_DAYS)) as u32
    })
}

impl Core {
    /// The documents that run out, with the day they do.
    pub(crate) fn documents_due(&self, space: &str) -> Result<Vec<DocumentDue>, CoreError> {
        Ok(self
            .of_kind(space, DOCUMENT)?
            .into_iter()
            .filter_map(|(id, record)| {
                Some(DocumentDue {
                    valid_until: text(&record, "valid_until")?.parse().ok()?,
                    name: text(&record, "name").unwrap_or_default(),
                    who: people(&record, "who"),
                    remind_days: remind_days_of(&record),
                    id,
                })
            })
            .collect())
    }
}

/// Bought entries as items: those of one person, each within half an hour
/// of the one before, are one item with a count, at the last one's time.
fn grouped(mut bought: Vec<(String, i64, String, String)>) -> Vec<ActivityInfo> {
    bought.sort();
    let mut items: Vec<ActivityInfo> = Vec::new();
    let mut open: Option<ActivityInfo> = None;
    for (person, at, id, name) in bought {
        match &mut open {
            Some(group) if group.person == person && at - group.at <= BOUGHT_TOGETHER_MS => {
                group.at = at;
                group.title = name;
                group.id = id;
                group.count += 1;
            }
            _ => {
                items.extend(open.take());
                open = Some(item(at, person, ActivityKind::Bought, name, &id));
            }
        }
    }
    items.extend(open);
    items
}

fn item(at: i64, person: String, kind: ActivityKind, title: String, id: &str) -> ActivityInfo {
    ActivityInfo {
        at,
        person,
        kind,
        title,
        id: id.to_owned(),
        count: 1,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The address book: emergency numbers first, then by group and name.
    /// A `query` keeps what has all its words in a text; a number is
    /// found by its digits however it was written.
    pub fn contacts(&self, space: String, query: String) -> Result<Vec<ContactInfo>, CoreError> {
        let rank = |group: &str| GROUPS.iter().position(|g| *g == group);
        let mut found: Vec<ContactInfo> = self
            .of_kind(&space, CONTACT)?
            .into_iter()
            .map(|(id, record)| contact_of(id, &record))
            .filter(|contact| matches(contact, &query))
            .collect();
        found.sort_by(|a, b| {
            (rank(&a.group), a.name.to_lowercase(), &a.id).cmp(&(
                rank(&b.group),
                b.name.to_lowercase(),
                &b.id,
            ))
        });
        Ok(found)
    }

    /// Makes a contact or changes it, and returns its id. Only what differs
    /// is written, so that somebody else's change to another property
    /// stands.
    pub fn save_contact(&self, space: String, draft: ContactDraft) -> Result<String, CoreError> {
        if !GROUPS.contains(&draft.group.as_str()) {
            return Err(invalid("there is no such group"));
        }
        if draft.phones.len() > MAX_PHONES {
            return Err(invalid(&format!("at most {MAX_PHONES} phone numbers")));
        }
        let numbers = draft
            .phones
            .iter()
            .map(phone_of)
            .collect::<Result<Vec<_>, _>>()?;
        let fields = vec![
            ("name", json!(named(&draft.name)?)),
            ("group", json!(draft.group)),
            (
                "phones",
                json!(
                    numbers
                        .iter()
                        .map(|p| json!({"label": p.label, "number": p.number}))
                        .collect::<Vec<_>>()
                ),
            ),
            ("email", json!(email_of(&draft.email)?)),
            ("address", json!(short(&draft.address, 300, "an address")?)),
            ("note", json!(short(&draft.note, 2000, "a note")?)),
            ("about", json!(people_of(&draft.about)?)),
        ];
        if draft.id.is_empty() {
            return self.create(&space, CONTACT, fields);
        }
        let record = self.one(&space, CONTACT, &draft.id)?;
        let changed: Vec<_> = fields
            .into_iter()
            .filter(|(field, value)| record.get(field) != Some(value))
            .collect();
        self.put(&space, &draft.id, changed)?;
        Ok(draft.id)
    }

    pub fn delete_contact(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, CONTACT, &id)?;
        self.remove(&space, &id)
    }

    /// The papers: what has run out first, then what runs out soon, then
    /// the rest by name. `today` is `YYYY-MM-DD`.
    pub fn documents(&self, space: String, today: String) -> Result<Vec<DocumentInfo>, CoreError> {
        let today = day_of(&today, "today")?;
        let places: HashMap<String, Vec<PlaceStep>> = self
            .inventory_places(space.clone())?
            .into_iter()
            .map(|info| {
                let mut path = info.path;
                let id = info.place.id.clone();
                path.push(info.place);
                (id, path)
            })
            .collect();
        let mut found: Vec<DocumentInfo> = self
            .of_kind(&space, DOCUMENT)?
            .into_iter()
            .map(|(id, record)| {
                let valid = text(&record, "valid_until").and_then(|day| day.parse::<Day>().ok());
                let days_left = valid.map(|day| day.days_since(today) as i32);
                let remind_days = remind_days_of(&record);
                let place = text(&record, "place").unwrap_or_default();
                let kind = text(&record, "type")
                    .filter(|kind| DOCUMENT_TYPES.contains(&kind.as_str()))
                    .unwrap_or_else(|| "other".to_owned());
                DocumentInfo {
                    id,
                    name: text(&record, "name").unwrap_or_default(),
                    kind,
                    who: people(&record, "who"),
                    number: text(&record, "number").unwrap_or_default(),
                    valid_until: valid.map(|day| day.to_string()).unwrap_or_default(),
                    remind_days,
                    place_path: places.get(&place).cloned().unwrap_or_default(),
                    place,
                    note: text(&record, "note").unwrap_or_default(),
                    days_left,
                    state: document_state(days_left, remind_days),
                    photo: photo_in(&record),
                }
            })
            .collect();
        let rank = |state: DocumentState| match state {
            DocumentState::Expired => 0,
            DocumentState::Soon => 1,
            DocumentState::Valid | DocumentState::Endless => 2,
        };
        found.sort_by(|a, b| {
            (rank(a.state), a.name.to_lowercase(), &a.id).cmp(&(
                rank(b.state),
                b.name.to_lowercase(),
                &b.id,
            ))
        });
        Ok(found)
    }

    /// Makes a document or changes it, and returns its id. Only what
    /// differs is written.
    pub fn save_document(&self, space: String, draft: DocumentDraft) -> Result<String, CoreError> {
        if !DOCUMENT_TYPES.contains(&draft.kind.as_str()) {
            return Err(invalid("there is no such kind of document"));
        }
        if draft.remind_days > MAX_REMIND_DAYS {
            return Err(invalid(&format!(
                "a document reminds 0 to {MAX_REMIND_DAYS} days ahead"
            )));
        }
        let valid_until = match draft.valid_until.trim() {
            "" => String::new(),
            day => day_of(day, "the last day of a document")?.to_string(),
        };
        let photo = photo_of(&draft.photo)?;
        let place = draft.place.trim().to_owned();
        if !place.is_empty()
            && !self
                .inventory_places(space.clone())?
                .iter()
                .any(|info| info.place.id == place)
        {
            return Err(invalid("there is no such place"));
        }
        let mut fields = vec![
            ("name", json!(named(&draft.name)?)),
            ("type", json!(draft.kind)),
            ("who", json!(people_of(&draft.who)?)),
            ("number", json!(short(&draft.number, 80, "a number")?)),
            ("valid_until", json!(valid_until)),
            ("remind_days", json!(draft.remind_days)),
            ("place", json!(place)),
            ("note", json!(short(&draft.note, 2000, "a note")?)),
        ];
        if draft.id.is_empty() {
            fields.extend(photo_change(None, &photo));
            return self.create(&space, DOCUMENT, fields);
        }
        let record = self.one(&space, DOCUMENT, &draft.id)?;
        fields.extend(photo_change(Some(&record), &photo));
        let changed: Vec<_> = fields
            .into_iter()
            .filter(|(field, value)| record.get(field) != Some(value))
            .collect();
        self.put(&space, &draft.id, changed)?;
        Ok(draft.id)
    }

    pub fn delete_document(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, DOCUMENT, &id)?;
        self.remove(&space, &id)
    }

    /// What the household did since `since_ms` (included), newest first, at
    /// most `limit` (1 to 500). Worked out from the other records, which
    /// say who did what when; a record without a person gives an empty
    /// one. Wishes granted are left out, to keep them a surprise.
    pub fn activity(
        &self,
        space: String,
        since_ms: i64,
        limit: u32,
    ) -> Result<Vec<ActivityInfo>, CoreError> {
        if !(1..=MOST_ACTIVITY).contains(&limit) {
            return Err(invalid(&format!(
                "an activity feed has 1 to {MOST_ACTIVITY} items"
            )));
        }
        let mut found: Vec<ActivityInfo> = Vec::new();
        let mut add = |at: i64, person: String, kind, title: String, id: &str| {
            found.push(item(at, person, kind, title, id));
        };

        let mut tasks = Vec::new();
        for (id, record) in self.of_kind(&space, "done")? {
            let flag = |field: &str| record.get(field).and_then(Value::as_bool) == Some(true);
            let Some(at) = number(&record, "at") else {
                continue;
            };
            if flag("skipped") || flag("refused") {
                continue;
            }
            let title = text(&record, "name").unwrap_or_default();
            let by = text(&record, "by").unwrap_or_default();
            tasks.push((id, at as i64, by, title, text(&record, "checked_by")));
        }
        for (id, at, by, title, checked_by) in tasks {
            if let Some(checked) = checked_by.filter(|checked| !checked.is_empty()) {
                add(
                    at,
                    checked,
                    ActivityKind::ChoreConfirmed,
                    title.clone(),
                    &id,
                );
            }
            add(at, by, ActivityKind::TaskDone, title, &id);
        }

        for (id, record) in self.of_kind(&space, "note")? {
            let Some(at) = number(&record, "created") else {
                continue;
            };
            let title = text(&record, "title")
                .filter(|title| !title.is_empty())
                .or_else(|| text(&record, "text"))
                .unwrap_or_default();
            add(
                at as i64,
                text(&record, "author_id").unwrap_or_default(),
                ActivityKind::NotePinned,
                title,
                &id,
            );
        }

        let shopping: HashSet<String> = self
            .of_kind(&space, "list")?
            .into_iter()
            .filter(|(_, record)| text(record, "type").as_deref() == Some("shopping"))
            .map(|(id, _)| id)
            .collect();
        let mut groups: Vec<ActivityInfo> = Vec::new();
        let bought: Vec<(String, i64, String, String)> = self
            .of_kind(&space, "entry")?
            .into_iter()
            .filter(|(_, record)| text(record, "list").is_some_and(|list| shopping.contains(&list)))
            .filter_map(|(id, record)| {
                Some((
                    text(&record, "done_by").unwrap_or_default(),
                    number(&record, "done_at")? as i64,
                    id,
                    text(&record, "name").unwrap_or_default(),
                ))
            })
            .collect();
        groups.extend(grouped(bought));

        let mut recipes: HashMap<String, String> = HashMap::new();
        for (id, record) in self.of_kind(&space, "recipe")? {
            let title = text(&record, "title").unwrap_or_default();
            if let Some(at) = number(&record, "created") {
                add(
                    at as i64,
                    text(&record, "by").unwrap_or_default(),
                    ActivityKind::RecipeAdded,
                    title.clone(),
                    &id,
                );
            }
            recipes.insert(id, title);
        }
        for (id, record) in self.of_kind(&space, "cooked")? {
            if let Some(at) = number(&record, "at") {
                let title = text(&record, "recipe")
                    .and_then(|recipe| recipes.get(&recipe).cloned())
                    .unwrap_or_default();
                add(
                    at as i64,
                    text(&record, "by").unwrap_or_default(),
                    ActivityKind::Cooked,
                    title,
                    &id,
                );
            }
        }

        for (id, record) in self.of_kind(&space, "payout")? {
            if let Some(at) = number(&record, "at") {
                let title = text(&record, "note")
                    .filter(|note| !note.is_empty())
                    .or_else(|| number(&record, "points").map(|points| format!("{points}")))
                    .unwrap_or_default();
                add(
                    at as i64,
                    text(&record, "person").unwrap_or_default(),
                    ActivityKind::Payout,
                    title,
                    &id,
                );
            }
        }

        let meters: HashMap<String, String> = self
            .of_kind(&space, "meter")?
            .into_iter()
            .map(|(id, record)| (id, text(&record, "name").unwrap_or_default()))
            .collect();
        for (id, record) in self.of_kind(&space, "reading")? {
            if let Some(at) = number(&record, "at") {
                let title = text(&record, "meter")
                    .and_then(|meter| meters.get(&meter).cloned())
                    .unwrap_or_default();
                add(at as i64, String::new(), ActivityKind::Reading, title, &id);
            }
        }

        for (id, record) in self.of_kind(&space, "maintenance")? {
            if let Some(at) = number(&record, "done") {
                add(
                    at as i64,
                    String::new(),
                    ActivityKind::Maintenance,
                    text(&record, "name").unwrap_or_default(),
                    &id,
                );
            }
        }

        found.extend(groups);
        found.retain(|item| item.at >= since_ms);
        found.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
        found.truncate(limit as usize);
        Ok(found)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bought_entries_within_half_an_hour_of_one_person_are_one_item() {
        let at = |minutes: i64| minutes * 60_000;
        let bought = |person: &str, minutes, id: &str| {
            (person.to_owned(), at(minutes), id.to_owned(), id.to_owned())
        };
        let items = grouped(vec![
            bought("anna", 0, "milk"),
            bought("anna", 20, "eggs"),
            bought("ben", 25, "salt"),
            bought("anna", 49, "rice"),
            bought("anna", 80, "tea"),
        ]);
        let seen: Vec<_> = items
            .iter()
            .map(|i| (i.person.as_str(), i.at / 60_000, i.count, i.title.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                ("anna", 49, 3, "rice"),
                ("anna", 80, 1, "tea"),
                ("ben", 25, 1, "salt"),
            ]
        );
    }

    #[test]
    fn a_number_is_dialled_with_plus_and_digits_only() {
        assert_eq!(dial("+49 (0)3643 / 12-34"), "+49036431234");
    }

    #[test]
    fn a_document_is_soon_within_its_reminder_days() {
        assert_eq!(document_state(None, 60), DocumentState::Endless);
        assert_eq!(document_state(Some(-1), 60), DocumentState::Expired);
        assert_eq!(document_state(Some(0), 0), DocumentState::Soon);
        assert_eq!(document_state(Some(1), 0), DocumentState::Valid);
        assert_eq!(document_state(Some(60), 60), DocumentState::Soon);
    }

    #[test]
    fn an_email_needs_an_at_and_a_dotted_domain() {
        assert!(email_of("").unwrap().is_empty());
        assert!(email_of("a@b.de").is_ok());
        for bad in ["a", "@b.de", "a@b", "a@@b.de", "a b@c.de", "a@.de", "a@b."] {
            assert!(email_of(bad).is_err(), "{bad}");
        }
    }
}
