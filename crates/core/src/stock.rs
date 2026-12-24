//! What the household owns and where it is. Things lie in places: a room
//! of the plan, a piece of furniture in it, and boxes, which can hold
//! further boxes. How many there are is the sum of stock movements, which
//! are never changed once written, so that two phones that take from the
//! same shelf offline both count.

use std::collections::{HashMap, HashSet};

use serde_json::json;

use crate::family::now_millis;
use crate::home::{named, number, text};
use crate::photos::{photo_change, photo_in, photo_of};
use crate::{Core, CoreError};

const ITEM: &str = "item";
const BOX: &str = "box";
const STOCK: &str = "stock";

/// What a label for a place says, before the place's id.
const LABEL: &str = "lafamilia:place:";
/// Expiring within this many days counts as soon.
const SOON_DAYS: i32 = 7;
/// How deep places may nest, against loops that two phones made together.
const DEEPEST: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PlaceKind {
    Room,
    Furniture,
    Box,
}

/// A place things can be in.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PlaceStep {
    pub id: String,
    pub kind: PlaceKind,
    /// May be empty for furniture: then the shape names it.
    pub name: String,
    /// For furniture, one of [`crate::furniture_shapes`]; empty otherwise.
    pub shape: String,
}

/// A place with what it holds and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PlaceInfo {
    pub place: PlaceStep,
    /// Where it is, from the room down; without the place itself.
    pub path: Vec<PlaceStep>,
    /// The storey it is on; `None` for a box that lies nowhere.
    pub level: Option<i32>,
    /// How many things are in it, boxes inside it included.
    pub items: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ExpiryState {
    Expired,
    /// Within a week.
    Soon,
    Fine,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ItemInfo {
    pub id: String,
    pub name: String,
    /// What it is counted in; empty: pieces.
    pub unit: String,
    pub quantity: f64,
    /// Below this the stock runs low; 0: no minimum.
    pub minimum: f64,
    pub low: bool,
    /// The day it is best before, `YYYY-MM-DD`.
    pub best_before: Option<String>,
    /// Days from today to that day; negative once it has passed.
    pub days_left: Option<i32>,
    pub expiry: Option<ExpiryState>,
    pub barcode: String,
    pub note: String,
    /// The place it is in; `None` when it has none, or its place is gone.
    pub place: Option<String>,
    /// Where it is, from the room down to its place.
    pub path: Vec<PlaceStep>,
    pub level: Option<i32>,
    /// The name of its photo (see [`Core::photo_path`]); empty: none.
    pub photo: String,
}

/// One place opened: what lies in it directly.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PlaceView {
    /// The place itself; `None` for the home as a whole.
    pub here: Option<PlaceInfo>,
    /// The places in it. For the whole home: its rooms, and boxes that lie
    /// nowhere.
    pub places: Vec<PlaceInfo>,
    /// The things in it. For the whole home: those without a place.
    pub items: Vec<ItemInfo>,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FoundThings {
    pub places: Vec<PlaceInfo>,
    pub items: Vec<ItemInfo>,
}

/// What a scanned code turned out to be.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Scanned {
    /// A label of one of the home's places.
    Place { place: String },
    /// A product the household has: its id.
    Item { item: String },
    /// A product it has not got yet; the code is its barcode.
    Unknown { barcode: String },
    /// A label of a place that no longer exists, or of another household.
    Gone,
}

/// A thing as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ItemDraft {
    pub id: String,
    pub name: String,
    pub unit: String,
    /// How many there are now. When it differs from the count, the
    /// difference is booked as a movement.
    pub quantity: f64,
    pub minimum: f64,
    pub best_before: Option<String>,
    pub barcode: String,
    pub note: String,
    pub place: Option<String>,
    /// The name of its photo from [`Core::add_photo`]; empty: none. Saving
    /// with another one replaces it, so a thing that has a photo is saved
    /// with it.
    pub photo: String,
}

