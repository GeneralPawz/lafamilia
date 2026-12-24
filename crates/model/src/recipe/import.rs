//! The recipe a web page carries: schema.org `Recipe` in JSON-LD, or, when
//! the page has none, in microdata that is simple enough to read.
//!
//! Microdata is read only for one recipe per page, with its own properties
//! and nothing else nested into it but how-to steps; a page with several
//! recipes, or a recipe in some other markup (RDFa, a plugin's own tags), is
//! left alone and gives `None`, as does everything else that is not clear.
//! It is better to say "no recipe found" than to guess.

use serde_json::{Map, Value};

use super::ingredient::{ReadIngredient, read_ingredient};
use super::text::{cap, decode_entities, strip_html};

pub const MAX_IMPORT_TITLE: usize = 160;
pub const MAX_IMPORT_INGREDIENTS: usize = 100;
pub const MAX_IMPORT_STEPS: usize = 100;
pub const MAX_IMPORT_TEXT: usize = 4000;
pub const MAX_IMPORT_TAGS: usize = 8;
const MAX_TAG: usize = 40;
const MAX_MINUTES: u32 = 100_000;
/// How many nodes of a JSON document are looked at, and how deep.
const MAX_NODES: usize = 20_000;
const MAX_DEPTH: usize = 10;
const MAX_SCRIPTS: usize = 64;

/// What a page says about its recipe. Nothing is stored from here but what
/// the caller picks: the image is only an address.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportedRecipe {
    pub title: String,
    pub note: String,
    /// The yield, when it names a number.
    pub servings: Option<f64>,
    pub prep_minutes: u32,
    pub cook_minutes: u32,
    pub tags: Vec<String>,
    pub ingredients: Vec<ReadIngredient>,
    pub steps: Vec<String>,
    /// An absolute address, kept for the caller to fetch or ignore.
    pub image: Option<String>,
    /// The address of the page.
    pub source: String,
}

/// What a page said, before it is cut to size.
#[derive(Default)]
struct Found {
    title: String,
    note: String,
    servings: Option<f64>,
    prep: u32,
    cook: u32,
    total: u32,
    keywords: Vec<String>,
    ingredients: Vec<String>,
    steps: Vec<String>,
    image: Option<String>,
}

/// The recipe of the page `url`, if it has one.
pub fn import(html: &str, url: &str) -> Option<ImportedRecipe> {
    let lower = html.to_ascii_lowercase();
    json_ld_scripts(html, &lower)
        .into_iter()
        .filter_map(parse_json)
        .find_map(|json| {
            let mut budget = MAX_NODES;
            let recipe = find_recipe(&json, 0, &mut budget)?;
            finish(from_json(recipe), url)
        })
        .or_else(|| finish(microdata(html, &lower)?, url))
}

fn finish(found: Found, url: &str) -> Option<ImportedRecipe> {
    let title = cap(&found.title, MAX_IMPORT_TITLE);
    let ingredients: Vec<ReadIngredient> = found
        .ingredients
        .iter()
        .map(|line| cap(line, MAX_IMPORT_TEXT))
        .filter(|line| !line.is_empty())
        .take(MAX_IMPORT_INGREDIENTS)
        .map(|line| read_ingredient(&line))
        .collect();
    let steps: Vec<String> = found
        .steps
        .iter()
        .map(|step| cap(step, MAX_IMPORT_TEXT))
        .filter(|step| !step.is_empty())
        .take(MAX_IMPORT_STEPS)
        .collect();
    if title.is_empty() || (ingredients.is_empty() && steps.is_empty()) {
        return None;
    }
    let (mut prep, mut cook) = (found.prep, found.cook);
    if cook == 0 && found.total > 0 {
        cook = found.total.saturating_sub(prep);
        if cook == 0 && prep == 0 {
            prep = 0;
        }
    }
    let mut tags: Vec<String> = Vec::new();
    for keyword in &found.keywords {
        let tag = cap(keyword, MAX_TAG);
        if !tag.is_empty() && !tags.iter().any(|t| t.to_lowercase() == tag.to_lowercase()) {
            tags.push(tag);
        }
        if tags.len() == MAX_IMPORT_TAGS {
            break;
        }
    }
    Some(ImportedRecipe {
        title,
        note: cap(&found.note, MAX_IMPORT_TEXT),
        servings: found.servings,
        prep_minutes: prep,
        cook_minutes: cook,
        tags,
        ingredients,
        steps,
        image: found.image,
        source: url.to_owned(),
    })
}

