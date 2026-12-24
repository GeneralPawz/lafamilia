//! Lists: what to buy, what to wish for, and whatever else a family keeps
//! lists of (packing, to-take-along, books to read).
//!
//! A list is a record of kind `list` with entries of kind `entry`. A
//! shopping list is shown by the sections of a shop; what was bought is
//! remembered in `bought` records, one per product, so that the next list
//! can be filled with a tap. A wishlist belongs to one person and can be
//! shared by a link; who promised which gift never touches a record, it
//! lives on the server (see `docs/adr/0006-wish-reservations.md`), so the
//! list's owner cannot find it out by looking at their own phone.

use std::collections::{HashMap, HashSet};

use lafamilia_api::{Reservations, Reserve, WishShare, WishShares, feed_paths, wish_paths};
use lafamilia_model::{SECTIONS, guess_section, normalise, read_amount};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::calendar::path_segment;
use crate::family::now_millis;
use crate::home::{named, number, text};
use crate::{Core, CoreError, Need, refusal};

const LIST: &str = "list";
const ENTRY: &str = "entry";
const BOUGHT: &str = "bought";
const ITEM: &str = "item";

/// The id of the shopping list that is made when there is none, the same
/// on every phone, so that two phones that make it offline make one.
const SHOPPING_ID: &str = "shopping";

const MAX_QUANTITY: f64 = 1e9;
const MAX_STARS: u8 = 3;
/// How small the gap between two orders may get before all are renumbered.
const SMALLEST_GAP: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ListKind {
    Shopping,
    Wishes,
    Custom,
}

impl ListKind {
    fn id(self) -> &'static str {
        match self {
            Self::Shopping => "shopping",
            Self::Wishes => "wishes",
            Self::Custom => "custom",
        }
    }

    fn parse(id: &str) -> Option<Self> {
        match id {
            "shopping" => Some(Self::Shopping),
            "wishes" => Some(Self::Wishes),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ListInfo {
    pub id: String,
    pub name: String,
    pub kind: ListKind,
    /// The person a wishlist belongs to.
    pub owner: Option<String>,
    pub icon: String,
    /// Entries not ticked.
    pub open: u32,
    /// Entries ticked.
    pub done: u32,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EntryInfo {
    pub id: String,
    pub name: String,
    pub quantity: Option<f64>,
    pub unit: String,
    pub note: String,
    pub link: String,
    pub price: Option<f64>,
    /// 0 to 3: how much a wish is wanted.
    pub stars: u8,
    /// On a shopping list the section it is shown under (the chosen one,
    /// or the guessed one); empty elsewhere.
    pub section: String,
    /// The thing in the inventory that it came from.
    pub item: Option<String>,
    pub done_at: Option<i64>,
    pub done_by: Option<String>,
    pub by: String,
}

/// Open entries of one section of a shop; on other lists the one group has
/// an empty `section`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EntrySection {
    pub section: String,
    pub entries: Vec<EntryInfo>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ListView {
    pub info: ListInfo,
    pub open: Vec<EntrySection>,
    /// Ticked entries, the latest first.
    pub done: Vec<EntryInfo>,
}

/// A list as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ListDraft {
    pub id: String,
    pub name: String,
    /// Fixed once the list is made.
    pub kind: ListKind,
    /// Required for a wishlist, refused for others.
    pub owner: Option<String>,
    pub icon: String,
}

/// An entry as the person entered it. An empty `id` makes a new one, at the
/// end of its list.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EntryDraft {
    pub id: String,
    pub list: String,
    pub name: String,
    pub quantity: Option<f64>,
    pub unit: String,
    pub note: String,
    /// Empty, or an `http` or `https` address.
    pub link: String,
    /// Wishes only.
    pub price: Option<f64>,
    /// Wishes only, 0 to 3.
    pub stars: u8,
    /// One of [`shop_sections`], or empty to guess.
    pub section: String,
    pub item: Option<String>,
    /// Who adds it; kept when the entry is made, not when it is changed.
    pub by: String,
}

/// A link to a wishlist's page.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ShareInfo {
    pub id: String,
    /// The address to hand out; only the answer that makes the share has it.
    pub url: Option<String>,
    pub created_ms: i64,
    pub last_read_ms: Option<i64>,
}

impl From<WishShare> for ShareInfo {
    fn from(share: WishShare) -> Self {
        Self {
            id: share.id,
            url: share.url,
            created_ms: share.created_ms,
            last_read_ms: share.last_read_ms,
        }
    }
}

/// A wish somebody has promised.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ReservationInfo {
    pub entry: String,
    pub name: String,
}

/// A unit as it is said with this amount: `1 Dose`, `2 Dosen`. What a person
/// typed is kept; this is only for showing it.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn unit_for(unit: String, quantity: f64) -> String {
    lafamilia_model::recipe::unit_for(&unit, quantity)
}

/// The sections of a shop in the order of a walk through it.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn shop_sections() -> Vec<String> {
    SECTIONS
        .iter()
        .map(|section| (*section).to_owned())
        .collect()
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most || text.chars().any(char::is_control) {
        return Err(invalid(&format!(
            "{what} has at most {most} characters and no control characters"
        )));
    }
    Ok(text.to_owned())
}

