//! The times a step names: "15 Minuten", "10-12 min", "1 Stunde 30 Minuten".

/// A time in the text of a step, where a timer can be started from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timer {
    /// Where the time starts and ends in the text, counted in UTF-16 code
    /// units, which is how Kotlin and Swift count.
    pub start_utf16: u32,
    pub end_utf16: u32,
    pub seconds: u32,
    /// The longer end of `10-12 min`.
    pub seconds_to: Option<u32>,
}

/// The longest time a step can name: a week.
const MOST: f64 = 7.0 * 86_400.0;

/// Finds every time in `text`, in German and English. A number with no
/// unit (`über Nacht`, `over night`) is no time.
pub fn read_timers(text: &str) -> Vec<Timer> {
    let chars: Vec<char> = text.chars().collect();
    let mut at16 = Vec::with_capacity(chars.len() + 1);
    let mut sum = 0usize;
    for c in &chars {
        at16.push(sum);
        sum += c.len_utf16();
    }
    at16.push(sum);

    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit() || vulgar(chars[i]).is_some();
        let after_word = i > 0 && chars[i - 1].is_alphanumeric();
        if !starts || after_word {
            i += 1;
            continue;
        }
        match timer_at(&chars, i) {
            Some((seconds, seconds_to, end)) => {
                found.push(Timer {
                    start_utf16: at16[i] as u32,
                    end_utf16: at16[end] as u32,
                    seconds,
                    seconds_to,
                });
                i = end;
            }
            None => {
                // Past the whole number, so `10-12` is not read from `12`.
                i += 1;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == ',') {
                    i += 1;
                }
            }
        }
    }
    found
}

fn vulgar(c: char) -> Option<f64> {
    Some(match c {
        '½' => 0.5,
        '⅓' => 1.0 / 3.0,
        '⅔' => 2.0 / 3.0,
        '¼' => 0.25,
        '¾' => 0.75,
        _ => return None,
    })
}

/// A number at `i`: `12`, `1,5`, `1½`, `½`, `1/2`; and where it ends.
fn number(chars: &[char], mut i: usize) -> Option<(f64, usize)> {
    let digits = |from: usize| {
        let mut end = from;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        end
    };
    let mut value = 0.0;
    let mut seen = false;
    let end = digits(i);
    if end > i {
        let mut text: String = chars[i..end].iter().collect();
        i = end;
        seen = true;
        if i + 1 < chars.len() && matches!(chars[i], ',' | '.') && chars[i + 1].is_ascii_digit() {
            let end = digits(i + 1);
            text.push('.');
            text.extend(&chars[i + 1..end]);
            i = end;
        } else if i + 1 < chars.len() && chars[i] == '/' && chars[i + 1].is_ascii_digit() {
            let end = digits(i + 1);
            let den: f64 = chars[i + 1..end].iter().collect::<String>().parse().ok()?;
            let num: f64 = text.parse().ok()?;
            return (den > 0.0).then_some((num / den, end));
        }
        value = text.parse().ok()?;
    }
    if let Some(part) = chars.get(i).copied().and_then(vulgar) {
        value += part;
        i += 1;
        seen = true;
    }
    seen.then_some((value, i))
}

fn skip_spaces(chars: &[char], mut i: usize) -> usize {
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    i
}

/// The word at `i` (letters, and the dot that ends an abbreviation).
fn word(chars: &[char], i: usize) -> (String, usize) {
    let mut end = i;
    while end < chars.len() && chars[end].is_alphabetic() {
        end += 1;
    }
    let text: String = chars[i..end].iter().collect::<String>().to_lowercase();
    if end > i && chars.get(end) == Some(&'.') {
        end += 1;
    }
    (text, end)
}

/// Seconds in a unit, and its rank (a larger unit has a larger rank).
fn unit_seconds(word: &str) -> Option<(f64, u8)> {
    Some(match word {
        "sek" | "sekunde" | "sekunden" | "sec" | "secs" | "second" | "seconds" => (1.0, 0),
        "min" | "minute" | "minuten" | "minutes" | "mins" => (60.0, 1),
        "std" | "stunde" | "stunden" | "h" | "hr" | "hrs" | "hour" | "hours" => (3600.0, 2),
        _ => return None,
    })
}

