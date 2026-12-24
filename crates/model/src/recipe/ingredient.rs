//! One line of a recipe's ingredients, split into how much, of what, and
//! what to do with it.

use super::unit::Unit;

/// An ingredient line read. A line with no amount has `quantity: None`;
/// a line that is nothing but an amount is returned whole as the name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReadIngredient {
    pub quantity: Option<f64>,
    /// The end of a range such as `2-3 Zwiebeln`; always above `quantity`.
    pub quantity_to: Option<f64>,
    /// A metric unit as its symbol (`g`, `ml`), any other as it was typed
    /// (`EL`, `Bund`, `cloves`); empty for a plain count.
    pub unit: String,
    pub name: String,
    /// What came after a comma or in brackets: `fein gehackt`, `3,5 %`.
    pub note: String,
}

const BULLETS: &[char] = &['-', '•', '*', '–', '·', '□', '☐', '▢', '—'];
const APPROXIMATELY: &[&str] = &[
    "ca",
    "circa",
    "etwa",
    "ungefähr",
    "rund",
    "approx",
    "approximately",
    "about",
    "around",
];

/// Reads `200 g Mehl`, `1 1/2 TL Salz`, `½ Bund Petersilie, gehackt`,
/// `2-3 Zwiebeln`, `ca. 100ml Milch (3,5 %)`, `2 large eggs, beaten`,
/// `1 (400 g) Dose Tomaten` and `Salz und Pfeffer`, in German or English.
pub fn read_ingredient(line: &str) -> ReadIngredient {
    let read = parse(line);
    // A reading that rendering and reading again would change is not to be
    // trusted: the line stays as the name, whole.
    if parse(&render_ingredient(&read)) != read {
        return whole_line(line);
    }
    read
}

/// A line without its bullet, split into the text before the first comma
/// and the notes (what stood in brackets, what followed the comma).
fn split_line(line: &str) -> (String, String) {
    let unbullet = |text: &str| {
        fold(text.trim_start_matches(|c: char| c.is_whitespace() || BULLETS.contains(&c)))
    };
    let (main, mut notes) = take_brackets(&unbullet(line));
    let (main, comma_note) = split_comma(&main);
    notes.extend(Some(comma_note).filter(|note| !note.is_empty()));
    (unbullet(&main), notes.join(", "))
}

fn whole_line(line: &str) -> ReadIngredient {
    let (main, note) = split_line(line);
    ReadIngredient {
        name: main,
        note,
        ..ReadIngredient::default()
    }
}

fn parse(line: &str) -> ReadIngredient {
    let (main, note) = split_line(line);
    let main = main.as_str();
    let whole = || whole_line(line);
    let Some((quantity, quantity_to, after_number)) = read_quantity(main) else {
        return ReadIngredient {
            name: tidy(main),
            note,
            ..ReadIngredient::default()
        };
    };
    let (unit, after_unit) = read_unit(after_number);
    // "3 Stück" with nothing after it: the unit is all there is.
    let (first, _) = word(after_number);
    if unit.is_empty() && !first.is_empty() && Unit::parse(first).is_some() {
        return whole();
    }
    let name = tidy(strip_of(after_unit, !unit.is_empty()));
    // Another number where the name should start: not an amount to trust.
    if name.is_empty()
        || name.starts_with(|c: char| c.is_ascii_digit() || vulgar(c).is_some())
        || Unit::parse(&name).is_some()
    {
        return whole();
    }
    ReadIngredient {
        quantity: Some(quantity),
        quantity_to,
        unit,
        name,
        note,
    }
}

