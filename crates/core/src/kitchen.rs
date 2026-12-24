//! The kitchen: recipes, the meal plan, cooking and what is missing.
//!
//! A recipe is a `recipe` record; its ingredients are `ingredient` records
//! and its steps `recipe_step` records that name it. A `meal` puts a recipe
//! (or just a title) on a day and a slot; a `cooked` record says it was
//! cooked, so that how often and when are counted, never stored. What a
//! recipe needs is compared with the inventory ([`crate::stock`]) by name
//! and unit: nothing is booked from the inventory but what a person
//! confirms when they cook.
//!
//! The rules for lines, amounts, times and web pages are in
//! `lafamilia_model::recipe`; the rules for when two names are the same
//! thing are in [`names`]. Like the other modules a save writes only what
//! differs, so that somebody else's change to another property stands.

mod names;

use std::collections::{HashMap, HashSet};

use lafamilia_model::Day;
use lafamilia_model::recipe::{
    Dimension, ImportedRecipe, ReadIngredient, Unit, import, read_ingredient, read_timers,
    render_ingredient, scale, show_quantity, to_metric,
};
use lafamilia_sync::Record;
use serde_json::{Value, json};
use url::{Host, Url};

use crate::family::now_millis;
use crate::home::{number, text};
use crate::photos::{photo_change, photo_in, photo_of};
use crate::platform::{HttpHeader, HttpRequest, HttpResponse};
use crate::stock::ItemInfo;
use crate::{Core, CoreError};

const RECIPE: &str = "recipe";
const INGREDIENT: &str = "ingredient";
const STEP: &str = "recipe_step";
const MEAL: &str = "meal";
const COOKED: &str = "cooked";

/// What a text field of a recipe may hold.
const MOST_TEXT: usize = 4000;
const MOST_TITLE: usize = 160;
const MOST_LINES: usize = 200;
const MOST_TAGS: usize = 20;
const MOST_TAG: usize = 40;
const MOST_SERVINGS: f64 = 1000.0;
/// The most minutes a recipe may take, about ten weeks.
const MOST_MINUTES: u32 = 100_000;
/// The most a page may weigh, and the redirects followed to reach it.
const MOST_BODY: usize = 4 * 1024 * 1024;
const MOST_REDIRECTS: usize = 5;
/// What is left of a quantity is nothing below this.
const TINY: f64 = 1e-6;

/// A recipe in the list.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RecipeCard {
    pub id: String,
    pub title: String,
    pub tags: Vec<String>,
    /// Preparing and cooking together.
    pub minutes: u32,
    pub servings: f64,
    pub favourite: bool,
    /// How often it was cooked.
    pub cooked: u32,
    /// When it was last cooked, in milliseconds.
    pub last_cooked: Option<i64>,
    /// How many of its ingredients are in the inventory in the amount it
    /// asks for (salt, pepper and water always are).
    pub in_stock: u32,
    pub ingredients: u32,
    /// The name of its photo (see [`Core::photo_path`]); empty: none.
    pub photo: String,
}

/// Whether the inventory has what an ingredient asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum StockState {
    Enough,
    /// Some, but fewer than asked.
    Some,
    None,
    /// The inventory has it, but counted in a unit that cannot be compared
    /// with the recipe's.
    Unknown,
}

/// An amount ready to draw.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AmountView {
    /// `None` for an ingredient with no amount (`Salz`).
    pub value: Option<f64>,
    /// The end of a range, in the same unit.
    pub to: Option<f64>,
    /// `value` as a mixed fraction, where a cook would say one: `1 ½` is
    /// 1, 1, 2. `den` is 0 where there is none.
    pub whole: u32,
    pub num: u32,
    pub den: u32,
    pub unit: String,
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IngredientView {
    pub id: String,
    /// The heading it stands under, or empty.
    pub group: String,
    pub name: String,
    pub note: String,
    pub amount: AmountView,
    pub stock: StockState,
}

/// A time in a step: where it stands in the text (UTF-16 code units) and
/// for how long.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TimerView {
    pub start: u32,
    pub end: u32,
    pub seconds: u32,
    pub seconds_to: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StepView {
    pub id: String,
    pub text: String,
    pub timers: Vec<TimerView>,
}

/// A recipe for a number of servings.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RecipeView {
    pub id: String,
    pub title: String,
    pub note: String,
    /// The servings the amounts are for.
    pub servings: f64,
    pub servings_unit: String,
    pub prep_minutes: u32,
    pub cook_minutes: u32,
    pub tags: Vec<String>,
    pub source: String,
    pub favourite: bool,
    pub ingredients: Vec<IngredientView>,
    pub steps: Vec<StepView>,
    pub cooked: u32,
    pub last_cooked: Option<i64>,
    /// The name of its photo (see [`Core::photo_path`]); empty: none.
    pub photo: String,
}

/// One ingredient as a line of text; the line is read when it is saved. An
/// empty `id` is a new ingredient.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IngredientDraft {
    pub id: String,
    /// `200 g Mehl`, `½ Bund Petersilie, gehackt`. A line that ends in `:`
    /// is a heading, and starts a group for the lines after it.
    pub line: String,
}

/// A recipe as the person edits it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RecipeDraft {
    pub id: String,
    pub title: String,
    pub note: String,
    pub servings: f64,
    /// What the servings are of (`Stück`); empty: servings.
    pub servings_unit: String,
    pub prep_minutes: u32,
    pub cook_minutes: u32,
    pub tags: Vec<String>,
    /// The web address it came from, or empty.
    pub source: String,
    pub ingredients: Vec<IngredientDraft>,
    pub steps: Vec<String>,
    /// The name of its photo from [`Core::add_photo`]; empty: none.
    pub photo: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum MealSlot {
    Breakfast,
    Lunch,
    Dinner,
    Snack,
}

impl MealSlot {
    fn name(self) -> &'static str {
        match self {
            Self::Breakfast => "breakfast",
            Self::Lunch => "lunch",
            Self::Dinner => "dinner",
            Self::Snack => "snack",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "breakfast" => Self::Breakfast,
            "lunch" => Self::Lunch,
            "dinner" => Self::Dinner,
            "snack" => Self::Snack,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MealInfo {
    pub id: String,
    /// `YYYY-MM-DD`.
    pub day: String,
    pub slot: MealSlot,
    pub recipe: Option<String>,
    /// The recipe's title, or what was typed when there is no recipe.
    pub title: String,
    pub servings: f64,
    /// Who cooks.
    pub cook: Option<String>,
    pub done: bool,
    /// Preparing and cooking, from the recipe; 0 without one.
    pub minutes: u32,
}

/// A meal as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MealDraft {
    pub id: String,
    pub day: String,
    pub slot: MealSlot,
    pub recipe: Option<String>,
    /// Needed when there is no recipe.
    pub title: String,
    pub servings: f64,
    pub cook: Option<String>,
}

/// A recipe wanted for a number of servings.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Need {
    pub recipe: String,
    pub servings: f64,
}