fn amount(value: f64, what: &str) -> Result<f64, CoreError> {
    if !value.is_finite() || value < 0.0 || value > MAX_QUANTITY {
        return Err(invalid(&format!("{what} is a number from zero up")));
    }
    Ok(value)
}

/// A web address, or nothing.
fn web_link(link: &str) -> Result<String, CoreError> {
    let link = short(link, 2000, "a link")?;
    if link.is_empty() {
        return Ok(link);
    }
    match Url::parse(&link) {
        Ok(url) if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() => Ok(link),
        _ => Err(invalid("a link is an http or https address")),
    }
}

/// Sums of fractions, such as 0.1 + 0.2, are rounded back.
fn rounded(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// The kind of measure a unit is, and how many of the smallest unit of the
/// kind it is.
fn measure(unit: &str) -> Option<(&'static str, f64)> {
    match unit.to_lowercase().as_str() {
        "g" => Some(("mass", 1.0)),
        "kg" => Some(("mass", 1000.0)),
        "ml" => Some(("volume", 1.0)),
        "cl" => Some(("volume", 10.0)),
        "dl" => Some(("volume", 100.0)),
        "l" => Some(("volume", 1000.0)),
        _ => None,
    }
}

/// What two amounts come to, or `None` when they are of different things.
/// An amount of nothing counts as one. Measures of one kind are added in
/// their smallest unit and written in the large one from a thousand up.
fn added(have: (Option<f64>, &str), more: (Option<f64>, &str)) -> Option<(f64, String)> {
    let (have_quantity, have_unit) = (have.0.unwrap_or(1.0), have.1);
    let (more_quantity, more_unit) = (more.0.unwrap_or(1.0), more.1);
    if have_unit.to_lowercase() == more_unit.to_lowercase() {
        return Some((rounded(have_quantity + more_quantity), have_unit.to_owned()));
    }
    let ((kind, have_size), (other, more_size)) = (measure(have_unit)?, measure(more_unit)?);
    if kind != other {
        return None;
    }
    let total = have_quantity * have_size + more_quantity * more_size;
    Some(match (kind, total >= 1000.0) {
        ("mass", true) => (rounded(total / 1000.0), "kg".to_owned()),
        ("mass", false) => (rounded(total), "g".to_owned()),
        (_, true) => (rounded(total / 1000.0), "l".to_owned()),
        (_, false) => (rounded(total), "ml".to_owned()),
    })
}

/// Whether an amount in one unit can be booked into a stock counted in
/// another, and what it comes to there.
fn in_unit(quantity: f64, from: &str, to: &str) -> Option<f64> {
    if from.is_empty() || from.to_lowercase() == to.to_lowercase() {
        return Some(quantity);
    }
    let ((kind, from_size), (other, to_size)) = (measure(from)?, measure(to)?);
    (kind == other).then(|| rounded(quantity * from_size / to_size))
}

fn bought_id(list: &str, name: &str) -> String {
    let digest = Sha256::digest(format!("{list}\n{}", normalise(name)).as_bytes());
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    format!("bought-{hex}")
}

struct ListRow {
    id: String,
    name: String,
    kind: ListKind,
    owner: Option<String>,
    icon: String,
}

struct Entry {
    id: String,
    list: String,
    name: String,
    quantity: Option<f64>,
    unit: String,
    note: String,
    link: String,
    price: Option<f64>,
    stars: u8,
    section: String,
    item: Option<String>,
    done_at: Option<i64>,
    done_by: Option<String>,
    order: f64,
    by: String,
}

impl Entry {
    fn open(&self) -> bool {
        self.done_at.is_none()
    }

    /// The chosen section, or the guessed one.
    fn shown_section(&self) -> &str {
        if SECTIONS.contains(&self.section.as_str()) {
            &self.section
        } else {
            guess_section(&self.name)
        }
    }

    fn info(&self, shopping: bool) -> EntryInfo {
        EntryInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            quantity: self.quantity,
            unit: self.unit.clone(),
            note: self.note.clone(),
            link: self.link.clone(),
            price: self.price,
            stars: self.stars,
            section: if shopping {
                self.shown_section().to_owned()
            } else {
                String::new()
            },
            item: self.item.clone(),
            done_at: self.done_at,
            done_by: self.done_by.clone(),
            by: self.by.clone(),
        }
    }
}

/// What a new entry starts with; the rest is empty.
struct Fresh<'a> {
    name: String,
    quantity: Option<f64>,
    unit: String,
    item: Option<&'a str>,
    by: &'a str,
}

fn row_of(id: &str, record: &lafamilia_sync::Record) -> Option<ListRow> {
    Some(ListRow {
        id: id.to_owned(),
        name: text(record, "name").unwrap_or_default(),
        kind: ListKind::parse(&text(record, "type")?)?,
        owner: text(record, "owner").filter(|owner| !owner.is_empty()),
        icon: text(record, "icon").unwrap_or_default(),
    })
}

