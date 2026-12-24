//! Calendar entries as an `.ics` file (RFC 5545).
//!
//! The caller expands repeating things into single entries, one UID per
//! occurrence, so the file has no `RRULE` and no `VTIMEZONE`: all-day entries
//! are dates, timed ones are UTC.

use std::fmt::Write as _;

use crate::day::Day;

/// A named calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub name: String,
    pub entries: Vec<Entry>,
}

/// One thing on the calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Stable and unique per occurrence; calendar apps match updates by it.
    pub uid: String,
    /// When the entry was last changed, UTC milliseconds.
    pub stamp_millis: i64,
    pub summary: String,
    /// Left out when empty.
    pub description: String,
    /// Left out when empty.
    pub location: String,
    pub when: When,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Whole days, the last one included. Shows no busy time.
    AllDay { first: Day, last_inclusive: Day },
    /// An interval of UTC milliseconds, the end excluded. An end before the
    /// start is written as the start.
    Timed { start_ms: i64, end_ms: i64 },
}

const MS_PER_DAY: i64 = 86_400_000;

impl Feed {
    /// The file: CRLF lines, none longer than 75 octets, asking clients to
    /// look again every hour.
    pub fn render(&self) -> String {
        let mut out = String::new();
        line(&mut out, "BEGIN:VCALENDAR");
        line(&mut out, "VERSION:2.0");
        line(&mut out, "PRODID:-//lafamilia//model//EN");
        line(&mut out, "CALSCALE:GREGORIAN");
        line(&mut out, "METHOD:PUBLISH");
        line(&mut out, &format!("X-WR-CALNAME:{}", escape(&self.name)));
        line(&mut out, "REFRESH-INTERVAL;VALUE=DURATION:PT1H");
        line(&mut out, "X-PUBLISHED-TTL:PT1H");
        for entry in &self.entries {
            entry.render(&mut out);
        }
        line(&mut out, "END:VCALENDAR");
        out
    }
}

impl Entry {
    fn render(&self, out: &mut String) {
        line(out, "BEGIN:VEVENT");
        line(out, &format!("UID:{}", escape(&self.uid)));
        line(out, &format!("DTSTAMP:{}", utc(self.stamp_millis)));
        match self.when {
            When::AllDay {
                first,
                last_inclusive,
            } => {
                let end = last_inclusive
                    .max(first)
                    .plus_days(1)
                    .unwrap_or(last_inclusive);
                line(out, &format!("DTSTART;VALUE=DATE:{}", date(first)));
                line(out, &format!("DTEND;VALUE=DATE:{}", date(end)));
                line(out, "TRANSP:TRANSPARENT");
            }
            When::Timed { start_ms, end_ms } => {
                line(out, &format!("DTSTART:{}", utc(start_ms)));
                line(out, &format!("DTEND:{}", utc(end_ms.max(start_ms))));
            }
        }
        line(out, &format!("SUMMARY:{}", escape(&self.summary)));
        if !self.description.is_empty() {
            line(out, &format!("DESCRIPTION:{}", escape(&self.description)));
        }
        if !self.location.is_empty() {
            line(out, &format!("LOCATION:{}", escape(&self.location)));
        }
        if let Some(url) = &self.url {
            let url: String = url.chars().filter(|c| !c.is_control()).collect();
            line(out, &format!("URL:{url}"));
        }
        line(out, "END:VEVENT");
    }
}

fn date(day: Day) -> String {
    format!("{:04}{:02}{:02}", day.year(), day.month(), day.day())
}