/// Something to buy: what the needs add up to, less what is in stock.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MissingInfo {
    pub name: String,
    /// `None` when the recipes give no amount.
    pub quantity: Option<f64>,
    pub unit: String,
    /// The inventory item of that name, when there is one.
    pub item: Option<String>,
}

/// What cooking takes out of the inventory: the person confirms or changes
/// it.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Take {
    pub item: String,
    /// In the item's own unit.
    pub quantity: f64,
}

/// A proposal for a [`Take`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TakeInfo {
    pub item: String,
    pub name: String,
    pub quantity: f64,
    pub unit: String,
    /// How many there are now.
    pub have: f64,
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

fn no_such(what: &str) -> CoreError {
    invalid(&format!("there is no such {what}"))
}

fn flag(record: &Record, field: &str) -> bool {
    record.get(field).and_then(Value::as_bool).unwrap_or(false)
}

fn strings(record: &Record, field: &str) -> Vec<String> {
    record
        .get(field)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn minutes_field(record: &Record, field: &str) -> u32 {
    number(record, field).map_or(0, |value| value.clamp(0.0, f64::from(MOST_MINUTES)) as u32)
}

/// A text of at most `most` characters, trimmed.
fn limited(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(invalid(&format!("{what} has at most {most} characters")));
    }
    Ok(text.to_owned())
}

fn titled(title: &str) -> Result<String, CoreError> {
    let title = limited(title, MOST_TITLE, "a title")?;
    if title.is_empty() {
        return Err(invalid("a title is needed"));
    }
    Ok(title)
}

fn servings_of(servings: f64) -> Result<f64, CoreError> {
    if !servings.is_finite() || servings <= 0.0 || servings > MOST_SERVINGS {
        return Err(invalid("servings are a number above zero"));
    }
    Ok(servings)
}

fn minutes_of(minutes: u32, what: &str) -> Result<u32, CoreError> {
    if minutes > MOST_MINUTES {
        return Err(invalid(&format!(
            "{what} is at most {MOST_MINUTES} minutes"
        )));
    }
    Ok(minutes)
}

fn person_of(person: &str) -> Result<String, CoreError> {
    let person = limited(person, 80, "a person")?;
    if person.is_empty() {
        return Err(invalid("a person is needed"));
    }
    Ok(person)
}

fn day_of(day: &str) -> Result<Day, CoreError> {
    day.trim()
        .parse()
        .map_err(|_| invalid("a day is a date YYYY-MM-DD"))
}

/// Tags trimmed, without doubles (whatever the case) or empty ones.
fn tags_of(tags: &[String]) -> Result<Vec<String>, CoreError> {
    let mut seen = HashSet::new();
    let mut kept = Vec::new();
    for tag in tags {
        let tag = limited(tag, MOST_TAG, "a tag")?;
        if !tag.is_empty() && seen.insert(tag.to_lowercase()) {
            kept.push(tag);
        }
    }
    if kept.len() > MOST_TAGS {
        return Err(invalid(&format!("a recipe has at most {MOST_TAGS} tags")));
    }
    Ok(kept)
}

fn source_of(source: &str) -> Result<String, CoreError> {
    let source = limited(source, 2000, "an address")?;
    if !source.is_empty()
        && !Url::parse(&source).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
    {
        return Err(invalid("a source is a web address"));
    }
    Ok(source)
}

/// A recipe as stored.
struct Rec {
    id: String,
    title: String,
    note: String,
    servings: f64,
    servings_unit: String,
    prep_minutes: u32,
    cook_minutes: u32,
    tags: Vec<String>,
    source: String,
    favourite: bool,
    photo: String,
}

impl Rec {
    fn of(id: &str, record: &Record) -> Self {
        Self {
            id: id.to_owned(),
            title: text(record, "title").unwrap_or_default(),
            note: text(record, "note").unwrap_or_default(),
            servings: number(record, "servings")
                .filter(|servings| *servings > 0.0)
                .unwrap_or(1.0),
            servings_unit: text(record, "servings_unit").unwrap_or_default(),
            prep_minutes: minutes_field(record, "prep_minutes"),
            cook_minutes: minutes_field(record, "cook_minutes"),
            tags: strings(record, "tags"),
            source: text(record, "source").unwrap_or_default(),
            favourite: flag(record, "favourite"),
            photo: photo_in(record),
        }
    }
}

/// An ingredient as stored.
#[derive(Clone)]
struct Ing {
    id: String,
    group: String,
    quantity: Option<f64>,
    quantity_to: Option<f64>,
    unit: String,
    name: String,
    note: String,
    order: f64,
}

impl Ing {
    fn of(id: &str, record: &Record) -> Self {
        Self {
            id: id.to_owned(),
            group: text(record, "group").unwrap_or_default(),
            quantity: number(record, "quantity"),
            quantity_to: number(record, "quantity_to"),
            unit: text(record, "unit").unwrap_or_default(),
            name: text(record, "name").unwrap_or_default(),
            note: text(record, "note").unwrap_or_default(),
            order: number(record, "order").unwrap_or(0.0),
        }
    }

    fn read(&self) -> ReadIngredient {
        ReadIngredient {
            quantity: self.quantity,
            quantity_to: self.quantity_to,
            unit: self.unit.clone(),
            name: self.name.clone(),
            note: self.note.clone(),
        }
    }
}

/// How a unit is compared: the ones the model knows convert; any other
/// (`Becher`) is its own and equals itself only.
#[derive(Debug, Clone, PartialEq, Eq)]
enum UnitKey {
    Known(Unit),
    Other(String),
}

impl UnitKey {
    fn of(unit: &str) -> Self {
        Unit::parse(unit).map_or_else(|| Self::Other(unit.trim().to_lowercase()), Self::Known)
    }

    fn convert(&self, quantity: f64, to: &Self) -> Option<f64> {
        match (self, to) {
            (Self::Known(from), Self::Known(to)) => from.convert(quantity, *to),
            (Self::Other(a), Self::Other(b)) if a == b => Some(quantity),
            _ => None,
        }
    }
}