fn entry_of(id: &str, record: &lafamilia_sync::Record) -> Option<Entry> {
    Some(Entry {
        id: id.to_owned(),
        list: text(record, "list")?,
        name: text(record, "name").unwrap_or_default(),
        quantity: number(record, "quantity"),
        unit: text(record, "unit").unwrap_or_default(),
        note: text(record, "note").unwrap_or_default(),
        link: text(record, "link").unwrap_or_default(),
        price: number(record, "price"),
        stars: number(record, "stars").map_or(0, |stars| stars.clamp(0.0, 3.0) as u8),
        section: text(record, "section").unwrap_or_default(),
        item: text(record, "item").filter(|item| !item.is_empty()),
        done_at: number(record, "done_at").map(|at| at as i64),
        done_by: text(record, "done_by").filter(|by| !by.is_empty()),
        order: number(record, "order").unwrap_or(0.0),
        by: text(record, "by").unwrap_or_default(),
    })
}

fn by_order(a: &Entry, b: &Entry) -> std::cmp::Ordering {
    a.order.total_cmp(&b.order).then_with(|| a.id.cmp(&b.id))
}

/// Whether a field already holds the value, so that it need not be written.
fn unchanged(record: &lafamilia_sync::Record, field: &str, value: &Value) -> bool {
    match value {
        Value::Null => record.get(field).is_none(),
        Value::Number(n) => record.get(field).and_then(Value::as_f64) == n.as_f64(),
        other => record.get(field) == Some(other),
    }
}

impl Core {
    fn list_rows(&self, space: &str) -> Result<Vec<ListRow>, CoreError> {
        Ok(self
            .of_kind(space, LIST)?
            .iter()
            .filter_map(|(id, record)| row_of(id, record))
            .collect())
    }

    fn list_row(&self, space: &str, list: &str) -> Result<ListRow, CoreError> {
        self.list_rows(space)?
            .into_iter()
            .find(|row| row.id == list)
            .ok_or_else(|| invalid("there is no such list"))
    }

    /// The entries of one list, in order.
    fn entries_of(&self, space: &str, list: &str) -> Result<Vec<Entry>, CoreError> {
        let mut entries: Vec<Entry> = self
            .of_kind(space, ENTRY)?
            .iter()
            .filter_map(|(id, record)| entry_of(id, record))
            .filter(|entry| entry.list == list)
            .collect();
        entries.sort_by(by_order);
        Ok(entries)
    }

    fn entry(&self, space: &str, id: &str) -> Result<Entry, CoreError> {
        let record = self.one(space, ENTRY, id)?;
        entry_of(id, &record).ok_or_else(|| invalid("there is no such entry"))
    }

    fn next_order(entries: &[Entry]) -> f64 {
        entries
            .iter()
            .map(|entry| entry.order)
            .fold(0.0, f64::max)
            .floor()
            + 1.0
    }

    /// Adds to the open entry of the same product, or makes a new one.
    fn gather(&self, space: &str, list: &str, fresh: Fresh<'_>) -> Result<String, CoreError> {
        let key = normalise(&fresh.name);
        for entry in self.entries_of(space, list)? {
            if !entry.open() || normalise(&entry.name) != key {
                continue;
            }
            let Some((total, total_unit)) =
                added((entry.quantity, &entry.unit), (fresh.quantity, &fresh.unit))
            else {
                continue;
            };
            let mut fields = vec![("quantity", json!(total))];
            if total_unit != entry.unit {
                fields.push(("unit", json!(total_unit)));
            }
            if let (None, Some(item)) = (&entry.item, fresh.item) {
                fields.push(("item", json!(item)));
            }
            self.put(space, &entry.id, fields)?;
            return Ok(entry.id);
        }
        self.make_entry(space, list, fresh)
    }

