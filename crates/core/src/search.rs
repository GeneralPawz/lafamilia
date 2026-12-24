//! One search over everything the household keeps: "where is the drill",
//! "what was the plumber's number", "when is the dentist".
//!
//! All words have to be found somewhere in a record or in what belongs to it
//! (a recipe's ingredients, a thing's place). Upper case, umlauts and accents
//! make no difference. What has a word in its title comes first. Secrets are
//! not searched: a password in the manual is found by its title only.

use std::collections::HashMap;

use lafamilia_model::{Day, normalise};
use lafamilia_sync::Record;

use crate::home::{KIND, text};
use crate::{Core, CoreError};

/// The most a search answers.
const MOST: usize = 60;

/// What was found, which decides how the app shows and opens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HitKind {
    Task,
    Event,
    Birthday,
    /// On a list; [`Hit::within`] is the list.
    Entry,
    Recipe,
    Item,
    /// A room, a piece of furniture or a box.
    Place,
    Contact,
    Document,
    Note,
    Manual,
    Maintenance,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Hit {
    pub kind: HitKind,
    pub id: String,
    pub title: String,
    /// What helps to tell it from others: a place, a number, a first line.
    /// May be empty.
    pub detail: String,
    /// The list, or the place, it is in.
    pub within: Option<String>,
    /// For events: the day it (first) takes place.
    pub day: Option<String>,
}

/// A record ready to be compared.
struct Candidate {
    hit: Hit,
    title: String,
    texts: String,
    /// Has passed: still found, but after the others.
    past: bool,
}

/// A text to compare, in two spellings. "ö" is found by "o" anywhere in a
/// word, and by "oe" where a word starts: within one, "noe" would find the
/// "Olivenöl".
struct Spelt {
    plain: String,
    written_out: String,
}

impl Spelt {
    fn new(text: &str) -> Self {
        let plain: String = text
            .chars()
            .flat_map(char::to_lowercase)
            .map(|c| match c {
                'ä' => 'a',
                'ö' => 'o',
                'ü' => 'u',
                other => other,
            })
            .collect();
        Self {
            plain: normalise(&plain),
            written_out: normalise(text),
        }
    }

    fn words(&self) -> impl Iterator<Item = (&str, &str)> {
        self.plain
            .split(' ')
            .zip(self.written_out.split(' '))
            .filter(|(plain, _)| !plain.is_empty())
    }

    fn starts_with(&self, query: &Spelt) -> bool {
        self.plain.starts_with(&query.plain) || self.written_out.starts_with(&query.written_out)
    }

    /// Whether a word starts with every word of the search.
    fn has_starts(&self, query: &Spelt) -> bool {
        query.words().all(|(plain, written_out)| {
            self.words()
                .any(|own| own.0.starts_with(plain) || own.1.starts_with(written_out))
        })
    }

    fn has(&self, query: &Spelt) -> bool {
        query.words().all(|(plain, written_out)| {
            self.plain.contains(plain) || self.words().any(|own| own.1.starts_with(written_out))
        })
    }
}

/// How well a title fits, the best first: it starts with the search, its
/// words do, it has all the words in it, or they are elsewhere.
fn rank(title: &Spelt, query: &Spelt) -> Option<u8> {
    if title.starts_with(query) {
        Some(0)
    } else if title.has_starts(query) {
        Some(1)
    } else if title.has(query) {
        Some(2)
    } else {
        None
    }
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Everything in the space that has all words of `query`, the best
    /// first. `today` tells which events have passed.
    pub fn search(
        &self,
        space: String,
        query: String,
        today: String,
    ) -> Result<Vec<Hit>, CoreError> {
        let query = Spelt::new(&query);
        if query.plain.is_empty() {
            return Ok(Vec::new());
        }
        let records = self.local.records(&space)?;
        let found = candidates(&records, today.parse::<Day>().ok());
        let mut hits: Vec<(u8, bool, String, Hit)> = found
            .into_iter()
            .filter_map(|each| {
                let title = Spelt::new(&each.title);
                let rank = rank(&title, &query).or_else(|| {
                    Spelt::new(&format!("{} {}", each.title, each.texts))
                        .has(&query)
                        .then_some(3)
                })?;
                Some((rank, each.past, title.plain, each.hit))
            })
            .collect();
        hits.sort_by(|a, b| {
            (a.1, a.0, &a.2, &a.3.day, &a.3.id).cmp(&(b.1, b.0, &b.2, &b.3.day, &b.3.id))
        });
        hits.truncate(MOST);
        Ok(hits.into_iter().map(|(.., hit)| hit).collect())
    }
}