/// The inventory as the kitchen sees it.
struct Pantry {
    items: Vec<ItemInfo>,
}

impl Pantry {
    /// The things in stock that an ingredient of this name is.
    fn matching(&self, name: &str) -> Vec<&ItemInfo> {
        self.items
            .iter()
            .filter(|item| names::same_thing(name, &item.name))
            .collect()
    }

    /// Whether there is any of it, and how much, in `unit`.
    fn have(&self, name: &str, unit: &UnitKey) -> (bool, Option<f64>) {
        let found: Vec<&ItemInfo> = self
            .matching(name)
            .into_iter()
            .filter(|item| item.quantity > TINY)
            .collect();
        let mut total = None;
        for item in &found {
            if let Some(quantity) = UnitKey::of(&item.unit).convert(item.quantity, unit) {
                *total.get_or_insert(0.0) += quantity;
            }
        }
        (!found.is_empty(), total)
    }

    fn state(&self, name: &str, quantity: Option<f64>, unit: &str) -> StockState {
        if names::is_staple(name) {
            return StockState::Enough;
        }
        let key = UnitKey::of(unit);
        let (any, total) = self.have(name, &key);
        match (any, quantity, total) {
            (false, ..) => StockState::None,
            (true, None, _) => StockState::Enough,
            (true, Some(_), None) => StockState::Unknown,
            (true, Some(need), Some(have)) if have + TINY * need.max(1.0) >= need => {
                StockState::Enough
            }
            (true, Some(_), Some(_)) => StockState::Some,
        }
    }
}

/// Where a link may not lead. The core runs on the phone, which is inside
/// the home network: a web address that names a device (an IP number,
/// `localhost`, a name with no dot, `.local`, `.lan`) could make the phone
/// read the router, a camera or a server in the house and hand what it
/// finds to the recipe. Only names of the open internet are fetched.
fn check_address(url: &Url) -> Result<(), CoreError> {
    if url.scheme() != "https" {
        return Err(CoreError::Insecure);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("an address with a password is not fetched"));
    }
    if url.port().is_some() {
        return Err(invalid("only the usual port of a web page is fetched"));
    }
    let device = || invalid("only pages on the internet can be imported, not devices at home");
    match url.host() {
        None => Err(CoreError::BadAddress),
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => Err(device()),
        Some(Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_lowercase();
            let local = !domain.contains('.')
                || [
                    ".localhost",
                    ".local",
                    ".lan",
                    ".internal",
                    ".home.arpa",
                    ".localdomain",
                    ".intranet",
                ]
                .iter()
                .any(|suffix| domain.ends_with(suffix));
            if local { Err(device()) } else { Ok(()) }
        }
    }
}

/// The address as `https`: a plain `http` address of a recipe is upgraded.
fn secure(address: &str) -> Result<Url, CoreError> {
    let mut url = Url::parse(address.trim()).map_err(|_| CoreError::BadAddress)?;
    if url.scheme() == "http" {
        url.set_scheme("https")
            .map_err(|()| CoreError::BadAddress)?;
    }
    if url.scheme() != "https" {
        return Err(CoreError::BadAddress);
    }
    Ok(url)
}

fn header<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

/// A page's text: UTF-8 unless the answer says it is Latin-1.
fn page_text(response: &HttpResponse) -> String {
    let latin = header(response, "content-type").is_some_and(|kind| {
        let kind = kind.to_lowercase();
        ["iso-8859-1", "latin1", "windows-1252"]
            .iter()
            .any(|name| kind.contains(name))
    });
    if latin {
        response.body.iter().map(|byte| char::from(*byte)).collect()
    } else {
        String::from_utf8_lossy(&response.body).into_owned()
    }
}

/// An imported recipe as a draft. American units become metric, the way
/// the household reads them; a page that gives no yield is drafted for 4,
/// which the person sees and changes before saving.
fn draft_of(imported: ImportedRecipe) -> RecipeDraft {
    let ingredients = imported
        .ingredients
        .into_iter()
        .map(|mut read| {
            if let Some(unit) = Unit::parse(&read.unit).filter(|_| !read.unit.is_empty())
                && let Some(quantity) = read.quantity
                && let Some((from, symbol)) = to_metric(quantity, unit)
                && let Some(base) = symbol.metric_symbol()
            {
                let shown = show_quantity(from, base);
                let shown_to = read
                    .quantity_to
                    .and_then(|to| to_metric(to, unit))
                    .map(|(to, _)| show_quantity(to, base));
                if shown_to.as_ref().is_none_or(|to| to.unit == shown.unit) {
                    read.quantity = Some(shown.value);
                    read.quantity_to = shown_to.map(|to| to.value);
                    read.unit = shown.unit;
                }
            }
            IngredientDraft {
                id: String::new(),
                line: render_ingredient(&read),
            }
        })
        .collect();
    RecipeDraft {
        id: String::new(),
        title: imported.title,
        note: imported.note,
        servings: imported.servings.unwrap_or(4.0),
        servings_unit: String::new(),
        prep_minutes: imported.prep_minutes,
        cook_minutes: imported.cook_minutes,
        tags: imported.tags,
        source: imported.source,
        ingredients,
        steps: imported.steps,
        photo: String::new(),
    }
}

fn amount_view(quantity: Option<f64>, to: Option<f64>, unit: &str) -> AmountView {
    let Some(quantity) = quantity else {
        return AmountView {
            value: None,
            to: None,
            whole: 0,
            num: 0,
            den: 0,
            unit: unit.to_owned(),
        };
    };
    let (shown, shown_to) = match to {
        Some(to) => {
            // The unit follows the larger end; the smaller one goes along.
            let big = show_quantity(to, unit);
            let factor = match (Unit::parse(unit), Unit::parse(&big.unit)) {
                (Some(from), Some(into)) => from.convert(1.0, into).unwrap_or(1.0),
                _ => 1.0,
            };
            let small = show_quantity(quantity * factor, &big.unit);
            let small = if small.unit == big.unit {
                small
            } else {
                let mut small = small;
                small.value = (quantity * factor * 100.0).round() / 100.0;
                small.unit = big.unit.clone();
                small.fraction = None;
                small
            };
            (small, Some(big.value))
        }
        None => (show_quantity(quantity, unit), None),
    };
    let (whole, num, den) = shown.fraction.map_or((0, 0, 0), |fraction| {
        (fraction.whole, fraction.num, fraction.den)
    });
    AmountView {
        value: Some(shown.value),
        to: shown_to,
        whole,
        num,
        den,
        unit: shown.unit,
    }
}