    fn make_entry(&self, space: &str, list: &str, new: Fresh<'_>) -> Result<String, CoreError> {
        let order = Self::next_order(&self.entries_of(space, list)?);
        self.create(
            space,
            ENTRY,
            vec![
                ("list", json!(list)),
                ("name", json!(new.name)),
                ("quantity", json!(new.quantity)),
                ("unit", json!(new.unit)),
                ("note", json!("")),
                ("link", json!("")),
                ("price", json!(null)),
                ("stars", json!(0)),
                ("section", json!("")),
                ("item", json!(new.item.unwrap_or_default())),
                ("order", json!(order)),
                ("by", json!(new.by)),
                ("created", json!(now_millis())),
            ],
        )
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The lists of a space: shopping first, then the others, then
    /// wishlists (those of `person` first), each by name.
    pub fn lists(&self, space: String, person: String) -> Result<Vec<ListInfo>, CoreError> {
        let mut counts: HashMap<String, (u32, u32)> = HashMap::new();
        for (_, record) in self.of_kind(&space, ENTRY)? {
            if let Some(list) = text(&record, "list") {
                let count = counts.entry(list).or_default();
                if number(&record, "done_at").is_some() {
                    count.1 += 1;
                } else {
                    count.0 += 1;
                }
            }
        }
        let mut rows = self.list_rows(&space)?;
        rows.sort_by_key(|row| {
            let group = match row.kind {
                ListKind::Shopping => 0,
                ListKind::Custom => 1,
                ListKind::Wishes if row.owner.as_deref() == Some(person.as_str()) => 2,
                ListKind::Wishes => 3,
            };
            (group, row.name.to_lowercase(), row.id.clone())
        });
        Ok(rows
            .into_iter()
            .map(|row| {
                let (open, done) = counts.get(&row.id).copied().unwrap_or_default();
                ListInfo {
                    id: row.id,
                    name: row.name,
                    kind: row.kind,
                    owner: row.owner,
                    icon: row.icon,
                    open,
                    done,
                }
            })
            .collect())
    }

    /// The shopping list, which is made, with this name, if there is none.
    /// Every phone makes the same one.
    pub fn shopping_list(&self, space: String, name: String) -> Result<String, CoreError> {
        let mut shopping: Vec<String> = self
            .list_rows(&space)?
            .into_iter()
            .filter(|row| row.kind == ListKind::Shopping)
            .map(|row| row.id)
            .collect();
        shopping.sort();
        if shopping.iter().any(|id| id == SHOPPING_ID) {
            return Ok(SHOPPING_ID.to_owned());
        }
        if let Some(first) = shopping.into_iter().next() {
            return Ok(first);
        }
        self.put(
            &space,
            SHOPPING_ID,
            vec![
                ("kind", json!(LIST)),
                ("name", json!(named(&name)?)),
                ("type", json!(ListKind::Shopping.id())),
                ("owner", json!("")),
                ("icon", json!("")),
                ("created", json!(now_millis())),
            ],
        )?;
        Ok(SHOPPING_ID.to_owned())
    }

    /// A list opened.
    pub fn list(&self, space: String, id: String) -> Result<ListView, CoreError> {
        let row = self.list_row(&space, &id)?;
        let shopping = row.kind == ListKind::Shopping;
        let entries = self.entries_of(&space, &id)?;
        let info = ListInfo {
            open: entries.iter().filter(|entry| entry.open()).count() as u32,
            done: entries.iter().filter(|entry| !entry.open()).count() as u32,
            id: row.id,
            name: row.name,
            kind: row.kind,
            owner: row.owner,
            icon: row.icon,
        };
        let open = entries.iter().filter(|entry| entry.open());
        let open = if shopping {
            SECTIONS
                .iter()
                .filter_map(|section| {
                    let entries: Vec<EntryInfo> = open
                        .clone()
                        .filter(|entry| entry.shown_section() == *section)
                        .map(|entry| entry.info(true))
                        .collect();
                    (!entries.is_empty()).then(|| EntrySection {
                        section: (*section).to_owned(),
                        entries,
                    })
                })
                .collect()
        } else {
            let entries: Vec<EntryInfo> = open.map(|entry| entry.info(false)).collect();
            if entries.is_empty() {
                Vec::new()
            } else {
                vec![EntrySection {
                    section: String::new(),
                    entries,
                }]
            }
        };
        let mut done: Vec<&Entry> = entries.iter().filter(|entry| !entry.open()).collect();
        done.sort_by(|a, b| b.done_at.cmp(&a.done_at).then_with(|| a.id.cmp(&b.id)));
        Ok(ListView {
            info,
            open,
            done: done.into_iter().map(|entry| entry.info(shopping)).collect(),
        })
    }

    /// Makes a list or changes the one with `id`, and returns its id. Only
    /// what differs is written. A list keeps its kind.
    pub fn save_list(&self, space: String, draft: ListDraft) -> Result<String, CoreError> {
        let owner = match (draft.kind, draft.owner.as_deref().map(str::trim)) {
            (ListKind::Wishes, Some(owner)) if !owner.is_empty() => owner.to_owned(),
            (ListKind::Wishes, _) => return Err(invalid("a wishlist belongs to somebody")),
            (_, None | Some("")) => String::new(),
            _ => return Err(invalid("only a wishlist belongs to somebody")),
        };
        let fields = vec![
            ("name", json!(named(&draft.name)?)),
            ("owner", json!(owner)),
            ("icon", json!(short(&draft.icon, 40, "an icon")?)),
        ];
        if draft.id.is_empty() {
            let mut fields = fields;
            fields.push(("type", json!(draft.kind.id())));
            fields.push(("created", json!(now_millis())));
            return self.create(&space, LIST, fields);
        }
        let row = self.list_row(&space, &draft.id)?;
        if row.kind != draft.kind {
            return Err(invalid("a list keeps its kind"));
        }
        let record = self.one(&space, LIST, &draft.id)?;
        let changed: Vec<_> = fields
            .into_iter()
            .filter(|(field, value)| !unchanged(&record, field, value))
            .collect();
        self.put(&space, &draft.id, changed)?;
        Ok(draft.id)
    }

    /// Deletes a list with its entries and what was bought for it.
    pub fn delete_list(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, LIST, &id)?;
        for kind in [ENTRY, BOUGHT] {
            for (record_id, record) in self.of_kind(&space, kind)? {
                if text(&record, "list").as_deref() == Some(&id) {
                    self.remove(&space, &record_id)?;
                }
            }
        }
        self.remove(&space, &id)
    }