/// The line as a person would type it, which [`read_ingredient`] reads back
/// into the same parts.
pub fn render_ingredient(ingredient: &ReadIngredient) -> String {
    let mut parts = Vec::new();
    if let Some(quantity) = ingredient.quantity {
        let mut amount = number_text(quantity);
        if let Some(to) = ingredient.quantity_to {
            amount = format!("{amount}-{}", number_text(to));
        }
        parts.push(amount);
        if !ingredient.unit.is_empty() {
            parts.push(ingredient.unit.clone());
        }
    }
    parts.push(ingredient.name.clone());
    let mut line = parts.join(" ");
    if !ingredient.note.is_empty() {
        line.push_str(", ");
        line.push_str(&ingredient.note);
    }
    line
}

fn number_text(value: f64) -> String {
    format!("{}", (value * 1e4).round() / 1e4)
}

/// White space folded to single spaces.
fn fold(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Leading and trailing marks of a name: not part of it.
fn tidy(name: &str) -> String {
    name.trim_matches(|c: char| c.is_whitespace() || ".,;:–—-".contains(c))
        .to_owned()
}

/// The text without its `( … )` groups, and what was inside them.
fn take_brackets(text: &str) -> (String, Vec<String>) {
    let mut main = String::new();
    let mut notes = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        // The innermost group: a "(" inside stays where it is.
        let inner = &rest[open + 1..open + close];
        let (start, inner) = match inner.rfind('(') {
            Some(at) => (open + 1 + at, &inner[at + 1..]),
            None => (open, inner),
        };
        main.push_str(&rest[..start]);
        main.push(' ');
        let inner = inner.trim();
        if !inner.is_empty() {
            notes.push(fold(inner));
        }
        rest = &rest[open + close + 1..];
    }
    main.push_str(rest);
    (fold(&main), notes)
}

/// The text before the first comma that is not a decimal comma, and after.
fn split_comma(text: &str) -> (String, String) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (i, &(at, c)) in chars.iter().enumerate() {
        if c != ',' {
            continue;
        }
        let digit_before = i > 0 && chars[i - 1].1.is_ascii_digit();
        let digit_after = chars.get(i + 1).is_some_and(|c| c.1.is_ascii_digit());
        if digit_before && digit_after {
            continue;
        }
        return (text[..at].to_owned(), fold(&text[at + 1..]));
    }
    (text.to_owned(), String::new())
}

const WORD_NUMBERS: &[(&str, f64)] = &[
    ("ein", 1.0),
    ("eine", 1.0),
    ("einen", 1.0),
    ("einem", 1.0),
    ("einer", 1.0),
    ("one", 1.0),
    ("zwei", 2.0),
    ("two", 2.0),
    ("drei", 3.0),
    ("three", 3.0),
    ("vier", 4.0),
    ("four", 4.0),
    ("fünf", 5.0),
    ("five", 5.0),
    ("sechs", 6.0),
    ("six", 6.0),
    ("zehn", 10.0),
    ("ten", 10.0),
];

/// The first alphabetic word of `text`, with a dot that ends it, and what
/// follows it.
fn word(text: &str) -> (&str, &str) {
    let end = text
        .char_indices()
        .find(|(_, c)| !c.is_alphabetic())
        .map_or(text.len(), |(at, _)| at);
    let end = if text[end..].starts_with('.') {
        end + 1
    } else {
        end
    };
    (&text[..end], text[end..].trim_start())
}

fn plain(word: &str) -> String {
    word.trim_end_matches('.').to_lowercase()
}

fn vulgar(c: char) -> Option<f64> {
    Some(match c {
        '½' => 0.5,
        '⅓' => 1.0 / 3.0,
        '⅔' => 2.0 / 3.0,
        '¼' => 0.25,
        '¾' => 0.75,
        '⅛' => 0.125,
        '⅜' => 0.375,
        '⅝' => 0.625,
        '⅞' => 0.875,
        '⅕' => 0.2,
        '⅖' => 0.4,
        _ => return None,
    })
}