// ---- JSON-LD ----

/// The contents of every `<script type="application/ld+json">`.
fn json_ld_scripts<'a>(html: &'a str, lower: &str) -> Vec<&'a str> {
    let mut scripts = Vec::new();
    let mut at = 0;
    while scripts.len() < MAX_SCRIPTS {
        let Some(open) = lower[at..].find("<script").map(|i| at + i) else {
            break;
        };
        let Some(tag_end) = lower[open..].find('>').map(|i| open + i) else {
            break;
        };
        let close = lower[tag_end..]
            .find("</script")
            .map_or(html.len(), |i| tag_end + i);
        if lower[open..tag_end].contains("ld+json") {
            scripts.push(&html[tag_end + 1..close]);
        }
        at = close.max(tag_end + 1);
    }
    scripts
}

/// JSON as pages write it: tried as it is, then with the damage that is
/// easy to mend (raw line breaks in strings, a comma before a closing
/// bracket) and then with HTML entities decoded.
fn parse_json(script: &str) -> Option<Value> {
    let mut text = script.trim().to_owned();
    for marker in [
        "/*<![CDATA[*/",
        "/*]]>*/",
        "//<![CDATA[",
        "//]]>",
        "<![CDATA[",
        "]]>",
        "<!--",
        "-->",
    ] {
        text = text.replace(marker, "");
    }
    serde_json::from_str(&text)
        .ok()
        .or_else(|| serde_json::from_str(&mend(&text)).ok())
        .or_else(|| serde_json::from_str(&mend(&decode_entities(&text))).ok())
}

fn mend(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let (mut in_string, mut escaped) = (false, false);
    for c in json.chars() {
        if in_string {
            match c {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_string = false,
                c if (c as u32) < 0x20 => {
                    out.push(' ');
                    continue;
                }
                _ => {}
            }
        } else if c == '"' {
            in_string = true;
        } else if c == '}' || c == ']' {
            let kept = out.trim_end().len();
            if out[..kept].ends_with(',') {
                out.truncate(kept - 1);
            }
        }
        out.push(c);
    }
    out
}

fn is_recipe(object: &Map<String, Value>) -> bool {
    let is = |value: &Value| {
        value
            .as_str()
            .is_some_and(|t| t.rsplit(['/', ':', '#']).next() == Some("Recipe"))
    };
    match object.get("@type") {
        Some(Value::Array(types)) => types.iter().any(is),
        Some(other) => is(other),
        None => false,
    }
}

fn find_recipe<'a>(
    value: &'a Value,
    depth: usize,
    budget: &mut usize,
) -> Option<&'a Map<String, Value>> {
    if depth > MAX_DEPTH || *budget == 0 {
        return None;
    }
    *budget -= 1;
    match value {
        Value::Array(items) => items.iter().find_map(|v| find_recipe(v, depth + 1, budget)),
        Value::Object(object) if is_recipe(object) => Some(object),
        Value::Object(object) => object
            .values()
            .find_map(|v| find_recipe(v, depth + 1, budget)),
        _ => None,
    }
}

/// The text of a JSON value: a string, the first of a list, or what an
/// object (`HowToStep`, `ImageObject`) calls its text.
fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => strip_html(text),
        Value::Number(number) => number.to_string(),
        Value::Array(items) => items
            .iter()
            .map(text_of)
            .find(|text| !text.is_empty())
            .unwrap_or_default(),
        Value::Object(object) => ["text", "name", "@value"]
            .iter()
            .filter_map(|key| object.get(*key))
            .map(text_of)
            .find(|text| !text.is_empty())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Every text in a value that is a string or a list of them.