    /// Makes an entry or changes the one with `id`, and returns its id. Only
    /// what differs is written, so that somebody else's change to another
    /// property stands.
    pub fn save_entry(&self, space: String, draft: EntryDraft) -> Result<String, CoreError> {
        let list = self.list_row(&space, &draft.list)?;
        let wishes = list.kind == ListKind::Wishes;
        if !wishes && (draft.price.is_some() || draft.stars > 0) {
            return Err(invalid("only a wish has a price and stars"));
        }
        if draft.stars > MAX_STARS {
            return Err(invalid("a wish has 0 to 3 stars"));
        }
        let quantity = match draft.quantity {
            None => None,
            Some(quantity) if quantity > 0.0 => Some(amount(quantity, "a quantity")?),
            Some(_) => return Err(invalid("a quantity is more than zero")),
        };
        let price = draft
            .price
            .map(|price| amount(price, "a price"))
            .transpose()?;
        let section = draft.section.trim();
        if !section.is_empty() && !SECTIONS.contains(&section) {
            return Err(invalid("there is no such section of a shop"));
        }
        let item = draft.item.as_deref().filter(|item| !item.is_empty());
        if let Some(item) = item {
            self.one(&space, ITEM, item)?;
        }
        let fields = vec![
            ("name", json!(named(&draft.name)?)),
            ("quantity", json!(quantity)),
            ("unit", json!(short(&draft.unit, 12, "a unit")?)),
            ("note", json!(short(&draft.note, 2000, "a note")?)),
            ("link", json!(web_link(&draft.link)?)),
            ("price", json!(price)),
            ("stars", json!(draft.stars)),
            ("section", json!(section)),
            ("item", json!(item.unwrap_or_default())),
        ];
        if draft.id.is_empty() {
            let order = Self::next_order(&self.entries_of(&space, &draft.list)?);
            let mut fields = fields;
            fields.push(("list", json!(draft.list)));
            fields.push(("order", json!(order)));
            fields.push(("by", json!(short(&draft.by, 80, "a person")?)));
            fields.push(("created", json!(now_millis())));
            return self.create(&space, ENTRY, fields);
        }
        let before = self.entry(&space, &draft.id)?;
        if before.list != draft.list {
            return Err(invalid("an entry stays on its list"));
        }
        let record = self.one(&space, ENTRY, &draft.id)?;
        let changed: Vec<_> = fields
            .into_iter()
            .filter(|(field, value)| !unchanged(&record, field, value))
            .collect();
        self.put(&space, &draft.id, changed)?;
        Ok(draft.id)
    }

    pub fn delete_entry(&self, space: String, id: String) -> Result<(), CoreError> {
        self.entry(&space, &id)?;
        self.remove(&space, &id)
    }

    /// Puts an entry before another of its list, or at the end for `None`.
    /// It gets an order between its new neighbours, so that this one record
    /// changes and two phones that move different entries do not clash.
    pub fn move_entry(
        &self,
        space: String,
        id: String,
        before: Option<String>,
    ) -> Result<(), CoreError> {
        let moved = self.entry(&space, &id)?;
        let mut entries = self.entries_of(&space, &moved.list)?;
        entries.retain(|entry| entry.id != id);
        let at = match &before {
            Some(before) => entries
                .iter()
                .position(|entry| &entry.id == before)
                .ok_or_else(|| invalid("there is no such entry on that list"))?,
            None => entries.len(),
        };
        let below = at.checked_sub(1).map(|i| entries[i].order);
        let above = entries.get(at).map(|entry| entry.order);
        let order = match (below, above) {
            (None, None) => 1.0,
            (Some(below), None) => below.floor() + 1.0,
            (None, Some(above)) => above.ceil() - 1.0,
            (Some(below), Some(above)) => (below + above) / 2.0,
        };
        let crowded = [below, above]
            .into_iter()
            .flatten()
            .any(|neighbour| (neighbour - order).abs() < SMALLEST_GAP);
        if crowded {
            // Fifty halvings in one place: write the whole list again.
            entries.insert(at, moved);
            for (index, entry) in entries.iter().enumerate() {
                self.put(
                    &space,
                    &entry.id,
                    vec![("order", json!(index as f64 + 1.0))],
                )?;
            }
            return Ok(());
        }
        self.put(&space, &id, vec![("order", json!(order))])
    }