fn candidates(records: &[(String, Record)], today: Option<Day>) -> Vec<Candidate> {
    let of = |record: &Record, field: &str| text(record, field).unwrap_or_default();
    // What belongs to something else is found with it.
    let mut belongs: HashMap<String, String> = HashMap::new();
    // Places by id: their name and what they are in.
    let mut places: HashMap<&str, (String, String)> = HashMap::new();
    let mut lists: HashMap<&str, String> = HashMap::new();
    for (id, record) in records {
        let mut add = |to: &str, field: &str| {
            let all = belongs.entry(of(record, to)).or_default();
            all.push(' ');
            all.push_str(&of(record, field));
        };
        match of(record, KIND).as_str() {
            "ingredient" => add("recipe", "name"),
            "step" => add("task", "name"),
            "room" => {
                places.insert(id, (of(record, "name"), String::new()));
            }
            "furniture" => {
                places.insert(id, (of(record, "name"), of(record, "room")));
            }
            "box" => {
                places.insert(id, (of(record, "name"), of(record, "place")));
            }
            "list" => {
                lists.insert(id, of(record, "name"));
            }
            _ => {}
        }
    }
    // The way to a place, from the room on. Two boxes that ended up in each
    // other end the walk.
    let path = |place: &str| {
        let mut names = Vec::new();
        let mut at = place.to_owned();
        while let Some((name, parent)) = places.get(at.as_str()) {
            if names.len() == 8 {
                break;
            }
            if !name.is_empty() {
                names.push(name.clone());
            }
            at.clone_from(parent);
        }
        names.reverse();
        names.join(" › ")
    };

    let mut found = Vec::new();
    for (id, record) in records {
        let get = |field: &str| of(record, field);
        let note = get("note");
        let mut within = None;
        let mut day = None;
        let mut past = false;
        let (kind, title, detail, more) = match get(KIND).as_str() {
            "task" => {
                let room = path(&get("room"));
                (HitKind::Task, get("name"), room, String::new())
            }
            "event" => {
                let start = get("start_day");
                let ends = [get("until"), get("end_day"), start.clone()]
                    .into_iter()
                    .find_map(|each| each.parse::<Day>().ok());
                let repeats = record.get("repeat").is_some_and(|value| !value.is_null());
                past = match (today, ends) {
                    // Without an end a series goes on.
                    _ if repeats && get("until").is_empty() => false,
                    (Some(today), Some(ends)) => ends < today,
                    _ => false,
                };
                day = Some(start);
                (HitKind::Event, get("title"), get("place"), String::new())
            }
            "birthday" => (HitKind::Birthday, get("name"), String::new(), String::new()),
            "entry" => {
                let list = get("list");
                let Some(name) = lists.get(list.as_str()) else {
                    continue;
                };
                if record.get("done_at").is_some_and(|value| !value.is_null()) {
                    continue;
                }
                within = Some(list);
                (HitKind::Entry, get("name"), name.clone(), get("link"))
            }
            "recipe" => {
                let tags = record
                    .get("tags")
                    .and_then(|tags| tags.as_array())
                    .map(|tags| {
                        tags.iter()
                            .filter_map(|tag| tag.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                (HitKind::Recipe, get("title"), tags, String::new())
            }
            "item" => {
                let place = get("place");
                let way = path(&place);
                within = Some(place).filter(|place| !place.is_empty());
                (HitKind::Item, get("name"), way, get("barcode"))
            }
            kind @ ("room" | "furniture" | "box") => {
                let parent = match kind {
                    "furniture" => get("room"),
                    "box" => get("place"),
                    _ => String::new(),
                };
                (HitKind::Place, get("name"), path(&parent), String::new())
            }
            "contact" => {
                let phones: Vec<String> = record
                    .get("phones")
                    .and_then(|phones| phones.as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(|phone| phone.get("number")?.as_str().map(str::to_owned))
                    .collect();
                (
                    HitKind::Contact,
                    get("name"),
                    phones.first().cloned().unwrap_or_default(),
                    format!("{} {} {}", phones.join(" "), get("email"), get("address")),
                )
            }
            "document" => (
                HitKind::Document,
                get("name"),
                path(&get("place")),
                get("number"),
            ),
            "note" => {
                let text = get("text");
                let title = first_line(&text);
                (HitKind::Note, title, get("author"), text)
            }
            "manual" => {
                let text = get("text");
                (HitKind::Manual, get("title"), first_line(&text), text)
            }
            "maintenance" => (
                HitKind::Maintenance,
                get("name"),
                path(&get("room")),
                String::new(),
            ),
            _ => continue,
        };
        // Furniture without a name of its own has nothing to show.
        if title.is_empty() {
            continue;
        }
        let texts = [
            detail.as_str(),
            more.as_str(),
            note.as_str(),
            belongs.get(id).map_or("", String::as_str),
        ]
        .join(" ");
        found.push(Candidate {
            hit: Hit {
                kind,
                id: id.clone(),
                title: title.clone(),
                detail,
                within,
                day,
            },
            title,
            texts,
            past,
        });
    }
    found
}