/// What a label stuck on a place says, to print as a QR code.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn place_label(place: String) -> String {
    format!("{LABEL}{place}")
}

/// The day number of a date `YYYY-MM-DD`, counted from 1970-01-01.
fn day_number(date: &str) -> Option<i64> {
    let mut parts = date.trim().splitn(3, '-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if year.len() != 4 || month.len() != 2 || day.len() != 2 {
        return None;
    }
    let (year, month, day): (i64, i64, i64) =
        (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let length = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return None,
    };
    if !(1..=length).contains(&day) {
        return None;
    }
    // Howard Hinnant's days_from_civil.
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    Some(era * 146_097 + of_cycle - 719_468)
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(invalid(&format!("{what} has at most {most} characters")));
    }
    Ok(text.to_owned())
}

fn amount(value: f64, what: &str) -> Result<f64, CoreError> {
    if !value.is_finite() || !(0.0..=1e9).contains(&value) {
        return Err(invalid(&format!("{what} is a number from zero up")));
    }
    Ok(value)
}

/// One place as the inventory knows it.
struct Place {
    step: PlaceStep,
    /// What it is in: a furniture's room, a box's place.
    parent: Option<String>,
    level: Option<i32>,
}

/// The whole inventory of a space, read once.
struct Inventory {
    places: HashMap<String, Place>,
    /// Rooms in the plan's order, then furniture, then boxes by name.
    order: Vec<String>,
    items: Vec<ItemInfo>,
}

impl Inventory {
    /// The chain of places from the room down to `id`, `id` included.
    /// Stops at a place that is gone, and at a loop.
    fn path(&self, id: &str) -> Vec<PlaceStep> {
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut at = Some(id.to_owned());
        while let Some(id) = at {
            if !seen.insert(id.clone()) || path.len() >= DEEPEST {
                break;
            }
            let Some(place) = self.places.get(&id) else {
                break;
            };
            path.push(place.step.clone());
            at = place.parent.clone();
        }
        path.reverse();
        path
    }

    fn level(&self, id: &str) -> Option<i32> {
        let top = self.path(id).into_iter().next()?;
        self.places.get(&top.id)?.level
    }

    fn info(&self, id: &str) -> Option<PlaceInfo> {
        let place = self.places.get(id)?;
        let mut path = self.path(id);
        path.pop();
        let items = self
            .items
            .iter()
            .filter(|item| item.path.iter().any(|step| step.id == id))
            .count() as u32;
        Some(PlaceInfo {
            place: place.step.clone(),
            path,
            level: self.level(id),
            items,
        })
    }

    /// The places directly in `parent`; for `None`, the rooms and the
    /// boxes that lie nowhere.
    fn children(&self, parent: Option<&str>) -> Vec<PlaceInfo> {
        self.order
            .iter()
            .filter(|id| {
                let place = &self.places[*id];
                match parent {
                    Some(parent) => place.parent.as_deref() == Some(parent),
                    None => place.step.kind != PlaceKind::Furniture && place.parent.is_none(),
                }
            })
            .filter_map(|id| self.info(id))
            .collect()
    }
}