    /// Adds what a line says, such as `2 l Milch`. An entry of the same
    /// name that is still open grows instead; measures of one kind (g and
    /// kg, ml and l) are added with conversion. Returns the entry.
    pub fn add_quick(
        &self,
        space: String,
        list: String,
        line: String,
        person: String,
    ) -> Result<String, CoreError> {
        let row = self.list_row(&space, &list)?;
        let line = short(&line, 200, "a line")?;
        let read = read_amount(&line);
        let name = named(&read.text)?;
        let quantity = match read.quantity {
            Some(quantity) if quantity > 0.0 => Some(amount(quantity, "a quantity")?),
            Some(_) => return Err(invalid("a quantity is more than zero")),
            None => None,
        };
        let unit = short(&read.unit, 12, "a unit")?;
        let by = short(&person, 80, "a person")?;
        if row.kind == ListKind::Wishes {
            return self.make_entry(
                &space,
                &list,
                Fresh {
                    name,
                    quantity,
                    unit,
                    item: None,
                    by: &by,
                },
            );
        }
        self.gather(
            &space,
            &list,
            Fresh {
                name,
                quantity,
                unit,
                item: None,
                by: &by,
            },
        )
    }

    /// Puts what recipes need and the household has not got on a list:
    /// added to what is open there already, linked to the supply it is
    /// missing from. Returns how many things were missing.
    pub fn add_missing(
        &self,
        space: String,
        list: String,
        needs: Vec<Need>,
        person: String,
        today: String,
    ) -> Result<u32, CoreError> {
        let row = self.list_row(&space, &list)?;
        if row.kind == ListKind::Wishes {
            return Err(invalid("a wishlist is not for cooking"));
        }
        let by = short(&person, 80, "a person")?;
        let missing = self.missing(space.clone(), needs, today)?;
        for thing in &missing {
            self.gather(
                &space,
                &list,
                Fresh {
                    name: named(&thing.name)?,
                    quantity: thing.quantity,
                    unit: short(&thing.unit, 12, "a unit")?,
                    item: thing.item.as_deref(),
                    by: &by,
                },
            )?;
        }
        Ok(missing.len() as u32)
    }

    /// Ticks an entry off, or takes the tick back.
    pub fn tick_entry(
        &self,
        space: String,
        id: String,
        person: String,
        done: bool,
    ) -> Result<(), CoreError> {
        let entry = self.entry(&space, &id)?;
        if done == !entry.open() {
            return Ok(());
        }
        if done {
            let person = short(&person, 80, "a person")?;
            self.put(
                &space,
                &id,
                vec![("done_at", json!(now_millis())), ("done_by", json!(person))],
            )
        } else {
            self.put(
                &space,
                &id,
                vec![("done_at", json!(null)), ("done_by", json!(null))],
            )
        }
    }

    /// Products bought for this list before that are not open on it now,
    /// the most often bought first, then the latest. `prefix` has to start
    /// a word of the name; with none, these are the most usual ones.
    pub fn suggestions(
        &self,
        space: String,
        list: String,
        prefix: String,
        limit: u32,
    ) -> Result<Vec<String>, CoreError> {
        self.list_row(&space, &list)?;
        let open: HashSet<String> = self
            .entries_of(&space, &list)?
            .iter()
            .filter(|entry| entry.open())
            .map(|entry| normalise(&entry.name))
            .collect();
        let prefix = normalise(&prefix);
        let mut found: Vec<(f64, f64, String)> = self
            .of_kind(&space, BOUGHT)?
            .iter()
            .filter(|(_, record)| text(record, "list").as_deref() == Some(&list))
            .filter_map(|(_, record)| {
                let name = text(record, "name")?;
                let key = normalise(&name);
                let starts = prefix.is_empty()
                    || key == prefix
                    || key
                        .match_indices(' ')
                        .any(|(at, _)| key[at + 1..].starts_with(&prefix))
                    || key.starts_with(&prefix);
                (starts && !open.contains(&key)).then(|| {
                    (
                        number(record, "count").unwrap_or(0.0),
                        number(record, "last").unwrap_or(0.0),
                        name,
                    )
                })
            })
            .collect();
        found.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        Ok(found
            .into_iter()
            .take(limit as usize)
            .map(|(_, _, name)| name)
            .collect())
    }

    /// Puts every supply that is below its minimum and not on the list yet
    /// on it, as much as is missing. Returns how many were added.
    pub fn add_low_stock(
        &self,
        space: String,
        list: String,
        person: String,
        today: String,
    ) -> Result<u32, CoreError> {
        let row = self.list_row(&space, &list)?;
        if row.kind == ListKind::Wishes {
            return Err(invalid("a wishlist is not for supplies"));
        }
        let by = short(&person, 80, "a person")?;
        let open: Vec<Entry> = self
            .entries_of(&space, &list)?
            .into_iter()
            .filter(Entry::open)
            .collect();
        let linked: HashSet<&str> = open.iter().filter_map(|e| e.item.as_deref()).collect();
        let names: HashSet<String> = open.iter().map(|e| normalise(&e.name)).collect();
        let mut added = 0;
        for item in self.low_stock(space.clone(), today)? {
            if linked.contains(item.id.as_str()) || names.contains(&normalise(&item.name)) {
                continue;
            }
            let missing = rounded(item.minimum - item.quantity);
            if missing <= 0.0 {
                continue;
            }
            self.make_entry(
                &space,
                &list,
                Fresh {
                    name: item.name,
                    quantity: Some(missing),
                    unit: item.unit,
                    item: Some(&item.id),
                    by: &by,
                },
            )?;
            added += 1;
        }
        Ok(added)
    }