/// One number at the start of `text`: `200`, `1,5`, `1/2`, `½`, `1½`,
/// `1 1/2`, `ein`.
fn read_number(text: &str) -> Option<(f64, &str)> {
    let first = text.chars().next()?;
    if let Some(value) = vulgar(first) {
        return Some((value, text[first.len_utf8()..].trim_start()));
    }
    if !first.is_ascii_digit() {
        let (w, rest) = word(text);
        let lower = plain(w);
        let value = WORD_NUMBERS
            .iter()
            .find(|(name, _)| *name == lower)
            .map(|(_, value)| *value)?;
        // "eine halbe Zitrone" is a half.
        let (next, after) = word(rest);
        if plain(next).starts_with("halb") && !after.is_empty() {
            return Some((0.5, after));
        }
        return Some((value, rest));
    }
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let mut end = digits(text);
    let mut rest = &text[end..];
    if let Some(after) = rest.strip_prefix('/')
        && after.starts_with(|c: char| c.is_ascii_digit())
    {
        let den_end = digits(after);
        let (num, den): (f64, f64) = (text[..end].parse().ok()?, after[..den_end].parse().ok()?);
        if den == 0.0 {
            return None;
        }
        return Some((num / den, after[den_end..].trim_start()));
    }
    if rest.starts_with(['.', ',']) && rest[1..].starts_with(|c: char| c.is_ascii_digit()) {
        end += 1 + digits(&rest[1..]);
        rest = &text[end..];
    }
    let mut value: f64 = text[..end].replace(',', ".").parse().ok()?;
    if let Some(part) = rest.chars().next().and_then(vulgar) {
        value += part;
        rest = &rest[rest.chars().next()?.len_utf8()..];
    } else if !text[..end].contains(['.', ',']) {
        // A mixed number: `1 1/2`.
        let trimmed = rest.trim_start();
        if trimmed.len() < rest.len() && trimmed.starts_with(|c: char| c.is_ascii_digit()) {
            let n = digits(trimmed);
            if let Some(after) = trimmed[n..].strip_prefix('/')
                && after.starts_with(|c: char| c.is_ascii_digit())
            {
                let d = digits(after);
                let (num, den): (f64, f64) = (trimmed[..n].parse().ok()?, after[..d].parse().ok()?);
                if den > 0.0 {
                    value += num / den;
                    rest = &after[d..];
                }
            }
        }
    }
    Some((value, rest.trim_start()))
}

/// The amount at the start of a line: `ca. 2-3`, `1 1/2`, `a`.
fn read_quantity(text: &str) -> Option<(f64, Option<f64>, &str)> {
    let mut text = text;
    let (first, rest) = word(text);
    if APPROXIMATELY.contains(&plain(first).as_str()) {
        text = rest;
    }
    text = text.strip_prefix('~').unwrap_or(text).trim_start();
    let (from, mut rest) = match read_number(text) {
        Some(found) => found,
        None => {
            // "a pinch of salt": an article before a unit is one.
            let (article, after) = word(text);
            let (unit, _) = word(after);
            if matches!(plain(article).as_str(), "a" | "an")
                && Unit::parse(unit).is_some()
                && !unit.is_empty()
            {
                (1.0, after)
            } else {
                return None;
            }
        }
    };
    let mut to = None;
    for dash in ["-", "–", "—"] {
        if let Some(after) = rest.strip_prefix(dash)
            && let Some((end, after)) = read_number(after.trim_start())
            && end > from
        {
            to = Some(end);
            rest = after;
            break;
        }
    }
    if to.is_none() {
        let (joiner, after) = word(rest);
        if matches!(plain(joiner).as_str(), "bis" | "to")
            && let Some((end, after)) = read_number(after)
            && end > from
        {
            to = Some(end);
            rest = after;
        }
    }
    if !(from.is_finite() && from <= 100_000.0) || to.is_some_and(|to| to > 100_000.0) {
        return None;
    }
    let round = |value: f64| (value * 1e4).round() / 1e4;
    Some((round(from), to.map(round), rest))
}