/// An ingredient line in a draft, read.
struct Line {
    id: String,
    group: String,
    read: ReadIngredient,
}

fn read_lines(drafts: &[IngredientDraft]) -> Result<Vec<Line>, CoreError> {
    if drafts.len() > MOST_LINES {
        return Err(invalid(&format!(
            "a recipe has at most {MOST_LINES} ingredient lines"
        )));
    }
    let mut group = String::new();
    let mut ids = HashSet::new();
    let mut lines = Vec::new();
    for draft in drafts {
        let line = limited(&draft.line, MOST_TEXT, "an ingredient")?;
        if line.is_empty() {
            continue;
        }
        if let Some(heading) = line.strip_suffix(':') {
            group = limited(heading, MOST_TITLE, "a heading")?;
            if group.is_empty() {
                return Err(invalid("a heading needs a name"));
            }
            continue;
        }
        if !draft.id.is_empty() && !ids.insert(draft.id.as_str()) {
            return Err(invalid("an ingredient is listed twice"));
        }
        let read = read_ingredient(&line);
        if read.name.is_empty() {
            return Err(invalid("an ingredient needs a name"));
        }
        lines.push(Line {
            id: draft.id.clone(),
            group: group.clone(),
            read,
        });
    }
    Ok(lines)
}

/// Fields that differ from the record's; all of them without a record.
fn changed<'a>(record: Option<&Record>, fields: Vec<(&'a str, Value)>) -> Vec<(&'a str, Value)> {
    fields
        .into_iter()
        .filter(|(field, value)| record.is_none_or(|record| record.get(field) != Some(value)))
        .collect()
}

impl Core {
    fn recipe_rec(&self, space: &str, id: &str) -> Result<Rec, CoreError> {
        Ok(Rec::of(id, &self.one(space, RECIPE, id)?))
    }