    /// The shopping is done: ticked entries go. Those that came from a
    /// supply are booked into it (no quantity counts as one; an amount that
    /// cannot be counted in the supply's unit is not booked), and all are
    /// remembered as bought. Returns how many went into the inventory.
    pub fn finish_shopping(
        &self,
        space: String,
        list: String,
        person: String,
    ) -> Result<u32, CoreError> {
        let row = self.list_row(&space, &list)?;
        if row.kind == ListKind::Wishes {
            return Err(invalid("a wish is not shopped for"));
        }
        short(&person, 80, "a person")?;
        let ticked: Vec<Entry> = self
            .entries_of(&space, &list)?
            .into_iter()
            .filter(|entry| !entry.open())
            .collect();
        let supplies: HashMap<String, String> = self
            .of_kind(&space, ITEM)?
            .iter()
            .map(|(id, record)| (id.clone(), text(record, "unit").unwrap_or_default()))
            .collect();
        let mut stocked = 0;
        for entry in &ticked {
            let Some((item, unit)) = entry
                .item
                .as_ref()
                .and_then(|item| supplies.get(item).map(|unit| (item, unit)))
            else {
                continue;
            };
            if let Some(change) = in_unit(entry.quantity.unwrap_or(1.0), &entry.unit, unit) {
                self.book(&space, item, change)?;
                stocked += 1;
            }
        }
        let history: HashMap<String, lafamilia_sync::Record> =
            self.of_kind(&space, BOUGHT)?.into_iter().collect();
        let now = now_millis();
        for entry in &ticked {
            let id = bought_id(&list, &entry.name);
            let count = history
                .get(&id)
                .and_then(|r| number(r, "count"))
                .unwrap_or(0.0)
                + 1.0;
            self.put(
                &space,
                &id,
                vec![
                    ("kind", json!(BOUGHT)),
                    ("list", json!(list)),
                    ("name", json!(entry.name)),
                    ("section", json!(entry.shown_section())),
                    ("count", json!(count)),
                    ("last", json!(now)),
                ],
            )?;
        }
        for entry in &ticked {
            self.remove(&space, &entry.id)?;
        }
        Ok(stocked)
    }

    /// A copy of a list under a new name with everything open again, for a
    /// packing list that is used trip after trip.
    pub fn copy_list(&self, space: String, id: String, name: String) -> Result<String, CoreError> {
        let row = self.list_row(&space, &id)?;
        if row.kind == ListKind::Wishes {
            return Err(invalid(
                "a wishlist belongs to one person and is not copied",
            ));
        }
        let name = named(&name)?;
        let copy = self.create(
            &space,
            LIST,
            vec![
                ("name", json!(name)),
                ("type", json!(row.kind.id())),
                ("owner", json!("")),
                ("icon", json!(row.icon)),
                ("created", json!(now_millis())),
            ],
        )?;
        for entry in self.entries_of(&space, &id)? {
            self.create(
                &space,
                ENTRY,
                vec![
                    ("list", json!(copy)),
                    ("name", json!(entry.name)),
                    ("quantity", json!(entry.quantity)),
                    ("unit", json!(entry.unit)),
                    ("note", json!(entry.note)),
                    ("link", json!(entry.link)),
                    ("price", json!(entry.price)),
                    ("stars", json!(entry.stars)),
                    ("section", json!(entry.section)),
                    ("item", json!(entry.item.unwrap_or_default())),
                    ("order", json!(entry.order)),
                    ("by", json!(entry.by)),
                    ("created", json!(now_millis())),
                ],
            )?;
        }
        Ok(copy)
    }

    /// Makes a link to a wishlist's page, for people who have no account.
    /// The answer holds the address, once. The server refuses the list's
    /// owner, whose page would show what is taken: another adult makes it.
    pub async fn share_wishlist(
        &self,
        space: String,
        list: String,
    ) -> Result<ShareInfo, CoreError> {
        self.wishes_only(&space, &list)?;
        let share: WishShare = self
            .call(
                "POST",
                &wish_path(&space, &list, wish_paths::SHARES)?,
                None::<&()>,
            )
            .await?;
        Ok(share.into())
    }

    /// The shares of a wishlist the signed-in person made, and all of them
    /// for a household's admin. Their addresses are not among them.
    pub async fn wishlist_shares(
        &self,
        space: String,
        list: String,
    ) -> Result<Vec<ShareInfo>, CoreError> {
        let answer: WishShares = self
            .call(
                "GET",
                &wish_path(&space, &list, wish_paths::SHARES)?,
                None::<&()>,
            )
            .await?;
        Ok(answer.shares.into_iter().map(ShareInfo::from).collect())
    }