/// `YYYYMMDDTHHMMSSZ`; a moment outside years 1 to 9999 is the epoch.
fn utc(millis: i64) -> String {
    let day = Day::from_epoch_days(millis.div_euclid(MS_PER_DAY)).unwrap_or(Day::MIN);
    let seconds = millis.rem_euclid(MS_PER_DAY) / 1000;
    format!(
        "{}T{:02}{:02}{:02}Z",
        date(day),
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// TEXT escaping: backslash, semicolon, comma and line breaks. Other control
/// characters cannot be written in a file and are dropped.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str("\\n");
            }
            '\n' => out.push_str("\\n"),
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

/// Writes `text` as a content line: at most 75 octets a line, continued on
/// the next line after one space, and never inside a UTF-8 character.
fn line(out: &mut String, text: &str) {
    let mut octets = 0;
    let mut limit = 75;
    for c in text.chars() {
        if octets + c.len_utf8() > limit {
            out.push_str("\r\n ");
            octets = 0;
            limit = 74;
        }
        out.push(c);
        octets += c.len_utf8();
    }
    let _ = write!(out, "\r\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Day {
        s.parse().unwrap()
    }

    fn entry(summary: &str, when: When) -> Entry {
        Entry {
            uid: "a@b".into(),
            stamp_millis: 1_700_000_000_000,
            summary: summary.into(),
            description: String::new(),
            location: String::new(),
            when,
            url: None,
        }
    }

    fn feed(entries: Vec<Entry>) -> String {
        Feed {
            name: "Familie".into(),
            entries,
        }
        .render()
    }

    #[test]
    fn the_file_has_its_header_and_crlf_lines() {
        let text = feed(vec![]);
        assert!(text.starts_with("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:"));
        assert!(text.contains("\r\nX-WR-CALNAME:Familie\r\n"));
        assert!(text.contains("\r\nREFRESH-INTERVAL;VALUE=DURATION:PT1H\r\n"));
        assert!(text.contains("\r\nX-PUBLISHED-TTL:PT1H\r\n"));
        assert!(text.ends_with("END:VCALENDAR\r\n"));
        assert!(!text.replace("\r\n", "").contains(['\r', '\n']));
    }

    #[test]
    fn an_all_day_entry_is_a_date_with_an_exclusive_end_and_free_time() {
        let text = feed(vec![entry(
            "Ferien",
            When::AllDay {
                first: d("2024-12-30"),
                last_inclusive: d("2025-01-02"),
            },
        )]);
        assert!(text.contains("DTSTART;VALUE=DATE:20241230\r\n"));
        assert!(text.contains("DTEND;VALUE=DATE:20250103\r\n"));
        assert!(text.contains("TRANSP:TRANSPARENT\r\n"));
        assert!(text.contains("DTSTAMP:20231114T221320Z\r\n"));
    }

    #[test]
    fn a_one_day_entry_ends_the_next_day() {
        let text = feed(vec![entry(
            "x",
            When::AllDay {
                first: d("2024-02-28"),
                last_inclusive: d("2024-02-28"),
            },
        )]);
        assert!(text.contains("DTEND;VALUE=DATE:20240229\r\n"));
    }

    #[test]
    fn a_timed_entry_is_utc() {
        let text = feed(vec![entry(
            "Zahnarzt",
            When::Timed {
                start_ms: 1_714_550_400_000,
                end_ms: 1_714_554_000_000,
            },
        )]);
        assert!(text.contains("DTSTART:20240501T080000Z\r\n"));
        assert!(text.contains("DTEND:20240501T090000Z\r\n"));
        assert!(!text.contains("TRANSP"));
    }

    #[test]
    fn text_is_escaped() {
        let mut e = entry(
            "a, b; c\\d",
            When::Timed {
                start_ms: 0,
                end_ms: 0,
            },
        );
        e.description = "line one\r\nline two\nthree".into();
        e.location = "Weimar, Markt 1".into();
        let text = feed(vec![e]);
        assert!(text.contains("SUMMARY:a\\, b\\; c\\\\d\r\n"));
        assert!(text.contains("DESCRIPTION:line one\\nline two\\nthree\r\n"));
        assert!(text.contains("LOCATION:Weimar\\, Markt 1\r\n"));
    }

    #[test]
    fn empty_description_and_location_are_left_out() {
        let text = feed(vec![entry(
            "x",
            When::Timed {
                start_ms: 0,
                end_ms: 0,
            },
        )]);
        assert!(
            !text.contains("DESCRIPTION") && !text.contains("LOCATION") && !text.contains("URL")
        );
    }

    #[test]
    fn a_url_is_written_when_there_is_one() {
        let mut e = entry(
            "x",
            When::Timed {
                start_ms: 0,
                end_ms: 0,
            },
        );
        e.url = Some("https://example.org/a,b".into());
        assert!(feed(vec![e]).contains("URL:https://example.org/a,b\r\n"));
    }

    #[test]
    fn long_lines_fold_at_75_octets_and_keep_umlauts_and_emoji_whole() {
        for filler in ["ä", "ß", "€", "🎂", "a"] {
            let mut e = entry(
                &filler.repeat(200),
                When::Timed {
                    start_ms: 0,
                    end_ms: 0,
                },
            );
            e.description = format!("Geburtstag 🎂 für Müller {}", filler.repeat(90));
            let text = feed(vec![e.clone()]);
            for l in text.split("\r\n") {
                assert!(l.len() <= 75, "{} octets: {l}", l.len());
            }
            // Unfolding gives the content back, whole characters only.
            let unfolded = text.replace("\r\n ", "");
            assert!(unfolded.contains(&format!("SUMMARY:{}\r\n", e.summary)));
            assert!(unfolded.contains(&format!("DESCRIPTION:{}\r\n", escape(&e.description))));
        }
    }

    #[test]
    fn a_line_of_exactly_75_octets_is_not_folded() {
        let mut out = String::new();
        line(&mut out, &format!("X:{}", "a".repeat(73)));
        assert_eq!(out.matches("\r\n").count(), 1);
        let mut out = String::new();
        line(&mut out, &format!("X:{}", "a".repeat(74)));
        assert_eq!(out.matches("\r\n").count(), 2);
    }
}