    /// The ingredients of every recipe, in the order of the recipes' lines.
    fn ingredients_by_recipe(&self, space: &str) -> Result<HashMap<String, Vec<Ing>>, CoreError> {
        let mut by_recipe: HashMap<String, Vec<Ing>> = HashMap::new();
        for (id, record) in self.of_kind(space, INGREDIENT)? {
            if let Some(recipe) = text(&record, "recipe") {
                by_recipe
                    .entry(recipe)
                    .or_default()
                    .push(Ing::of(&id, &record));
            }
        }
        for list in by_recipe.values_mut() {
            list.sort_by(|a, b| a.order.total_cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        }
        Ok(by_recipe)
    }

    fn ingredients_of(&self, space: &str, recipe: &str) -> Result<Vec<Ing>, CoreError> {
        Ok(self
            .ingredients_by_recipe(space)?
            .remove(recipe)
            .unwrap_or_default())
    }

    /// The steps of a recipe in order: id and text.
    fn steps_of(&self, space: &str, recipe: &str) -> Result<Vec<(String, f64, Record)>, CoreError> {
        let mut steps: Vec<(String, f64, Record)> = self
            .of_kind(space, STEP)?
            .into_iter()
            .filter(|(_, record)| text(record, "recipe").as_deref() == Some(recipe))
            .map(|(id, record)| (id, number(&record, "order").unwrap_or(0.0), record))
            .collect();
        steps.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
        Ok(steps)
    }

    /// How often each recipe was cooked, and when last.
    fn cooked_by_recipe(&self, space: &str) -> Result<HashMap<String, (u32, i64)>, CoreError> {
        let mut stats: HashMap<String, (u32, i64)> = HashMap::new();
        for (_, record) in self.of_kind(space, COOKED)? {
            let Some(recipe) = text(&record, "recipe") else {
                continue;
            };
            let at = number(&record, "at").unwrap_or(0.0) as i64;
            let entry = stats.entry(recipe).or_insert((0, i64::MIN));
            entry.0 += 1;
            entry.1 = entry.1.max(at);
        }
        Ok(stats)
    }

    /// The inventory, for comparing. Any date will do for the names and
    /// amounts; best-before days are not used here.
    fn pantry(&self, space: &str, today: &str) -> Result<Pantry, CoreError> {
        Ok(Pantry {
            items: self.stock_items(space, today)?,
        })
    }

    /// Writes the fields of a record that differ, or makes the record.
    fn write(
        &self,
        space: &str,
        kind: &str,
        existing: Option<(&str, &Record)>,
        fields: Vec<(&str, Value)>,
    ) -> Result<String, CoreError> {
        match existing {
            Some((id, record)) => {
                self.put(space, id, changed(Some(record), fields))?;
                Ok(id.to_owned())
            }
            None => self.create(space, kind, fields),
        }
    }

    /// The meal with this id, or an error.
    fn meal_record(&self, space: &str, id: &str) -> Result<Record, CoreError> {
        self.one(space, MEAL, id)
    }

    /// Ingredients of a recipe for `servings`: what each asks, scaled.
    fn scaled(
        rec: &Rec,
        ingredients: &[Ing],
        servings: f64,
    ) -> Vec<(Ing, Option<f64>, Option<f64>)> {
        let factor = servings / rec.servings;
        ingredients
            .iter()
            .map(|ing| {
                (
                    ing.clone(),
                    ing.quantity.map(|q| scale(q, factor)),
                    ing.quantity_to.map(|q| scale(q, factor)),
                )
            })
            .collect()
    }
}

/// What several needs add up to, in one unit.
struct Total {
    name: String,
    key: String,
    /// The unit of the first line and what the amounts so far are in;
    /// `None` while no line had an amount.
    unit: Option<(UnitKey, String)>,
    sum: f64,
    /// A second, different unit was added: the total is in grams or
    /// millilitres.
    mixed: bool,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The recipes, favourites first and then by title. `query` holds
    /// words that each must occur in the title, a tag or an ingredient;
    /// `tag` keeps the recipes with that tag.
    pub fn recipes(
        &self,
        space: String,
        query: String,
        tag: Option<String>,
    ) -> Result<Vec<RecipeCard>, CoreError> {
        let pantry = self.pantry(&space, "2000-01-01")?;
        let ingredients = self.ingredients_by_recipe(&space)?;
        let cooked = self.cooked_by_recipe(&space)?;
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        let tag = tag
            .map(|tag| tag.trim().to_lowercase())
            .filter(|tag| !tag.is_empty());
        let mut cards = Vec::new();
        for (id, record) in self.of_kind(&space, RECIPE)? {
            let rec = Rec::of(&id, &record);
            if let Some(tag) = &tag
                && !rec.tags.iter().any(|t| &t.to_lowercase() == tag)
            {
                continue;
            }
            let list = ingredients.get(&id).map_or(&[][..], Vec::as_slice);
            let mut texts: Vec<String> = vec![rec.title.to_lowercase()];
            texts.extend(rec.tags.iter().map(|t| t.to_lowercase()));
            texts.extend(list.iter().map(|i| i.name.to_lowercase()));
            if !words
                .iter()
                .all(|word| texts.iter().any(|text| text.contains(word.as_str())))
            {
                continue;
            }
            let in_stock = list
                .iter()
                .filter(|ing| {
                    // What is there in a unit that cannot be compared is there.
                    matches!(
                        pantry.state(&ing.name, ing.quantity, &ing.unit),
                        StockState::Enough | StockState::Unknown
                    )
                })
                .count() as u32;
            let (times, last) = cooked.get(&id).copied().unwrap_or((0, i64::MIN));
            cards.push(RecipeCard {
                minutes: rec.prep_minutes + rec.cook_minutes,
                id,
                title: rec.title,
                tags: rec.tags,
                servings: rec.servings,
                favourite: rec.favourite,
                cooked: times,
                last_cooked: (times > 0).then_some(last),
                in_stock,
                ingredients: list.len() as u32,
                photo: rec.photo,
            });
        }
        cards.sort_by(|a, b| {
            b.favourite
                .cmp(&a.favourite)
                .then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(cards)
    }

    /// Every tag in use, once, by name.
    pub fn recipe_tags(&self, space: String) -> Result<Vec<String>, CoreError> {
        let mut seen = HashSet::new();
        let mut tags = Vec::new();
        for (_, record) in self.of_kind(&space, RECIPE)? {
            for tag in strings(&record, "tags") {
                if seen.insert(tag.to_lowercase()) {
                    tags.push(tag);
                }
            }
        }
        tags.sort_by_key(|tag| tag.to_lowercase());
        Ok(tags)
    }

    /// A recipe for `servings` (its own when `None`): amounts scaled, what
    /// the inventory has of each, and the times in its steps. `today` is the
    /// phone's date, `YYYY-MM-DD`.
    pub fn recipe(
        &self,
        space: String,
        id: String,
        servings: Option<f64>,
        today: String,
    ) -> Result<RecipeView, CoreError> {
        let rec = self.recipe_rec(&space, &id)?;
        let servings = servings
            .map(servings_of)
            .transpose()?
            .unwrap_or(rec.servings);
        let pantry = self.pantry(&space, &today)?;
        let ingredients = self.ingredients_of(&space, &id)?;
        let views = Self::scaled(&rec, &ingredients, servings)
            .into_iter()
            .map(|(ing, quantity, to)| IngredientView {
                stock: pantry.state(&ing.name, quantity, &ing.unit),
                amount: amount_view(quantity, to, &ing.unit),
                id: ing.id,
                group: ing.group,
                name: ing.name,
                note: ing.note,
            })
            .collect();
        let steps = self
            .steps_of(&space, &id)?
            .into_iter()
            .map(|(step, _, record)| {
                let text = text(&record, "text").unwrap_or_default();
                StepView {
                    timers: read_timers(&text)
                        .into_iter()
                        .map(|timer| TimerView {
                            start: timer.start_utf16,
                            end: timer.end_utf16,
                            seconds: timer.seconds,
                            seconds_to: timer.seconds_to,
                        })
                        .collect(),
                    id: step,
                    text,
                }
            })
            .collect();
        let (times, last) = self
            .cooked_by_recipe(&space)?
            .get(&id)
            .copied()
            .unwrap_or((0, i64::MIN));
        Ok(RecipeView {
            id,
            title: rec.title,
            note: rec.note,
            servings,
            servings_unit: rec.servings_unit,
            prep_minutes: rec.prep_minutes,
            cook_minutes: rec.cook_minutes,
            tags: rec.tags,
            source: rec.source,
            favourite: rec.favourite,
            ingredients: views,
            steps,
            cooked: times,
            last_cooked: (times > 0).then_some(last),
            photo: rec.photo,
        })
    }

    /// A recipe to edit: its ingredients as lines (with a heading line
    /// where a group starts), which [`Core::save_recipe`] reads back.
    pub fn recipe_draft(&self, space: String, id: String) -> Result<RecipeDraft, CoreError> {
        let rec = self.recipe_rec(&space, &id)?;
        let mut lines = Vec::new();
        let mut group = String::new();
        for ing in self.ingredients_of(&space, &id)? {
            if ing.group != group {
                group.clone_from(&ing.group);
                if !group.is_empty() {
                    lines.push(IngredientDraft {
                        id: String::new(),
                        line: format!("{group}:"),
                    });
                }
            }
            lines.push(IngredientDraft {
                line: render_ingredient(&ing.read()),
                id: ing.id,
            });
        }
        let steps = self
            .steps_of(&space, &id)?
            .into_iter()
            .map(|(_, _, record)| text(&record, "text").unwrap_or_default())
            .collect();
        Ok(RecipeDraft {
            id,
            title: rec.title,
            note: rec.note,
            servings: rec.servings,
            servings_unit: rec.servings_unit,
            prep_minutes: rec.prep_minutes,
            cook_minutes: rec.cook_minutes,
            tags: rec.tags,
            source: rec.source,
            ingredients: lines,
            steps,
            photo: rec.photo,
        })
    }

    /// Makes a recipe or changes the one with `id`, and returns its id.
    /// Ingredient lines are read; ingredients that are not listed any more
    /// are deleted, and steps are kept by their place. `person` is who made
    /// a new recipe.
    pub fn save_recipe(
        &self,
        space: String,
        draft: RecipeDraft,
        person: String,
    ) -> Result<String, CoreError> {
        // Everything is checked before anything is written.
        let existing = if draft.id.is_empty() {
            None
        } else {
            Some(self.one(&space, RECIPE, &draft.id)?)
        };
        let by = person_of(&person)?;
        let photo = photo_of(&draft.photo)?;
        let lines = read_lines(&draft.ingredients)?;
        let kept = self.ingredients_of(&space, &draft.id)?;
        for line in &lines {
            if !line.id.is_empty() && !kept.iter().any(|ing| ing.id == line.id) {
                return Err(no_such("ingredient"));
            }
        }
        if draft.steps.len() > MOST_LINES {
            return Err(invalid(&format!("a recipe has at most {MOST_LINES} steps")));
        }
        let steps: Vec<String> = draft
            .steps
            .iter()
            .map(|step| limited(step, MOST_TEXT, "a step"))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|step| !step.is_empty())
            .collect();
        let mut fields = vec![
            ("title", json!(titled(&draft.title)?)),
            ("note", json!(limited(&draft.note, MOST_TEXT, "a note")?)),
            ("servings", json!(servings_of(draft.servings)?)),
            (
                "servings_unit",
                json!(limited(&draft.servings_unit, 24, "a servings unit")?),
            ),
            (
                "prep_minutes",
                json!(minutes_of(draft.prep_minutes, "preparing")?),
            ),
            (
                "cook_minutes",
                json!(minutes_of(draft.cook_minutes, "cooking")?),
            ),
            ("tags", json!(tags_of(&draft.tags)?)),
            ("source", json!(source_of(&draft.source)?)),
        ];
        fields.extend(photo_change(existing.as_ref(), &photo));
        let id = match &existing {
            Some(record) => self.write(&space, RECIPE, Some((&draft.id, record)), fields)?,
            None => {
                fields.push(("by", json!(by)));
                fields.push(("created", json!(now_millis())));
                fields.push(("favourite", json!(false)));
                self.write(&space, RECIPE, None, fields)?
            }
        };

        let records: HashMap<String, Record> = self
            .of_kind(&space, INGREDIENT)?
            .into_iter()
            .filter(|(_, record)| text(record, "recipe").as_deref() == Some(&id))
            .collect();
        for (order, line) in lines.iter().enumerate() {
            let read = &line.read;
            let fields = vec![
                ("recipe", json!(id)),
                ("group", json!(line.group)),
                ("quantity", json!(read.quantity)),
                ("quantity_to", json!(read.quantity_to)),
                ("unit", json!(read.unit)),
                ("name", json!(read.name)),
                ("note", json!(read.note)),
                ("order", json!(order)),
            ];
            let record = records
                .get(&line.id)
                .map(|record| (line.id.as_str(), record));
            self.write(&space, INGREDIENT, record, fields)?;
        }
        let listed: HashSet<&str> = lines.iter().map(|line| line.id.as_str()).collect();
        for gone in records.keys().filter(|key| !listed.contains(key.as_str())) {
            self.remove(&space, gone)?;
        }

        let old = self.steps_of(&space, &id)?;
        for (order, step) in steps.iter().enumerate() {
            let fields = vec![
                ("recipe", json!(id)),
                ("text", json!(step)),
                ("order", json!(order)),
            ];
            let record = old
                .get(order)
                .map(|(step_id, _, record)| (step_id.as_str(), record));
            self.write(&space, STEP, record, fields)?;
        }
        for (surplus, ..) in old.iter().skip(steps.len()) {
            self.remove(&space, surplus)?;
        }
        Ok(id)
    }

    /// Deletes a recipe with its ingredients, steps and cooking history.
    /// Meals that planned it stay, under its title.
    pub fn delete_recipe(&self, space: String, id: String) -> Result<(), CoreError> {
        let rec = self.recipe_rec(&space, &id)?;
        for kind in [INGREDIENT, STEP, COOKED] {
            for (child, record) in self.of_kind(&space, kind)? {
                if text(&record, "recipe").as_deref() == Some(&id) {
                    self.remove(&space, &child)?;
                }
            }
        }
        for (meal, record) in self.of_kind(&space, MEAL)? {
            if text(&record, "recipe").as_deref() == Some(&id) {
                self.put(
                    &space,
                    &meal,
                    vec![("recipe", json!("")), ("title", json!(rec.title))],
                )?;
            }
        }
        self.remove(&space, &id)
    }

    /// Marks a recipe as a favourite, or not.
    pub fn favourite_recipe(&self, space: String, id: String, on: bool) -> Result<(), CoreError> {
        let record = self.one(&space, RECIPE, &id)?;
        self.put(
            &space,
            &id,
            changed(Some(&record), vec![("favourite", json!(on))]),
        )
    }

    /// Reads the recipe of a web page into a draft; nothing is saved. Only
    /// `https` pages are fetched (`http` is upgraded), with no credentials,
    /// through at most five redirects, which also have to be `https`; a page
    /// may weigh 4 MB, and an address that names a device at home is refused.
    pub async fn import_recipe(&self, url: String) -> Result<RecipeDraft, CoreError> {
        let mut url = secure(&url)?;
        let requested = url.to_string();
        for _ in 0..=MOST_REDIRECTS {
            check_address(&url)?;
            let request = HttpRequest {
                method: "GET".to_owned(),
                url: url.to_string(),
                headers: vec![
                    HttpHeader {
                        name: "Accept".to_owned(),
                        value: "text/html".to_owned(),
                    },
                    HttpHeader {
                        name: "User-Agent".to_owned(),
                        value: format!("{}/{}", self.config.client_id, self.config.app_version),
                    },
                ],
                body: None,
            };
            let response = self.transport.send(request).await?;
            if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                let target = header(&response, "location")
                    .and_then(|location| url.join(location.trim()).ok())
                    .ok_or_else(|| invalid("the page sent us on to nowhere"))?;
                url = target;
                continue;
            }
            if !(200..300).contains(&response.status) {
                return Err(invalid(&format!(
                    "the page answered {} instead of the recipe",
                    response.status
                )));
            }
            if response.body.len() > MOST_BODY {
                return Err(invalid("the page is larger than 4 MB"));
            }
            if let Some(kind) = header(&response, "content-type")
                && !["html", "xml"]
                    .iter()
                    .any(|ok| kind.to_lowercase().contains(ok))
            {
                return Err(invalid("that address is not a web page"));
            }
            let imported = import(&page_text(&response), &requested)
                .ok_or_else(|| invalid("no recipe found on this page"))?;
            return Ok(draft_of(imported));
        }
        Err(invalid("the address sent us on too many times"))
    }