impl Core {
    fn inventory(&self, space: &str, today: &str) -> Result<Inventory, CoreError> {
        let today = day_number(today).ok_or_else(|| invalid("today is a date YYYY-MM-DD"))?;
        let plan = self.home_plan(space.to_owned())?;
        let mut places = HashMap::new();
        let mut order = Vec::new();
        for room in &plan.rooms {
            order.push(room.id.clone());
            places.insert(
                room.id.clone(),
                Place {
                    step: PlaceStep {
                        id: room.id.clone(),
                        kind: PlaceKind::Room,
                        name: room.name.clone(),
                        shape: String::new(),
                    },
                    parent: None,
                    level: Some(room.level),
                },
            );
        }
        for room in &plan.rooms {
            let mut furniture: Vec<_> = room.furniture.iter().collect();
            furniture.sort_by(|a, b| {
                (a.name.to_lowercase(), &a.shape, &a.id).cmp(&(
                    b.name.to_lowercase(),
                    &b.shape,
                    &b.id,
                ))
            });
            for piece in furniture {
                order.push(piece.id.clone());
                places.insert(
                    piece.id.clone(),
                    Place {
                        step: PlaceStep {
                            id: piece.id.clone(),
                            kind: PlaceKind::Furniture,
                            name: piece.name.clone(),
                            shape: piece.shape.clone(),
                        },
                        parent: Some(room.id.clone()),
                        level: None,
                    },
                );
            }
        }
        let mut boxes = self.of_kind(space, BOX)?;
        boxes.sort_by(|(a_id, a), (b_id, b)| {
            (text(a, "name").unwrap_or_default().to_lowercase(), a_id)
                .cmp(&(text(b, "name").unwrap_or_default().to_lowercase(), b_id))
        });
        for (id, record) in &boxes {
            order.push(id.clone());
            places.insert(
                id.clone(),
                Place {
                    step: PlaceStep {
                        id: id.clone(),
                        kind: PlaceKind::Box,
                        name: text(record, "name").unwrap_or_default(),
                        shape: String::new(),
                    },
                    parent: text(record, "place").filter(|place| !place.is_empty()),
                    level: None,
                },
            );
        }
        // A box whose place is gone lies nowhere.
        let known: HashSet<String> = places.keys().cloned().collect();
        for place in places.values_mut() {
            if place
                .parent
                .as_ref()
                .is_some_and(|parent| !known.contains(parent))
            {
                place.parent = None;
            }
        }
        // Two phones can put box A into B and B into A at the same time.
        // The loop is cut at the box with the smallest id, the same on
        // every phone.
        for (id, _) in &boxes {
            let mut chain = Vec::new();
            let mut at = Some(id.clone());
            while let Some(here) = at {
                if let Some(start) = chain.iter().position(|seen| seen == &here) {
                    let smallest = chain[start..].iter().min().cloned();
                    if let Some(place) = smallest.and_then(|smallest| places.get_mut(&smallest)) {
                        place.parent = None;
                    }
                    break;
                }
                chain.push(here.clone());
                at = places.get(&here).and_then(|place| place.parent.clone());
            }
        }

        let mut counts: HashMap<String, f64> = HashMap::new();
        for (_, movement) in self.of_kind(space, STOCK)? {
            if let (Some(item), Some(change)) =
                (text(&movement, "item"), number(&movement, "change"))
            {
                *counts.entry(item).or_default() += change;
            }
        }
        let mut inventory = Inventory {
            places,
            order,
            items: Vec::new(),
        };
        let mut items = Vec::new();
        for (id, record) in self.of_kind(space, ITEM)? {
            let place = text(&record, "place").filter(|place| inventory.places.contains_key(place));
            let best_before =
                text(&record, "best_before").filter(|date| day_number(date).is_some());
            let days_left = best_before
                .as_deref()
                .and_then(day_number)
                .map(|day| (day - today).clamp(-99_999, 99_999) as i32);
            // Sums of fractions, such as 0.1 + 0.2, are rounded back.
            let quantity = (counts.get(&id).copied().unwrap_or(0.0) * 1000.0).round() / 1000.0;
            let minimum = number(&record, "minimum").unwrap_or(0.0).max(0.0);
            items.push(ItemInfo {
                name: text(&record, "name").unwrap_or_default(),
                unit: text(&record, "unit").unwrap_or_default(),
                quantity,
                minimum,
                low: minimum > 0.0 && quantity < minimum,
                best_before,
                days_left,
                expiry: days_left.map(|days| match days {
                    ..0 => ExpiryState::Expired,
                    0..=SOON_DAYS => ExpiryState::Soon,
                    _ => ExpiryState::Fine,
                }),
                barcode: text(&record, "barcode").unwrap_or_default(),
                note: text(&record, "note").unwrap_or_default(),
                path: place
                    .as_deref()
                    .map(|place| inventory.path(place))
                    .unwrap_or_default(),
                level: place.as_deref().and_then(|place| inventory.level(place)),
                photo: photo_in(&record),
                place,
                id,
            });
        }
        items.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
        inventory.items = items;
        Ok(inventory)
    }