/// The unit after an amount, as it should be kept, and the rest.
fn read_unit(text: &str) -> (String, &str) {
    let (first, rest) = word(text);
    if first.is_empty() {
        return (String::new(), text);
    }
    let (first, rest) = if plain(first) == "fl" {
        let (second, after) = word(rest);
        if plain(second) == "oz" {
            return ("fl oz".to_owned(), after);
        }
        (first, rest)
    } else {
        (first, rest)
    };
    // A unit with nothing after it is the thing itself ("3 Stück").
    match Unit::parse(first) {
        Some(unit) if !rest.trim_matches(|c: char| !c.is_alphanumeric()).is_empty() => {
            let symbol = unit
                .metric_symbol()
                .map_or_else(|| first.to_owned(), str::to_owned);
            (symbol, rest)
        }
        _ => (String::new(), text),
    }
}

/// `of flour`, `von Mehl`: the word between a unit and the thing.
fn strip_of(text: &str, after_unit: bool) -> &str {
    if after_unit {
        let (w, rest) = word(text);
        if matches!(plain(w).as_str(), "of" | "von" | "vom") && !rest.is_empty() {
            return rest;
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> (Option<f64>, Option<f64>, String, String, String) {
        let r = read_ingredient(line);
        (r.quantity, r.quantity_to, r.unit, r.name, r.note)
    }

    fn case(
        line: &str,
        quantity: Option<f64>,
        to: Option<f64>,
        unit: &str,
        name: &str,
        note: &str,
    ) {
        assert_eq!(
            read(line),
            (
                quantity,
                to,
                unit.to_owned(),
                name.to_owned(),
                note.to_owned()
            ),
            "{line}"
        );
    }

    #[test]
    fn lines_are_split_into_amount_unit_name_and_note() {
        case("200 g Mehl", Some(200.0), None, "g", "Mehl", "");
        case("200g Mehl", Some(200.0), None, "g", "Mehl", "");
        case("1 1/2 TL Salz", Some(1.5), None, "TL", "Salz", "");
        case(
            "½ Bund Petersilie, gehackt",
            Some(0.5),
            None,
            "Bund",
            "Petersilie",
            "gehackt",
        );
        case("2-3 Zwiebeln", Some(2.0), Some(3.0), "", "Zwiebeln", "");
        case("2 bis 3 Zwiebeln", Some(2.0), Some(3.0), "", "Zwiebeln", "");
        case("2 to 3 onions", Some(2.0), Some(3.0), "", "onions", "");
        case(
            "ca. 100ml Milch (3,5 %)",
            Some(100.0),
            None,
            "ml",
            "Milch",
            "3,5 %",
        );
        case("Salz und Pfeffer", None, None, "", "Salz und Pfeffer", "");
        case(
            "2 large eggs, beaten",
            Some(2.0),
            None,
            "",
            "large eggs",
            "beaten",
        );
        case(
            "1 (400 g) Dose Tomaten",
            Some(1.0),
            None,
            "Dose",
            "Tomaten",
            "400 g",
        );
        case("1,5 kg Kartoffeln", Some(1.5), None, "kg", "Kartoffeln", "");
        case("1.5 l Wasser", Some(1.5), None, "l", "Wasser", "");
        case("1/2 l Milch", Some(0.5), None, "l", "Milch", "");
        case("1½ Tassen Mehl", Some(1.5), None, "Tassen", "Mehl", "");
        case("¼ TL Zimt", Some(0.25), None, "TL", "Zimt", "");
        case("1 Zehe Knoblauch", Some(1.0), None, "Zehe", "Knoblauch", "");
        case(
            "3 Knoblauchzehen, gepresst",
            Some(3.0),
            None,
            "",
            "Knoblauchzehen",
            "gepresst",
        );
        case("eine Prise Salz", Some(1.0), None, "Prise", "Salz", "");
        case(
            "ein Bund Petersilie",
            Some(1.0),
            None,
            "Bund",
            "Petersilie",
            "",
        );
        case("eine halbe Zitrone", Some(0.5), None, "", "Zitrone", "");
        case("zwei Eier", Some(2.0), None, "", "Eier", "");
        case("a pinch of salt", Some(1.0), None, "pinch", "salt", "");
        case("2 cups of flour", Some(2.0), None, "cups", "flour", "");
        case("2 tbsp olive oil", Some(2.0), None, "tbsp", "olive oil", "");
        case(
            "1 tsp. vanilla extract",
            Some(1.0),
            None,
            "tsp.",
            "vanilla extract",
            "",
        );
        case("2 EL Olivenöl", Some(2.0), None, "EL", "Olivenöl", "");
        case(
            "1 Pck. Vanillezucker",
            Some(1.0),
            None,
            "Pck.",
            "Vanillezucker",
            "",
        );
        case("4 Eier (Größe M)", Some(4.0), None, "", "Eier", "Größe M");
        case(
            "8 oz cream cheese, softened",
            Some(8.0),
            None,
            "oz",
            "cream cheese",
            "softened",
        );
        case("2 fl oz milk", Some(2.0), None, "fl oz", "milk", "");
        case("- 250 ml Sahne", Some(250.0), None, "ml", "Sahne", "");
        case("• 3 EL Zucker", Some(3.0), None, "EL", "Zucker", "");
        case(
            "100-150 g Butter",
            Some(100.0),
            Some(150.0),
            "g",
            "Butter",
            "",
        );
        case("1 - 2 EL Honig", Some(1.0), Some(2.0), "EL", "Honig", "");
        case(
            "etwa 2 EL Öl zum Braten",
            Some(2.0),
            None,
            "EL",
            "Öl zum Braten",
            "",
        );
        case(
            "Butter für die Form",
            None,
            None,
            "",
            "Butter für die Form",
            "",
        );
        case(
            "Saft einer Zitrone",
            None,
            None,
            "",
            "Saft einer Zitrone",
            "",
        );
        case("200 g", None, None, "", "200 g", "");
        case("3 Stück", None, None, "", "3 Stück", "");
        case("2 Stück Äpfel", Some(2.0), None, "Stück", "Äpfel", "");
        case(
            "1 kg Mehl (Type 405), gesiebt",
            Some(1.0),
            None,
            "kg",
            "Mehl",
            "Type 405, gesiebt",
        );
        case("", None, None, "", "", "");
        case("0 g Mehl", Some(0.0), None, "g", "Mehl", "");
        case("  3   Eier  ", Some(3.0), None, "", "Eier", "");
        case(
            "1 EL Zucker, 1 Prise Salz",
            Some(1.0),
            None,
            "EL",
            "Zucker",
            "1 Prise Salz",
        );
        case("5-2 Eier", None, None, "", "5-2 Eier", "");
    }

    #[test]
    fn a_line_read_rendered_and_read_again_is_the_same() {
        for line in [
            "200 g Mehl",
            "1 1/2 TL Salz",
            "½ Bund Petersilie, gehackt",
            "2-3 Zwiebeln",
            "ca. 100ml Milch (3,5 %)",
            "Salz und Pfeffer",
            "2 large eggs, beaten",
            "1 (400 g) Dose Tomaten",
            "⅓ Tasse Zucker",
            "200 g",
            "eine Prise Salz",
            "2 Pck. Hefe (je 7 g), frisch, zerbröselt",
            "1 EL Zucker, 1 Prise Salz",
            "a pinch of salt",
            "1,25 l Brühe",
        ] {
            let first = read_ingredient(line);
            let again = read_ingredient(&render_ingredient(&first));
            assert_eq!(first, again, "{line}");
        }
    }

    #[test]
    fn rendering_writes_the_line_a_person_would() {
        let line = render_ingredient(&read_ingredient("½ Bund Petersilie (frisch)"));
        assert_eq!(line, "0.5 Bund Petersilie, frisch");
    }
}
