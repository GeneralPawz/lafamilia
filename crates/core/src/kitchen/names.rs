//! When an ingredient and a thing in the inventory are the same: names
//! compared the way a person would, in German and English.

/// A word with umlauts and `ß` folded and its ending cut, so that
/// `Tomaten`, `Tomate`; `Zwiebeln`, `Zwiebel`; `Äpfel`, `Apfel`; `eggs`,
/// `egg` come out alike. Both sides of a comparison go through this, so it
/// only has to be the same, not right.
fn stem(word: &str) -> String {
    let mut w = String::with_capacity(word.len());
    for c in word.chars() {
        match c {
            'ä' => w.push('a'),
            'ö' => w.push('o'),
            'ü' => w.push('u'),
            'ß' => w.push_str("ss"),
            'é' | 'è' | 'ê' => w.push('e'),
            c => w.push(c),
        }
    }
    let len = w.chars().count();
    if w.ends_with("eier") {
        w.truncate(w.len() - 2);
    } else if len > 4 && w.ends_with("ies") {
        w.truncate(w.len() - 3);
        w.push('y');
    } else if len > 4 && w.ends_with("oes") {
        w.truncate(w.len() - 2);
    } else if len > 5 && (w.ends_with("eln") || w.ends_with("ern")) {
        w.truncate(w.len() - 1);
    } else if len > 4 && w.ends_with("en") {
        w.truncate(w.len() - 2);
    } else if len > 3
        && (w.ends_with('e')
            || (w.ends_with('s') && !["ss", "us", "is"].iter().any(|x| w.ends_with(x))))
    {
        w.truncate(w.len() - 1);
    }
    w
}