    /// The meals from one day to another, both included, by day and slot.
    pub fn meals(
        &self,
        space: String,
        from: String,
        to: String,
    ) -> Result<Vec<MealInfo>, CoreError> {
        let (from, to) = (day_of(&from)?, day_of(&to)?);
        if to < from {
            return Err(invalid("the range ends before it starts"));
        }
        let recipes: HashMap<String, Rec> = self
            .of_kind(&space, RECIPE)?
            .into_iter()
            .map(|(id, record)| (id.clone(), Rec::of(&id, &record)))
            .collect();
        let mut meals = Vec::new();
        for (id, record) in self.of_kind(&space, MEAL)? {
            let Some(day) = text(&record, "day").and_then(|day| day.parse::<Day>().ok()) else {
                continue;
            };
            let Some(slot) = text(&record, "slot").and_then(|slot| MealSlot::parse(&slot)) else {
                continue;
            };
            if day < from || day > to {
                continue;
            }
            let rec = text(&record, "recipe").and_then(|recipe| recipes.get(&recipe));
            meals.push(MealInfo {
                id,
                day: day.to_string(),
                slot,
                recipe: rec.map(|rec| rec.id.clone()),
                title: rec.map_or_else(
                    || text(&record, "title").unwrap_or_default(),
                    |rec| rec.title.clone(),
                ),
                servings: number(&record, "servings")
                    .filter(|servings| *servings > 0.0)
                    .unwrap_or(1.0),
                cook: text(&record, "cook").filter(|cook| !cook.is_empty()),
                done: number(&record, "done_at").is_some(),
                minutes: rec.map_or(0, |rec| rec.prep_minutes + rec.cook_minutes),
            });
        }
        // The slots go by the hour of the day, not by their names.
        meals.sort_by(|a, b| (&a.day, a.slot as u8, &a.id).cmp(&(&b.day, b.slot as u8, &b.id)));
        Ok(meals)
    }