/// A time starting with the number at `i`: its seconds, the end of a range
/// and where it ends.
fn timer_at(chars: &[char], i: usize) -> Option<(u32, Option<u32>, usize)> {
    let (from, mut j) = number(chars, i)?;
    let mut to = None;
    let k = skip_spaces(chars, j);
    if matches!(chars.get(k), Some('-' | '–' | '—')) {
        let k = skip_spaces(chars, k + 1);
        if let Some((end, after)) = number(chars, k) {
            to = Some(end);
            j = after;
        }
    } else {
        let (joiner, after) = word(chars, k);
        if matches!(joiner.as_str(), "bis" | "to") {
            let k = skip_spaces(chars, after);
            if let Some((end, after)) = number(chars, k) {
                to = Some(end);
                j = after;
            }
        }
    }
    let (name, mut end) = word(chars, skip_spaces(chars, j));
    let (mult, mut rank) = unit_seconds(&name)?;
    let mut seconds = from * mult;
    let mut seconds_to = to.map(|to| to * mult);
    // "1 Stunde 30 Minuten": a smaller unit adds to the larger.
    for _ in 0..2 {
        let mut k = skip_spaces(chars, end);
        let (joiner, after) = word(chars, k);
        if matches!(joiner.as_str(), "und" | "and") {
            k = skip_spaces(chars, after);
        }
        let Some((more, after)) = number(chars, k) else {
            break;
        };
        let (name, after) = word(chars, skip_spaces(chars, after));
        match unit_seconds(&name) {
            Some((mult, next)) if next < rank => {
                seconds += more * mult;
                if let Some(to) = seconds_to.as_mut() {
                    *to += more * mult;
                }
                rank = next;
                end = after;
            }
            _ => break,
        }
    }
    let seconds = seconds.round();
    if !(1.0..=MOST).contains(&seconds) {
        return None;
    }
    let seconds_to = seconds_to
        .map(f64::round)
        .filter(|to| *to > seconds && *to <= MOST);
    Some((seconds as u32, seconds_to.map(|to| to as u32), end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(text: &str) -> Vec<(u32, Option<u32>, String)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        read_timers(text)
            .into_iter()
            .map(|t| {
                let shown =
                    String::from_utf16(&units[t.start_utf16 as usize..t.end_utf16 as usize])
                        .unwrap();
                (t.seconds, t.seconds_to, shown)
            })
            .collect()
    }

    #[test]
    fn german_and_english_times_are_found_where_they_stand() {
        assert_eq!(
            times("Etwa 15 Minuten köcheln."),
            [(900, None, "15 Minuten".into())]
        );
        assert_eq!(
            times("Bake 10-12 min."),
            [(600, Some(720), "10-12 min.".into())]
        );
        assert_eq!(
            times("1 Stunde 30 Minuten backen"),
            [(5400, None, "1 Stunde 30 Minuten".into())]
        );
        assert_eq!(times("1½ Std. ruhen"), [(5400, None, "1½ Std.".into())]);
        assert_eq!(times("Cook for 2 hours"), [(7200, None, "2 hours".into())]);
        assert_eq!(
            times("20 bis 25 Minuten"),
            [(1200, Some(1500), "20 bis 25 Minuten".into())]
        );
        assert_eq!(
            times("30 Sekunden anbraten"),
            [(30, None, "30 Sekunden".into())]
        );
        assert_eq!(
            times("1 hour and 15 minutes"),
            [(4500, None, "1 hour and 15 minutes".into())]
        );
        assert_eq!(times("0,5 Std."), [(1800, None, "0,5 Std.".into())]);
    }

    #[test]
    fn several_times_in_one_step_and_text_with_wide_characters() {
        let found = times("🎂 5 Min. rühren, dann 40 Min. backen");
        assert_eq!(
            found,
            [(300, None, "5 Min.".into()), (2400, None, "40 Min.".into())]
        );
        let start = read_timers("🎂 5 Min.")[0].start_utf16;
        assert_eq!(start, 3);
    }

    #[test]
    fn what_is_no_time_is_not_found() {
        for text in [
            "over night ziehen lassen",
            "über Nacht",
            "bei 180 °C backen",
            "200 g Mehl",
            "3 Minutenplatten",
            "E10 min",
            "0 Minuten",
            "",
        ] {
            assert_eq!(times(text), [], "{text}");
        }
    }
}