/// The lowercase words of a name, without their stems cut.
fn plain_words(name: &str) -> Vec<String> {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The stems of a name's words.
pub(super) fn words(name: &str) -> Vec<String> {
    plain_words(name).iter().map(|word| stem(word)).collect()
}

/// A name as a key: what two spellings of one thing share.
pub(super) fn key(name: &str) -> String {
    words(name).join(" ")
}

/// Compounds that are not what their last part says: kokosmilch is not
/// milk. Written as the folded, stemmed first part and last part.
const NOT_THE_SAME: &[(&str, &str)] = &[
    ("kokos", "milch"),
    ("butter", "milch"),
    ("soja", "milch"),
    ("hafer", "milch"),
    ("mandel", "milch"),
    ("reis", "milch"),
    ("kondens", "milch"),
    ("sauer", "sahn"),
    ("saur", "sahn"),
    ("erdnuss", "butter"),
    ("erdnuss", "ol"),
    ("kokos", "nuss"),
    ("erd", "nuss"),
    ("kokos", "ol"),
    ("kokos", "wasser"),
    ("vanille", "zucker"),
    ("puder", "zucker"),
    ("suss", "kartoffel"),
    ("fruhlings", "zwiebel"),
    ("tomaten", "mark"),
    ("blatter", "teig"),
    ("hefe", "teig"),
    ("coconut", "milk"),
    ("butter", "milk"),
    ("almond", "milk"),
    ("soy", "milk"),
    ("oat", "milk"),
    ("peanut", "butter"),
    ("coconut", "oil"),
    ("sweet", "potato"),
    ("spring", "onion"),
];

/// Whether an ingredient and an inventory item are the same thing: the
/// same words (singular or plural), or the same last word, or one's last
/// word ends in the other's (`Vollmilch` is `Milch`), unless the pair is
/// on the list of compounds that change what a thing is.
pub(super) fn same_thing(ingredient: &str, item: &str) -> bool {
    let (a, b) = (words(ingredient), words(item));
    let (Some(last_a), Some(last_b)) = (a.last(), b.last()) else {
        return false;
    };
    let (joined_a, joined_b) = (a.concat(), b.concat());
    if joined_a == joined_b {
        return true;
    }
    let differs = NOT_THE_SAME.iter().any(|(first, last)| {
        let compound = format!("{first}{last}");
        // The shorter text may be `kokos` and `milch` as two words.
        joined_a.contains(&compound) != joined_b.contains(&compound)
    });
    if differs {
        return false;
    }
    if last_a == last_b {
        return true;
    }
    let (short, long) = if last_a.len() <= last_b.len() {
        (last_a, last_b)
    } else {
        (last_b, last_a)
    };
    (short.chars().count() >= 3 || short == "ei") && long.ends_with(short.as_str())
}

const STAPLES: &[&str] = &["salz", "salt", "pfeffer", "pepper", "wasser", "water"];

/// Things every kitchen has and no recipe's shopping list needs: salt,
/// pepper and water, alone or in a pair (`Salz und Pfeffer`, `black
/// pepper`, `Meersalz`).
pub(super) fn is_staple(name: &str) -> bool {
    let words = plain_words(name);
    if words.is_empty() {
        return false;
    }
    let part_is_staple = |part: &[String]| {
        let (Some(first), Some(last)) = (part.first(), part.last()) else {
            return false;
        };
        let staple = |word: &String| {
            STAPLES.iter().any(|s| word == s)
                || ["salz", "pfeffer"]
                    .iter()
                    .any(|s| word.len() > s.len() + 2 && word.ends_with(s))
        };
        staple(first) || (part.len() <= 2 && staple(last))
    };
    words
        .split(|word| matches!(word.as_str(), "und" | "and" | "oder" | "or"))
        .filter(|part| !part.is_empty())
        .all(part_is_staple)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_way_a_person_would_say_it() {
        for (ingredient, item, same) in [
            ("Milch", "Milch", true),
            ("Vollmilch", "Milch", true),
            ("Milch", "Vollmilch", true),
            ("Kokosmilch", "Milch", false),
            ("Milch", "Kokosmilch", false),
            ("Buttermilch", "Milch", false),
            ("Haferdrink", "Milch", false),
            ("Tomaten", "Tomate", true),
            ("Tomate", "Tomaten", true),
            ("Tomatenmark", "Tomaten", false),
            ("Zwiebeln", "Zwiebel", true),
            ("rote Zwiebel", "Zwiebel", true),
            ("Frühlingszwiebeln", "Zwiebeln", false),
            ("Eier", "Ei", true),
            ("Hühnereier", "Eier", true),
            ("Äpfel", "Apfel", true),
            ("Kartoffeln", "Kartoffel", true),
            ("Süßkartoffeln", "Kartoffeln", false),
            ("Süßkartoffel", "Süßkartoffeln", true),
            ("Mehl", "Weizenmehl", true),
            ("Butter", "Erdnussbutter", false),
            ("Butter", "Butter", true),
            ("Zucker", "Puderzucker", false),
            ("Zucker", "Vanillezucker", false),
            ("Zucker", "brauner Zucker", true),
            ("Nudeln", "Nudel", true),
            ("Spaghetti", "Nudeln", false),
            ("Reis", "Basmatireis", true),
            ("Frischkäse", "Käse", true),
            ("Olivenöl", "Öl", false),
            ("Olivenöl", "Olivenöl", true),
            ("Möhren", "Möhre", true),
            ("eggs", "egg", true),
            ("tomatoes", "tomato", true),
            ("cherries", "cherry", true),
            ("whole milk", "milk", true),
            ("coconut milk", "milk", false),
            ("peanut butter", "butter", false),
            ("sweet potatoes", "potatoes", false),
            ("Hefe", "Hefeteig", false),
            ("", "Milch", false),
            ("Milch", "", false),
        ] {
            assert_eq!(same_thing(ingredient, item), same, "{ingredient} / {item}");
        }
    }

    #[test]
    fn salt_pepper_and_water_are_staples() {
        for name in [
            "Salz",
            "salt",
            "Pfeffer",
            "Salz und Pfeffer",
            "salt and pepper",
            "schwarzer Pfeffer",
            "black pepper",
            "Meersalz",
            "Wasser",
            "kaltes Wasser",
            "Wasser zum Kochen",
            "Pfeffer aus der Mühle",
        ] {
            assert!(is_staple(name), "{name}");
        }
        for name in [
            "",
            "Mehl",
            "Salzgurken",
            "Pfefferminztee",
            "Wassermelone",
            "Salz und Mehl",
        ] {
            assert!(!is_staple(name), "{name}");
        }
    }
}