    /// Plans a meal or changes it, and returns its id.
    pub fn save_meal(&self, space: String, draft: MealDraft) -> Result<String, CoreError> {
        let day = day_of(&draft.day)?;
        let existing = if draft.id.is_empty() {
            None
        } else {
            Some(self.meal_record(&space, &draft.id)?)
        };
        let recipe = draft.recipe.filter(|recipe| !recipe.is_empty());
        if let Some(recipe) = &recipe {
            self.one(&space, RECIPE, recipe)?;
        }
        let title = limited(&draft.title, MOST_TITLE, "a title")?;
        if recipe.is_none() && title.is_empty() {
            return Err(invalid("a meal needs a recipe or a title"));
        }
        let cook = draft
            .cook
            .filter(|cook| !cook.trim().is_empty())
            .map(|cook| person_of(&cook))
            .transpose()?;
        let mut fields = vec![
            ("day", json!(day.to_string())),
            ("slot", json!(draft.slot.name())),
            ("recipe", json!(recipe.unwrap_or_default())),
            ("title", json!(title)),
            ("servings", json!(servings_of(draft.servings)?)),
            ("cook", json!(cook.unwrap_or_default())),
        ];
        if existing.is_none() {
            fields.push(("done_at", Value::Null));
        }
        self.write(
            &space,
            MEAL,
            existing.as_ref().map(|record| (draft.id.as_str(), record)),
            fields,
        )
    }

    pub fn delete_meal(&self, space: String, id: String) -> Result<(), CoreError> {
        self.meal_record(&space, &id)?;
        self.remove(&space, &id)
    }

    /// Moves a meal to another day or slot.
    pub fn move_meal(
        &self,
        space: String,
        id: String,
        day: String,
        slot: MealSlot,
    ) -> Result<(), CoreError> {
        let day = day_of(&day)?;
        let record = self.meal_record(&space, &id)?;
        self.put(
            &space,
            &id,
            changed(
                Some(&record),
                vec![
                    ("day", json!(day.to_string())),
                    ("slot", json!(slot.name())),
                ],
            ),
        )
    }

    /// What to buy for these recipes: their ingredients added up by name
    /// and unit, less what the inventory holds. Salt, pepper and water are
    /// never missing; an ingredient with no amount is missing only when the
    /// inventory has none of that name. `today` is the phone's date.
    pub fn missing(
        &self,
        space: String,
        needs: Vec<Need>,
        today: String,
    ) -> Result<Vec<MissingInfo>, CoreError> {
        let pantry = self.pantry(&space, &today)?;
        let all = self.ingredients_by_recipe(&space)?;
        let mut totals: Vec<Total> = Vec::new();
        let mut unmeasured: Vec<(String, String)> = Vec::new();
        for need in &needs {
            let rec = self.recipe_rec(&space, &need.recipe)?;
            let servings = servings_of(need.servings)?;
            // The same recipe listed twice needs twice the amounts.
            let list = all.get(&need.recipe).cloned().unwrap_or_default();
            for (ing, quantity, _) in Self::scaled(&rec, &list, servings) {
                if names::is_staple(&ing.name) {
                    continue;
                }
                let key = names::key(&ing.name);
                let Some(quantity) = quantity else {
                    unmeasured.push((key, ing.name));
                    continue;
                };
                let unit = UnitKey::of(&ing.unit);
                let at = totals.iter().position(|total| {
                    total.key == key
                        && total
                            .unit
                            .as_ref()
                            .is_some_and(|(have, _)| match (have, &unit) {
                                (UnitKey::Known(a), UnitKey::Known(b)) => Unit::comparable(*a, *b),
                                (a, b) => a == b,
                            })
                });
                match at {
                    Some(at) => {
                        let total = &mut totals[at];
                        if let Some((have, _)) = &total.unit {
                            total.mixed |= *have != unit;
                            total.sum += unit.convert(quantity, have).unwrap_or(0.0);
                        }
                    }
                    None => totals.push(Total {
                        name: ing.name.clone(),
                        key,
                        unit: Some((unit, ing.unit.clone())),
                        sum: quantity,
                        mixed: false,
                    }),
                }
            }
        }
        for (key, name) in unmeasured {
            if !totals.iter().any(|total| total.key == key) {
                totals.push(Total {
                    name,
                    key,
                    unit: None,
                    sum: 0.0,
                    mixed: false,
                });
            }
        }

        let mut missing = Vec::new();
        for total in totals {
            let item = pantry
                .matching(&total.name)
                .into_iter()
                .max_by(|a, b| a.quantity.total_cmp(&b.quantity))
                .map(|item| item.id.clone());
            let Some((unit, text)) = total.unit else {
                if !pantry
                    .items
                    .iter()
                    .any(|item| item.quantity > TINY && names::same_thing(&total.name, &item.name))
                {
                    missing.push(MissingInfo {
                        name: total.name,
                        quantity: None,
                        unit: String::new(),
                        item,
                    });
                }
                continue;
            };
            // Different units of one dimension are added up in grams or
            // millilitres.
            let (unit, text, sum) = match (&unit, total.mixed) {
                (UnitKey::Known(known), true) => match (known.factor(), known.dimension()) {
                    (Some(factor), Dimension::Mass) => {
                        (UnitKey::Known(Unit::G), "g".to_owned(), total.sum * factor)
                    }
                    (Some(factor), _) => (
                        UnitKey::Known(Unit::Ml),
                        "ml".to_owned(),
                        total.sum * factor,
                    ),
                    (None, _) => (unit, text, total.sum),
                },
                _ => (unit, text, total.sum),
            };
            let have = pantry.have(&total.name, &unit).1.unwrap_or(0.0);
            let left = ((sum - have) * 1e6).round() / 1e6;
            if left > TINY * sum.max(1.0) {
                missing.push(MissingInfo {
                    name: total.name,
                    quantity: Some((left * 1000.0).ceil() / 1000.0),
                    unit: text,
                    item,
                });
            }
        }
        missing.sort_by_key(|info| (names::key(&info.name), info.name.clone()));
        Ok(missing)
    }