    /// Ends a share: its address stops working.
    pub async fn unshare_wishlist(
        &self,
        space: String,
        list: String,
        id: String,
    ) -> Result<(), CoreError> {
        let url = format!(
            "{}{}/{}",
            self.server()?.url,
            wish_path(&space, &list, wish_paths::SHARES)?,
            path_segment(&id)?
        );
        let response = self.authorized("DELETE", &url, None).await?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(refusal(&response))
        }
    }

    /// Who has promised which wish. The server refuses the list's owner.
    pub async fn reservations(
        &self,
        space: String,
        list: String,
    ) -> Result<Vec<ReservationInfo>, CoreError> {
        let answer: Reservations = self
            .call(
                "GET",
                &wish_path(&space, &list, wish_paths::RESERVATIONS)?,
                None::<&()>,
            )
            .await?;
        Ok(answer
            .reservations
            .into_iter()
            .map(|r| ReservationInfo {
                entry: r.entry,
                name: r.name,
            })
            .collect())
    }

    /// Promises a wish (`on`) or takes the promise back. A member of the
    /// household may, but not the list's owner.
    pub async fn reserve(
        &self,
        space: String,
        list: String,
        entry: String,
        on: bool,
    ) -> Result<(), CoreError> {
        let url = format!(
            "{}{}",
            self.server()?.url,
            wish_path(&space, &list, wish_paths::RESERVATIONS)?
        );
        let body = serde_json::to_vec(&Reserve {
            entry: path_segment(&entry)?.to_owned(),
            on,
        })
        .map_err(|e| invalid(&e.to_string()))?;
        let response = self.authorized("POST", &url, Some(&body)).await?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(refusal(&response))
        }
    }
}

impl Core {
    /// The list has to be a wishlist.
    fn wishes_only(&self, space: &str, list: &str) -> Result<(), CoreError> {
        match self.list_row(space, list)?.kind {
            ListKind::Wishes => Ok(()),
            _ => Err(invalid("only a wishlist can be shared")),
        }
    }
}

fn wish_path(space: &str, list: &str, tail: &str) -> Result<String, CoreError> {
    Ok(format!(
        "{}/{}{}/{}{tail}",
        feed_paths::SPACES,
        path_segment(space)?,
        wish_paths::WISHLISTS,
        path_segment(list)?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lafamilia_model::OTHER;

    #[test]
    fn measures_of_one_kind_are_added_in_the_large_unit_from_a_thousand() {
        assert_eq!(
            added((Some(500.0), "g"), (Some(1.0), "kg")),
            Some((1.5, "kg".into()))
        );
        assert_eq!(
            added((Some(200.0), "g"), (Some(300.0), "g")),
            Some((500.0, "g".into()))
        );
        assert_eq!(
            added((Some(1.0), "l"), (Some(250.0), "ml")),
            Some((1.25, "l".into()))
        );
        assert_eq!(
            added((Some(0.2), "l"), (Some(300.0), "ml")),
            Some((500.0, "ml".into()))
        );
        assert_eq!(added((None, ""), (None, "")), Some((2.0, String::new())));
        assert_eq!(
            added((None, "Bund"), (Some(2.0), "bund")),
            Some((3.0, "Bund".into()))
        );
        assert_eq!(added((Some(1.0), "g"), (Some(1.0), "ml")), None);
        assert_eq!(added((Some(1.0), "kg"), (Some(1.0), "")), None);
        assert_eq!(added((Some(1.0), "Bund"), (Some(1.0), "Stück")), None);
    }

    #[test]
    fn amounts_are_booked_in_the_unit_of_the_supply() {
        assert_eq!(in_unit(500.0, "g", "kg"), Some(0.5));
        assert_eq!(in_unit(2.0, "", "kg"), Some(2.0));
        assert_eq!(in_unit(2.0, "kg", "kg"), Some(2.0));
        assert_eq!(in_unit(1.0, "l", "g"), None);
        assert_eq!(in_unit(1.0, "Bund", "kg"), None);
    }

    #[test]
    fn only_web_addresses_are_links() {
        assert!(web_link("https://example.org/a?b=c").is_ok());
        assert!(web_link("http://example.org").is_ok());
        assert_eq!(web_link("").unwrap(), "");
        for wrong in [
            "javascript:alert(1)",
            "ftp://example.org",
            "example.org",
            "https://",
            "data:text/html,x",
            "file:///etc/passwd",
        ] {
            assert!(web_link(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_product_has_one_history_record_however_it_is_typed() {
        assert_eq!(bought_id("l", "Käse"), bought_id("l", " kaese "));
        assert_ne!(bought_id("l", "Käse"), bought_id("m", "Käse"));
        assert_ne!(bought_id("l", "Käse"), bought_id("l", "Quark"));
    }

    #[test]
    fn paths_to_the_wishlists_are_plain() {
        assert_eq!(
            wish_path("a", "b", wish_paths::SHARES).unwrap(),
            "/v1/spaces/a/wishlists/b/shares"
        );
        assert!(wish_path("a", "../b", wish_paths::SHARES).is_err());
    }

    #[test]
    fn other_is_the_last_section() {
        assert_eq!(SECTIONS.last(), Some(&OTHER));
    }
}