fn texts_of(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) => items.iter().flat_map(texts_of).collect(),
        other => text_of(other).lines().map(str::to_owned).collect(),
    }
}

fn from_json(recipe: &Map<String, Value>) -> Found {
    let get = |key: &str| recipe.get(key);
    let minutes = |key: &str| get(key).map_or(0, |v| duration_minutes(&text_of(v)));
    let title = ["name", "headline"]
        .iter()
        .filter_map(|key| get(key))
        .map(text_of)
        .find(|text| !text.is_empty())
        .unwrap_or_default();
    let mut found = Found {
        title,
        note: get("description").map(text_of).unwrap_or_default(),
        servings: get("recipeYield").and_then(servings_of),
        prep: minutes("prepTime"),
        cook: minutes("cookTime"),
        total: minutes("totalTime"),
        image: get("image").and_then(image_of),
        ..Found::default()
    };
    found.ingredients = ["recipeIngredient", "ingredients"]
        .iter()
        .filter_map(|key| get(key))
        .flat_map(texts_of)
        .collect();
    if let Some(instructions) = get("recipeInstructions") {
        let mut steps = Steps::default();
        steps.collect(instructions, 0);
        found.steps = steps.list;
    }
    found.keywords = match get("keywords") {
        Some(Value::String(text)) => split_keywords(&strip_html(text)),
        Some(Value::Array(items)) => items
            .iter()
            .flat_map(|v| split_keywords(&text_of(v)))
            .collect(),
        _ => Vec::new(),
    };
    found
}

fn split_keywords(text: &str) -> Vec<String> {
    text.split([',', ';', '\n'])
        .map(|tag| tag.trim().to_owned())
        .filter(|tag| !tag.is_empty())
        .collect()
}

