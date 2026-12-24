//! Numbers as people type them into a field.

/// Reads a number from a field, or `None` when it is none. `comma` says that
/// the reader's language writes `1.234,5` and not `1,234.5`.
///
/// The app itself shows `12.345` for twelve thousand in German, so whoever
/// types the next meter reading the same way must not get twelve. The other
/// mark is therefore grouping where it stands like one (`12.360`), and a
/// decimal mark everywhere else (`36.5`, `0.500`, `1234.567`), since many
/// number pads only have the one key.
#[must_use]
pub fn read_typed(text: &str, comma: bool) -> Option<f64> {
    let text: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '’'))
        .collect();
    let (mark, other) = if comma { (',', '.') } else { ('.', ',') };
    let (whole, part) = match (text.rfind(mark), text.rfind(other)) {
        // Both: the later one is the decimal mark, whatever the language.
        (Some(a), Some(b)) => {
            let (at, group) = if a > b { (a, other) } else { (b, mark) };
            (ungroup(&text[..at], group)?, &text[at + 1..])
        }
        (Some(at), None) => match text[..at].contains(mark) {
            true => (ungroup(&text, mark)?, ""),
            false => (text[..at].to_owned(), &text[at + 1..]),
        },
        (None, Some(at)) => match ungroup(&text, other) {
            Some(whole) => (whole, ""),
            None if text[..at].contains(other) => return None,
            None => (text[..at].to_owned(), &text[at + 1..]),
        },
        (None, None) => (text.clone(), ""),
    };
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !digits(&whole) || !digits(part) || (whole.is_empty() && part.is_empty()) {
        return None;
    }
    // Rust reads neither "" nor ".": give both sides a digit.
    format!("0{whole}.{part}0").parse().ok()
}

/// `12.345.678` without its marks, if they stand where grouping puts them.
fn ungroup(text: &str, mark: char) -> Option<String> {
    let mut groups = text.split(mark);
    let first = groups.next()?;
    let fits = (1..=3).contains(&first.len())
        && !first.starts_with('0')
        && groups.all(|g| g.len() == 3)
        && text.chars().all(|c| c.is_ascii_digit() || c == mark);
    fits.then(|| text.replace(mark, ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_read_the_way_the_app_writes_it() {
        for (text, comma, value) in [
            ("1,5", true, 1.5),
            ("1.5", true, 1.5),
            ("12.360", true, 12_360.0),
            ("1.234,5", true, 1234.5),
            ("1.234.567", true, 1_234_567.0),
            ("0.500", true, 0.5),
            ("1234.567", true, 1234.567),
            ("36.5", true, 36.5),
            ("1,500", true, 1.5),
            ("1,500", false, 1500.0),
            ("1.500", false, 1.5),
            ("1,5", false, 1.5),
            ("1,234.5", false, 1234.5),
            ("1,234.5", true, 1234.5),
            (" 12 345 ", true, 12_345.0),
            ("1’200", false, 1200.0),
            (",5", true, 0.5),
            ("5,", true, 5.0),
            ("0", true, 0.0),
        ] {
            assert_eq!(read_typed(text, comma), Some(value), "{text} {comma}");
        }
    }

    #[test]
    fn what_is_no_number_is_refused() {
        for text in [
            "", " ", ",", ".", "-1", "1e5", "NaN", "inf", "1f", "1.2.3", "1,2,3", "1,2.3,4",
            "zwei", "1.23.456",
        ] {
            assert_eq!(read_typed(text, true), None, "{text}");
            assert_eq!(read_typed(text, false), None, "{text}");
        }
    }
}