    /// A place that things can be put into, or an error.
    fn check_place(
        &self,
        space: &str,
        place: Option<&str>,
        today: &str,
    ) -> Result<Inventory, CoreError> {
        let inventory = self.inventory(space, today)?;
        if let Some(place) = place
            && !inventory.places.contains_key(place)
        {
            return Err(invalid("there is no such place"));
        }
        Ok(inventory)
    }

    pub(crate) fn book(&self, space: &str, item: &str, change: f64) -> Result<(), CoreError> {
        if change == 0.0 {
            return Ok(());
        }
        self.create(
            space,
            STOCK,
            vec![
                ("item", json!(item)),
                ("change", json!(change)),
                ("at", json!(now_millis())),
            ],
        )?;
        Ok(())
    }

    /// Every thing in the inventory, with what there is of it.
    pub(crate) fn stock_items(&self, space: &str, today: &str) -> Result<Vec<ItemInfo>, CoreError> {
        Ok(self.inventory(space, today)?.items)
    }

    /// The room or piece of furniture that a place is, or is in: what the
    /// 3D view can show.
    pub(crate) fn home_spot(&self, space: &str, place: &str) -> Result<Option<String>, CoreError> {
        // Any date will do: only the places are asked for.
        let inventory = self.inventory(space, "2000-01-01")?;
        let id = inventory
            .items
            .iter()
            .find(|item| item.id == place)
            .map_or(Some(place), |item| item.place.as_deref());
        let Some(id) = id else { return Ok(None) };
        Ok(inventory
            .path(id)
            .into_iter()
            .rev()
            .find(|step| step.kind != PlaceKind::Box)
            .map(|step| step.id))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// A place opened: what is in it. `None`: the home as a whole.
    /// `today` is the phone's date, `YYYY-MM-DD`; best-before dates are
    /// counted from it.
    pub fn inventory_place(
        &self,
        space: String,
        place: Option<String>,
        today: String,
    ) -> Result<PlaceView, CoreError> {
        let inventory = self.check_place(&space, place.as_deref(), &today)?;
        let here = place.as_deref().and_then(|place| inventory.info(place));
        let places = inventory.children(place.as_deref());
        let items = inventory
            .items
            .iter()
            .filter(|item| item.place == place)
            .cloned()
            .collect();
        Ok(PlaceView {
            here,
            places,
            items,
        })
    }

    /// Every place, rooms first: to choose where something goes.
    pub fn inventory_places(&self, space: String) -> Result<Vec<PlaceInfo>, CoreError> {
        let inventory = self.inventory(&space, "2000-01-01")?;
        Ok(inventory
            .order
            .iter()
            .filter_map(|id| inventory.info(id))
            .collect())
    }

    /// Things and boxes whose names, notes, barcodes or places hold every
    /// word of `query`, whatever the case.
    pub fn find_things(
        &self,
        space: String,
        query: String,
        today: String,
    ) -> Result<FoundThings, CoreError> {
        let inventory = self.inventory(&space, &today)?;
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        if words.is_empty() {
            return Ok(FoundThings {
                places: Vec::new(),
                items: Vec::new(),
            });
        }
        let matches = |texts: Vec<&str>| {
            let texts: Vec<String> = texts.into_iter().map(str::to_lowercase).collect();
            words
                .iter()
                .all(|word| texts.iter().any(|text| text.contains(word.as_str())))
        };
        let items = inventory
            .items
            .iter()
            .filter(|item| {
                let mut texts = vec![
                    item.name.as_str(),
                    item.note.as_str(),
                    item.barcode.as_str(),
                ];
                texts.extend(item.path.iter().map(|step| step.name.as_str()));
                matches(texts)
            })
            .cloned()
            .collect();
        let places = inventory
            .order
            .iter()
            .filter(|id| inventory.places[*id].step.kind == PlaceKind::Box)
            .filter_map(|id| inventory.info(id))
            .filter(|info| {
                let mut texts = vec![info.place.name.as_str()];
                texts.extend(info.path.iter().map(|step| step.name.as_str()));
                matches(texts)
            })
            .collect();
        Ok(FoundThings { places, items })
    }

    /// Things that are past or near their best-before day: those within
    /// `within_days` from today, the oldest first.
    pub fn expiring_items(
        &self,
        space: String,
        today: String,
        within_days: u32,
    ) -> Result<Vec<ItemInfo>, CoreError> {
        let mut items: Vec<ItemInfo> = self
            .inventory(&space, &today)?
            .items
            .into_iter()
            .filter(|item| item.quantity > 0.0)
            .filter(|item| {
                item.days_left
                    .is_some_and(|days| i64::from(days) <= i64::from(within_days))
            })
            .collect();
        items.sort_by_key(|item| item.days_left);
        Ok(items)
    }

    /// Things with fewer than their minimum.
    pub fn low_stock(&self, space: String, today: String) -> Result<Vec<ItemInfo>, CoreError> {
        Ok(self
            .inventory(&space, &today)?
            .items
            .into_iter()
            .filter(|item| item.low)
            .collect())
    }

    /// One thing.
    pub fn item(&self, space: String, item: String, today: String) -> Result<ItemInfo, CoreError> {
        self.inventory(&space, &today)?
            .items
            .into_iter()
            .find(|found| found.id == item)
            .ok_or_else(|| invalid("there is no such thing"))
    }

    /// What a code the camera read means here: a place's label, a product
    /// the household has, or a new product.
    pub fn scanned(
        &self,
        space: String,
        code: String,
        today: String,
    ) -> Result<Scanned, CoreError> {
        let code = code.trim();
        let inventory = self.inventory(&space, &today)?;
        if let Some(place) = code.strip_prefix(LABEL) {
            return Ok(if inventory.places.contains_key(place) {
                Scanned::Place {
                    place: place.to_owned(),
                }
            } else {
                Scanned::Gone
            });
        }
        if code.is_empty() || code.chars().count() > 64 {
            return Err(invalid("that is no barcode"));
        }
        Ok(
            match inventory
                .items
                .into_iter()
                .find(|item| item.barcode == code)
            {
                Some(item) => Scanned::Item { item: item.id },
                None => Scanned::Unknown {
                    barcode: code.to_owned(),
                },
            },
        )
    }

    /// Makes a thing or changes it, and returns its id. Only what differs
    /// is written, so that somebody else's change to another property
    /// stands.
    pub fn save_item(
        &self,
        space: String,
        draft: ItemDraft,
        today: String,
    ) -> Result<String, CoreError> {
        let inventory = self.check_place(&space, draft.place.as_deref(), &today)?;
        let best_before = match draft.best_before.as_deref().map(str::trim) {
            None | Some("") => String::new(),
            Some(date) => {
                day_number(date)
                    .ok_or_else(|| invalid("a best-before day is a date YYYY-MM-DD"))?;
                date.to_owned()
            }
        };
        let quantity = amount(draft.quantity, "a quantity")?;
        let photo = photo_of(&draft.photo)?;
        let mut fields = vec![
            ("name", json!(named(&draft.name)?)),
            ("unit", json!(short(&draft.unit, 12, "a unit")?)),
            ("minimum", json!(amount(draft.minimum, "a minimum")?)),
            ("best_before", json!(best_before)),
            ("barcode", json!(short(&draft.barcode, 64, "a barcode")?)),
            ("note", json!(short(&draft.note, 2000, "a note")?)),
            ("place", json!(draft.place.unwrap_or_default())),
        ];
        if draft.id.is_empty() {
            fields.extend(photo_change(None, &photo));
            let id = self.create(&space, ITEM, fields)?;
            self.book(&space, &id, quantity)?;
            return Ok(id);
        }
        let before = inventory
            .items
            .iter()
            .find(|item| item.id == draft.id)
            .ok_or_else(|| invalid("there is no such thing"))?;
        let record = self.one(&space, ITEM, &draft.id)?;
        fields.extend(photo_change(Some(&record), &photo));
        let changed: Vec<_> = fields
            .into_iter()
            .filter(|(field, value)| record.get(field) != Some(value))
            .collect();
        self.put(&space, &draft.id, changed)?;
        self.book(&space, &draft.id, quantity - before.quantity)?;
        Ok(draft.id)
    }

    /// Takes some (`by` below zero) or adds some. Fewer than none is
    /// refused.
    pub fn change_stock(
        &self,
        space: String,
        item: String,
        by: f64,
        today: String,
    ) -> Result<(), CoreError> {
        if !by.is_finite() {
            return Err(invalid("a change is a number"));
        }
        let now = self.item(space.clone(), item.clone(), today)?;
        if now.quantity + by < -1e-9 {
            return Err(invalid("there are not that many"));
        }
        self.book(&space, &item, by)
    }

    /// Deletes a thing and its movements.
    pub fn delete_item(&self, space: String, item: String) -> Result<(), CoreError> {
        self.one(&space, ITEM, &item)?;
        for (id, movement) in self.of_kind(&space, STOCK)? {
            if text(&movement, "item").as_deref() == Some(&item) {
                self.remove(&space, &id)?;
            }
        }
        self.remove(&space, &item)
    }

    /// Makes a box, or changes the one with `id`, and returns its id. A box
    /// cannot go into itself, nor into a box inside it.
    pub fn save_box(
        &self,
        space: String,
        id: Option<String>,
        name: String,
        place: Option<String>,
    ) -> Result<String, CoreError> {
        let inventory = self.check_place(&space, place.as_deref(), "2000-01-01")?;
        if let (Some(id), Some(place)) = (&id, &place)
            && inventory.path(place).iter().any(|step| &step.id == id)
        {
            return Err(invalid("a box cannot go into itself"));
        }
        let fields = vec![
            ("name", json!(named(&name)?)),
            ("place", json!(place.unwrap_or_default())),
        ];
        match id {
            Some(id) => {
                self.one(&space, BOX, &id)?;
                self.put(&space, &id, fields)?;
                Ok(id)
            }
            None => self.create(&space, BOX, fields),
        }
    }

    /// Deletes a box. What was in it moves to where the box was.
    pub fn delete_box(&self, space: String, id: String) -> Result<(), CoreError> {
        let record = self.one(&space, BOX, &id)?;
        let parent = text(&record, "place").unwrap_or_default();
        for kind in [ITEM, BOX] {
            for (inside, record) in self.of_kind(&space, kind)? {
                if text(&record, "place").as_deref() == Some(&id) {
                    self.put(&space, &inside, vec![("place", json!(parent))])?;
                }
            }
        }
        self.remove(&space, &id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_count_in_days() {
        assert_eq!(day_number("1970-01-01"), Some(0));
        assert_eq!(day_number("2000-03-01"), Some(11_017));
        assert_eq!(
            day_number("2024-02-29")
                .zip(day_number("2024-03-01"))
                .map(|(a, b)| b - a),
            Some(1)
        );
        for wrong in [
            "2023-02-29",
            "2024-13-01",
            "2024-1-01",
            "yesterday",
            "2024-04-31",
        ] {
            assert_eq!(day_number(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn labels_name_their_place() {
        assert_eq!(place_label("abc".to_owned()), "lafamilia:place:abc");
    }
}