fn image_of(value: &Value) -> Option<String> {
    let url = match value {
        Value::String(url) => url.trim().to_owned(),
        Value::Array(items) => return items.iter().find_map(image_of),
        Value::Object(object) => return object.get("url").and_then(image_of),
        _ => return None,
    };
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

/// The instructions of a recipe, as steps. A section's name goes in front
/// of its first step.
#[derive(Default)]
struct Steps {
    list: Vec<String>,
    section: Option<String>,
}

impl Steps {
    fn push(&mut self, text: &str) {
        for line in text.lines() {
            let line = unnumbered(line.trim());
            if line.is_empty() || self.list.len() >= MAX_IMPORT_STEPS {
                continue;
            }
            match self.section.take() {
                Some(section) => self.list.push(format!("{section}: {line}")),
                None => self.list.push(line.to_owned()),
            }
        }
    }

    fn collect(&mut self, value: &Value, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        match value {
            Value::String(text) => self.push(&strip_html(text)),
            Value::Array(items) => items.iter().for_each(|item| self.collect(item, depth + 1)),
            Value::Object(object) => {
                let own = ["text", "description"]
                    .iter()
                    .filter_map(|key| object.get(*key))
                    .map(text_of)
                    .find(|text| !text.is_empty());
                let name = object.get("name").map(text_of).unwrap_or_default();
                if let Some(items) = object.get("itemListElement").filter(|_| own.is_none()) {
                    // A section (or a list): its name leads its first step.
                    let before = self.section.take();
                    self.section = Some(name).filter(|name| !name.is_empty()).or(before);
                    self.collect(items, depth + 1);
                    self.section = None;
                } else {
                    self.push(&own.unwrap_or(name));
                }
            }
            _ => {}
        }
    }
}

/// A step without the number it may start with: `1. `, `2) `, `Schritt 3:`.
fn unnumbered(line: &str) -> &str {
    let lower = line.to_lowercase();
    let after_word = ["schritt", "step"]
        .iter()
        .find_map(|word| lower.strip_prefix(word).map(|rest| line.len() - rest.len()))
        .map_or(line, |at| line[at..].trim_start());
    let digits = after_word
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(after_word.len());
    if digits == 0 || digits > 3 {
        return line;
    }
    match after_word[digits..].strip_prefix(['.', ')', ':']) {
        Some(rest) if rest.starts_with(' ') || after_word.len() != line.len() => rest.trim_start(),
        _ => line,
    }
}

/// The first number in the yield: `4`, `4 Portionen`, `Makes 12`, `4-6`.
fn servings_of(value: &Value) -> Option<f64> {
    let first = match value {
        Value::Number(number) => number.as_f64(),
        Value::Array(items) => return items.iter().find_map(servings_of),
        Value::String(text) => first_number(&strip_html(text)),
        _ => None,
    }?;
    (first > 0.0 && first <= 1000.0).then_some(first)
}

fn first_number(text: &str) -> Option<f64> {
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let rest = &text[start..];
    let mut end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    if rest[end..].starts_with(['.', ','])
        && rest[end + 1..].starts_with(|c: char| c.is_ascii_digit())
    {
        let tail = &rest[end + 1..];
        end += 1 + tail
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(tail.len());
    }
    rest[..end].replace(',', ".").parse().ok()
}

/// Whole minutes of an ISO-8601 duration such as `PT1H30M` or `P0DT45M`;
/// 0 for anything else.
fn duration_minutes(text: &str) -> u32 {
    let text = text.trim().to_ascii_uppercase();
    let Some(body) = text.strip_prefix('P') else {
        return 0;
    };
    let mut seconds = 0.0;
    let mut number = String::new();
    let mut in_time = false;
    for c in body.chars() {
        match c {
            'T' => in_time = true,
            '0'..='9' | '.' => number.push(c),
            ',' => number.push('.'),
            unit => {
                let Ok(value) = number.parse::<f64>() else {
                    return 0;
                };
                number.clear();
                seconds += value
                    * match (unit, in_time) {
                        ('W', false) => 604_800.0,
                        ('D', false) => 86_400.0,
                        ('H', true) => 3600.0,
                        ('M', true) => 60.0,
                        ('S', true) => 1.0,
                        _ => return 0,
                    };
            }
        }
    }
    if !number.is_empty() || !seconds.is_finite() {
        return 0;
    }
    ((seconds / 60.0).round().min(f64::from(MAX_MINUTES))) as u32
}

// ---- microdata ----

/// The tag that opens at `at` (a `<`): its name, where it ends, and whether
/// it is closed in itself.
fn start_tag(lower: &str, at: usize) -> Option<(&str, usize, bool)> {
    let rest = &lower[at + 1..];
    let name_len = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    if name_len == 0 {
        return None;
    }
    let end = at + 1 + rest.find('>')? + 1;
    let name = &rest[..name_len];
    let closed = lower[..end].ends_with("/>")
        || matches!(
            name,
            "meta" | "img" | "link" | "br" | "input" | "hr" | "source"
        );
    Some((name, end, closed))
}

/// Where the element opened by `name` ends, after `from` (just past its
/// start tag): the end of its closing tag, and where the closing tag starts.
fn element_end(lower: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let (open, close) = (format!("<{name}"), format!("</{name}"));
    let mut depth = 1;
    let mut at = from;
    for _ in 0..10_000 {
        let next_open = lower[at..].find(&open).map(|i| at + i);
        let next_close = lower[at..].find(&close).map(|i| at + i)?;
        let word_ends = |pos: usize, len: usize| {
            lower[pos + len..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_ascii_alphanumeric())
        };
        match next_open {
            Some(pos) if pos < next_close => {
                if word_ends(pos, open.len()) && !start_tag(lower, pos)?.2 {
                    depth += 1;
                }
                at = pos + open.len();
            }
            _ => {
                if word_ends(next_close, close.len()) {
                    depth -= 1;
                    if depth == 0 {
                        let end = lower[next_close..].find('>')? + next_close + 1;
                        return Some((end, next_close));
                    }
                }
                at = next_close + close.len();
            }
        }
    }
    None
}

/// The value of an attribute in a tag, from the tag's original text.
fn attribute(tag: &str, lower_tag: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = lower_tag[from..].find(name) {
        let at = from + i;
        from = at + name.len();
        let before_ok = lower_tag[..at].ends_with(|c: char| c.is_ascii_whitespace());
        let rest = tag[from..].trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        if !before_ok {
            continue;
        }
        let rest = rest.trim_start();
        return Some(match rest.chars().next()? {
            quote @ ('"' | '\'') => rest[1..].split(quote).next()?.to_owned(),
            _ => rest
                .split(|c: char| c.is_ascii_whitespace() || c == '>')
                .next()?
                .to_owned(),
        });
    }
    None
}

fn microdata(html: &str, lower: &str) -> Option<Found> {
    let mut roots = lower.match_indices("schema.org/recipe").filter(|(at, _)| {
        // Only an `itemtype`, not a link that names the page.
        lower[..*at]
            .rfind('<')
            .is_some_and(|open| lower[open..*at].contains("itemtype"))
    });
    let (root, _) = roots.next()?;
    if roots.next().is_some() {
        return None;
    }
    let open = lower[..root].rfind('<')?;
    let (name, root_end, _) = start_tag(lower, open)?;
    let (end, _) = element_end(lower, name, root_end)?;
    let (body, body_lower) = (&html[root_end..end], &lower[root_end..end]);

    let mut found = Found::default();
    let mut at = 0;
    let mut tags = 0;
    while let Some(i) = body_lower[at..].find('<') {
        let open = at + i;
        at = open + 1;
        tags += 1;
        if tags > 20_000 {
            break;
        }
        let Some((name, tag_end, closed)) = start_tag(body_lower, open) else {
            continue;
        };
        let (tag, lower_tag) = (&body[open..tag_end], &body_lower[open..tag_end]);
        let has_scope = attribute(tag, lower_tag, "itemscope").is_some()
            || lower_tag.split_ascii_whitespace().any(|w| w == "itemscope");
        let (inner, past) = if closed {
            ("", tag_end)
        } else {
            match element_end(body_lower, name, tag_end) {
                Some((past, close)) => (&body[tag_end..close], past),
                None => ("", tag_end),
            }
        };
        if has_scope {
            let kind = attribute(tag, lower_tag, "itemtype")
                .unwrap_or_default()
                .to_lowercase();
            if !(kind.ends_with("/howtostep") || kind.ends_with("/howtosection")) {
                // A nested thing (author, rating, nutrition): not read.
                at = past;
                continue;
            }
        }
        let Some(prop) = attribute(tag, lower_tag, "itemprop") else {
            continue;
        };
        let value = ["content", "datetime"]
            .iter()
            .find_map(|a| attribute(tag, lower_tag, a))
            .map(|v| strip_html(&v))
            .unwrap_or_else(|| strip_html(inner));
        match prop.to_lowercase().as_str() {
            "name" if found.title.is_empty() => found.title = value,
            "description" if found.note.is_empty() => found.note = value,
            "recipeyield" if found.servings.is_none() => found.servings = first_number(&value),
            "preptime" => found.prep = duration_minutes(&value),
            "cooktime" => found.cook = duration_minutes(&value),
            "totaltime" => found.total = duration_minutes(&value),
            "recipeingredient" | "ingredients" => {
                found.ingredients.extend(value.lines().map(str::to_owned))
            }
            "recipeinstructions" => {
                let mut steps = Steps::default();
                steps.push(&value);
                found.steps.extend(steps.list);
            }
            "keywords" => found.keywords.extend(split_keywords(&value)),
            "image" if found.image.is_none() => {
                let src = ["src", "href", "content"]
                    .iter()
                    .find_map(|a| attribute(tag, lower_tag, a))
                    .unwrap_or(value);
                found.image = Some(src).filter(|s| s.starts_with("http"));
            }
            _ => {}
        }
        // What an element holds that is itself a property is read here, not
        // again from inside it, unless it is a plain container.
        if matches!(
            prop.to_lowercase().as_str(),
            "recipeingredient" | "ingredients" | "name" | "description" | "recipeyield"
        ) {
            at = past;
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn page(json: &str) -> String {
        format!(
            "<html><head><title>x</title><script type=\"application/ld+json\">{json}</script></head><body></body></html>"
        )
    }

    const URL: &str = "https://example.org/kuchen";

    fn lines(recipe: &ImportedRecipe) -> Vec<(Option<f64>, String, String)> {
        recipe
            .ingredients
            .iter()
            .map(|i| (i.quantity, i.unit.clone(), i.name.clone()))
            .collect()
    }

    #[test]
    fn a_single_recipe_object_is_read_in_full() {
        let html = page(
            r#"{"@context":"https://schema.org","@type":"Recipe","name":"Marmorkuchen &amp; Guss",
            "description":"<p>Saftig.</p>","recipeYield":"12 Stücke","prepTime":"PT20M","cookTime":"PT1H",
            "keywords":"Kuchen, Backen, kuchen, Sonntag","image":{"@type":"ImageObject","url":"https://example.org/k.jpg"},
            "recipeIngredient":["250 g Butter","4 Eier (Größe M)","1 Prise Salz"],
            "recipeInstructions":"1. Butter rühren.\n2. Eier unterrühren.\nBacken."}"#,
        );
        let recipe = import(&html, URL).unwrap();
        assert_eq!(recipe.title, "Marmorkuchen & Guss");
        assert_eq!(recipe.note, "Saftig.");
        assert_eq!(recipe.servings, Some(12.0));
        assert_eq!((recipe.prep_minutes, recipe.cook_minutes), (20, 60));
        assert_eq!(recipe.tags, ["Kuchen", "Backen", "Sonntag"]);
        assert_eq!(recipe.image.as_deref(), Some("https://example.org/k.jpg"));
        assert_eq!(recipe.source, URL);
        assert_eq!(
            lines(&recipe),
            [
                (Some(250.0), "g".into(), "Butter".into()),
                (Some(4.0), "".into(), "Eier".into()),
                (Some(1.0), "Prise".into(), "Salz".into()),
            ]
        );
        assert_eq!(
            recipe.steps,
            ["Butter rühren.", "Eier unterrühren.", "Backen."]
        );
    }

    #[test]
    fn the_recipe_is_found_in_arrays_graphs_type_lists_and_main_entities() {
        let bodies = [
            r#"[{"@type":"WebSite"},{"@type":"Recipe","name":"A","recipeIngredient":["1 Ei"]}]"#,
            r#"{"@graph":[{"@type":"Person","name":"Z"},{"@type":["Recipe","Article"],"name":"A","recipeIngredient":["1 Ei"]}]}"#,
            r#"{"@type":"WebPage","mainEntity":{"@type":"http://schema.org/Recipe","name":"A","recipeIngredient":"1 Ei"}}"#,
            r#"{"@type":"WebPage","mainEntityOfPage":{"@type":"Recipe","name":"A","ingredients":["1 Ei"]}}"#,
        ];
        for body in bodies {
            let recipe = import(&page(body), URL).unwrap_or_else(|| panic!("{body}"));
            assert_eq!(recipe.title, "A");
            assert_eq!(recipe.ingredients.len(), 1);
        }
    }

    #[test]
    fn instructions_in_every_shape_become_steps() {
        let html = page(
            r#"{"@type":"Recipe","name":"A","recipeIngredient":["1 Ei"],"recipeInstructions":[
            {"@type":"HowToSection","name":"Teig","itemListElement":[
              {"@type":"HowToStep","text":"Mehl sieben."},{"@type":"HowToStep","text":"Kneten."}]},
            {"@type":"HowToSection","name":"Guss","itemListElement":[{"@type":"HowToStep","name":"Schritt 1: Schokolade schmelzen"}]},
            {"@type":"HowToStep","text":"<p>Servieren.</p>"},
            "Genießen."]}"#,
        );
        let recipe = import(&html, URL).unwrap();
        assert_eq!(
            recipe.steps,
            [
                "Teig: Mehl sieben.",
                "Kneten.",
                "Guss: Schokolade schmelzen",
                "Servieren.",
                "Genießen."
            ]
        );
    }

    #[test]
    fn yields_and_durations_are_read_in_their_shapes() {
        for (yield_json, expected) in [
            ("4", Some(4.0)),
            ("\"4 Portionen\"", Some(4.0)),
            ("[\"6\",\"6 servings\"]", Some(6.0)),
            ("\"4-6 Personen\"", Some(4.0)),
            ("\"1,5 Liter\"", Some(1.5)),
            ("\"Brot\"", None),
            ("0", None),
        ] {
            let html = page(&format!(
                r#"{{"@type":"Recipe","name":"A","recipeYield":{yield_json},"recipeIngredient":["1 Ei"]}}"#
            ));
            assert_eq!(
                import(&html, URL).unwrap().servings,
                expected,
                "{yield_json}"
            );
        }
        for (text, minutes) in [
            ("PT1H30M", 90),
            ("PT45M", 45),
            ("P0DT1H", 60),
            ("P1DT2H", 26 * 60),
            ("PT90S", 2),
            ("pt15m", 15),
            ("PT", 0),
            ("15 min", 0),
            ("PT1X", 0),
            ("P1M", 0),
        ] {
            assert_eq!(duration_minutes(text), minutes, "{text}");
        }
    }

    #[test]
    fn only_the_total_time_counts_as_cooking_time() {
        let html = page(
            r#"{"@type":"Recipe","name":"A","totalTime":"PT50M","prepTime":"PT20M","recipeIngredient":["1 Ei"]}"#,
        );
        let recipe = import(&html, URL).unwrap();
        assert_eq!((recipe.prep_minutes, recipe.cook_minutes), (20, 30));
    }

    #[test]
    fn common_damage_in_the_json_is_mended() {
        let damaged = [
            // CDATA and comment wrappers.
            "//<![CDATA[\n{\"@type\":\"Recipe\",\"name\":\"A\",\"recipeIngredient\":[\"1 Ei\"]}\n//]]>",
            "<!-- {\"@type\":\"Recipe\",\"name\":\"A\",\"recipeIngredient\":[\"1 Ei\"]} -->",
            // Trailing commas and a raw line break in a string.
            "{\"@type\":\"Recipe\",\"name\":\"A\",\"recipeIngredient\":[\"1 Ei\",],}",
            "{\"@type\":\"Recipe\",\"name\":\"A\nB\",\"recipeIngredient\":[\"1 Ei\"]}",
            // Entities where the quotes should be.
            "{&quot;@type&quot;:&quot;Recipe&quot;,&quot;name&quot;:&quot;A&quot;,&quot;recipeIngredient&quot;:[&quot;1 Ei&quot;]}",
        ];
        for json in damaged {
            let recipe = import(&page(json), URL).unwrap_or_else(|| panic!("{json}"));
            assert!(recipe.title.starts_with('A'), "{json}");
        }
    }

    #[test]
    fn sizes_are_capped() {
        let ingredients: Vec<String> = (0..150).map(|i| format!("\"{i} g Zutat\"")).collect();
        let steps: Vec<String> = (0..150).map(|i| format!("\"Schritt {i}\"")).collect();
        let tags: Vec<String> = (0..20).map(|i| format!("tag{i}")).collect();
        let html = page(&format!(
            r#"{{"@type":"Recipe","name":"{}","description":"{}","recipeIngredient":[{}],"recipeInstructions":[{},"{}"],"keywords":"{}"}}"#,
            "T".repeat(500),
            "d".repeat(9000),
            ingredients.join(","),
            steps.join(","),
            "s".repeat(9000),
            tags.join(", "),
        ));
        let recipe = import(&html, URL).unwrap();
        assert_eq!(recipe.title.chars().count(), MAX_IMPORT_TITLE);
        assert_eq!(recipe.note.chars().count(), MAX_IMPORT_TEXT);
        assert_eq!(recipe.ingredients.len(), MAX_IMPORT_INGREDIENTS);
        assert_eq!(recipe.steps.len(), MAX_IMPORT_STEPS);
        assert_eq!(recipe.tags.len(), MAX_IMPORT_TAGS);
        let long = import(
            &page(&format!(
                r#"{{"@type":"Recipe","name":"A","recipeInstructions":["{}"]}}"#,
                "s".repeat(9000)
            )),
            URL,
        )
        .unwrap();
        assert_eq!(long.steps[0].chars().count(), MAX_IMPORT_TEXT);
    }

    #[test]
    fn pages_without_a_usable_recipe_give_nothing() {
        for html in [
            "",
            "<html><body>Hallo</body></html>",
            &page(r#"{"@type":"Article","name":"A"}"#),
            &page(r#"{"@type":"Recipe","name":"Nur ein Titel"}"#),
            &page(r#"{"@type":"Recipe","recipeIngredient":["1 Ei"]}"#),
            &page("not json at all"),
            "<script type=\"application/ld+json\">{\"@type\":\"Recipe\"",
        ] {
            assert_eq!(import(html, URL), None, "{html}");
        }
    }

    #[test]
    fn simple_microdata_is_read_when_there_is_no_json() {
        let html = r#"<div itemscope itemtype="https://schema.org/Recipe">
            <h1 itemprop="name">Pfannkuchen</h1>
            <span itemprop="author" itemscope itemtype="https://schema.org/Person"><span itemprop="name">Oma</span></span>
            <meta itemprop="prepTime" content="PT10M"><time itemprop="cookTime" datetime="PT20M">20 min</time>
            <span itemprop="recipeYield">4 Portionen</span>
            <ul><li itemprop="recipeIngredient">250 g Mehl</li><li itemprop="recipeIngredient">2 Eier</li></ul>
            <ol><li itemprop="recipeInstructions">Teig rühren.</li><li itemprop="recipeInstructions">Ausbacken.</li></ol>
            </div>"#;
        let recipe = import(html, URL).unwrap();
        assert_eq!(recipe.title, "Pfannkuchen");
        assert_eq!(recipe.servings, Some(4.0));
        assert_eq!((recipe.prep_minutes, recipe.cook_minutes), (10, 20));
        assert_eq!(recipe.ingredients.len(), 2);
        assert_eq!(recipe.steps, ["Teig rühren.", "Ausbacken."]);
    }

    #[test]
    fn microdata_with_two_recipes_is_left_alone() {
        let one = r#"<div itemscope itemtype="https://schema.org/Recipe"><h1 itemprop="name">A</h1><li itemprop="recipeIngredient">1 Ei</li></div>"#;
        assert!(import(one, URL).is_some());
        assert_eq!(import(&format!("{one}{one}"), URL), None);
    }

    proptest! {
        #[test]
        fn any_text_is_survived(input in ".{0,300}") {
            let _ = import(&input, URL);
            let _ = import(&page(&input), URL);
            let _ = strip_html(&input);
        }

        #[test]
        fn broken_markup_is_survived(parts in proptest::collection::vec(
            prop_oneof![
                Just("<script type=\"application/ld+json\">"), Just("</script>"), Just("{\"@type\":\"Recipe\""),
                Just(",\"name\":\"x\""), Just(",\"recipeIngredient\":[\"1 g a\"]"), Just("}"), Just("["), Just("]"),
                Just("<div itemscope itemtype=\"https://schema.org/Recipe\">"), Just("<li itemprop=\"recipeIngredient\">"),
                Just("</li>"), Just("<"), Just(">"), Just("&"), Just("<!--"), Just("é"), Just("itemprop="),
                Just("\"recipeInstructions\":"), Just("\"HowToSection\""), Just("<![CDATA["),
            ],
            0..30,
        )) {
            let html = parts.concat();
            let _ = import(&html, URL);
        }
    }
}