    /// What cooking this recipe for `servings` would take from the
    /// inventory: per item, in the item's unit and never more than there
    /// is, the earliest best-before first. Ingredients with no amount, and
    /// those the inventory counts in a unit that cannot be compared with the
    /// recipe's (grams of a thing counted in packs), are left out.
    pub fn takes(
        &self,
        space: String,
        recipe: String,
        servings: f64,
        today: String,
    ) -> Result<Vec<TakeInfo>, CoreError> {
        let rec = self.recipe_rec(&space, &recipe)?;
        let servings = servings_of(servings)?;
        let pantry = self.pantry(&space, &today)?;
        let list = self.ingredients_of(&space, &recipe)?;
        let mut left: HashMap<&str, f64> = HashMap::new();
        let mut proposals: Vec<TakeInfo> = Vec::new();
        for (ing, quantity, _) in Self::scaled(&rec, &list, servings) {
            let Some(mut need) = quantity.filter(|q| *q > 0.0) else {
                continue;
            };
            if names::is_staple(&ing.name) {
                continue;
            }
            let wanted = UnitKey::of(&ing.unit);
            let mut items: Vec<&ItemInfo> = pantry
                .matching(&ing.name)
                .into_iter()
                .filter(|item| item.quantity > TINY)
                .collect();
            items.sort_by(|a, b| {
                (
                    a.days_left.is_none(),
                    a.days_left,
                    a.name.to_lowercase(),
                    &a.id,
                )
                    .cmp(&(
                        b.days_left.is_none(),
                        b.days_left,
                        b.name.to_lowercase(),
                        &b.id,
                    ))
            });
            for item in items {
                if need <= TINY {
                    break;
                }
                let own = UnitKey::of(&item.unit);
                let (Some(wanted_here), Some(back)) = (
                    wanted.convert(need, &own),
                    own.convert(1.0, &wanted).filter(|back| *back > 0.0),
                ) else {
                    continue;
                };
                let available = left.entry(item.id.as_str()).or_insert(item.quantity);
                let take = wanted_here.min(*available);
                if take <= TINY {
                    continue;
                }
                *available -= take;
                need -= take * back;
                let take = (take * 1000.0).round() / 1000.0;
                match proposals.iter_mut().find(|p| p.item == item.id) {
                    Some(found) => found.quantity += take,
                    None => proposals.push(TakeInfo {
                        item: item.id.clone(),
                        name: item.name.clone(),
                        quantity: take,
                        unit: item.unit.clone(),
                        have: item.quantity,
                    }),
                }
            }
        }
        for proposal in &mut proposals {
            proposal.quantity = (proposal.quantity.min(proposal.have) * 1000.0).round() / 1000.0;
        }
        proposals.retain(|proposal| proposal.quantity > 0.0);
        Ok(proposals)
    }

    /// A recipe was cooked: writes it down, marks the meal it was for as
    /// done, and takes `take` out of the inventory. Nothing is written
    /// when one of the takes is more than there is.
    #[allow(clippy::too_many_arguments)]
    pub fn cook(
        &self,
        space: String,
        recipe: String,
        servings: f64,
        person: String,
        today: String,
        meal: Option<String>,
        take: Vec<Take>,
    ) -> Result<(), CoreError> {
        self.recipe_rec(&space, &recipe)?;
        let servings = servings_of(servings)?;
        let person = person_of(&person)?;
        if let Some(meal) = &meal {
            self.meal_record(&space, meal)?;
        }
        let pantry = self.pantry(&space, &today)?;
        let mut totals: Vec<(&str, f64)> = Vec::new();
        for one in &take {
            if !one.quantity.is_finite() || one.quantity <= 0.0 {
                return Err(invalid("a quantity to take is a number above zero"));
            }
            match totals.iter_mut().find(|(item, _)| *item == one.item) {
                Some(total) => total.1 += one.quantity,
                None => totals.push((one.item.as_str(), one.quantity)),
            }
        }
        for (item, quantity) in &totals {
            let found = pantry
                .items
                .iter()
                .find(|found| found.id == *item)
                .ok_or_else(|| no_such("thing"))?;
            if *quantity > found.quantity + 1e-9 {
                return Err(invalid("there are not that many"));
            }
        }
        let now = now_millis();
        self.create(
            &space,
            COOKED,
            vec![
                ("recipe", json!(recipe)),
                ("at", json!(now)),
                ("servings", json!(servings)),
                ("by", json!(person)),
            ],
        )?;
        if let Some(meal) = &meal {
            self.put(&space, meal, vec![("done_at", json!(now))])?;
        }
        for (item, quantity) in totals {
            self.book(&space, item, -quantity)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(address: &str) -> Result<(), CoreError> {
        check_address(&secure(address)?)
    }

    #[test]
    fn only_pages_on_the_internet_are_fetched() {
        for ok in [
            "https://www.chefkoch.de/rezepte/123",
            "http://example.com/a",
            "https://example.com./a",
        ] {
            assert_eq!(checked(ok), Ok(()), "{ok}");
        }
        for device in [
            "https://192.168.1.1/",
            "https://10.0.0.5/rezept",
            "https://[::1]/",
            "https://127.0.0.1/",
            "https://2130706433/",
            "https://localhost/",
            "https://kueche.localhost/",
            "https://router/",
            "https://nas.local/",
            "https://printer.lan/",
            "https://example.com:8443/",
            "https://user:secret@example.com/",
        ] {
            assert!(
                matches!(checked(device), Err(CoreError::Invalid { .. })),
                "{device}"
            );
        }
        assert_eq!(secure("ftp://example.com/"), Err(CoreError::BadAddress));
        assert_eq!(secure("not an address"), Err(CoreError::BadAddress));
    }
}
