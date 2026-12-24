//! Finding the one thing a person named.

use crate::error::Fail;

/// The one of `items` that `query` names: its id, else its name whatever
/// the case, else an id's first characters (six at least, as the lists show
/// them). Several matches at the same step, or none, is a usage error that
/// lists the candidates.
pub fn pick<'a, T>(
    what: &str,
    items: &'a [T],
    query: &str,
    id: impl Fn(&T) -> &str,
    name: impl Fn(&T) -> &str,
) -> Result<&'a T, Fail> {
    let query = query.trim();
    let wanted = query.to_lowercase();
    for step in 0..3 {
        let fits = |item: &T| match step {
            0 => id(item) == query,
            1 => name(item).to_lowercase() == wanted,
            _ => query.len() >= 6 && id(item).starts_with(query),
        };
        let found: Vec<&T> = items.iter().filter(|item| fits(item)).collect();
        match found.as_slice() {
            [] => {}
            [one] => return Ok(one),
            many => {
                let mut message = format!("{} {what}s match {query:?}:", many.len());
                for item in many {
                    let id = id(item);
                    message.push_str(&format!("\n  {}  {}", &id[..id.len().min(8)], name(item)));
                }
                message.push_str("\nuse an id (or its first characters) instead");
                return Err(Fail::usage(message));
            }
        }
    }
    Err(Fail::usage(format!("no {what} is named {query:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: [(&str, &str); 4] = [
        ("aaaaaaaa11", "Müll"),
        ("bbbbbbbb22", "Milch"),
        ("bbbbbbbb33", "milch"),
        ("cccccccc44", "Bad"),
    ];

    fn pick_one(query: &str) -> Result<&'static str, Fail> {
        pick("task", &ITEMS, query, |i| i.0, |i| i.1).map(|i| i.0)
    }

    #[test]
    fn names_match_whatever_the_case() {
        assert_eq!(pick_one("müLL").unwrap(), "aaaaaaaa11");
        assert_eq!(pick_one(" bad ").unwrap(), "cccccccc44");
    }

    #[test]
    fn ids_and_their_beginnings_match() {
        assert_eq!(pick_one("bbbbbbbb33").unwrap(), "bbbbbbbb33");
        assert_eq!(pick_one("aaaaaaaa").unwrap(), "aaaaaaaa11");
        assert_eq!(pick_one("aaa").unwrap_err().code(), 2, "too short");
    }

    #[test]
    fn two_matches_are_listed_and_refused() {
        let error = pick_one("Milch").unwrap_err();
        assert_eq!(error.code(), 2);
        assert!(error.message().contains("bbbbbbbb  Milch"));
        assert!(error.message().contains("bbbbbbbb  milch"));
        assert_eq!(pick_one("Brot").unwrap_err().code(), 2);
    }
}
