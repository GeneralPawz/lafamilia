//! Calendars of somebody else, read from an `.ics` file (RFC 5545).
//!
//! The files that come from town halls, schools, clubs, Google and Outlook
//! are not tidy, so the reader is lenient where that loses nothing: lines
//! end in CRLF or LF and are folded, a byte order mark may open the file,
//! parameters may be quoted, unknown properties are ignored, and one
//! `VEVENT` that cannot be understood is skipped, not the file. It is
//! strict where a guess would put a wrong entry on the family's calendar: a
//! file that is no calendar, or is too large, is an error, and a repeat rule
//! it does not understand shows the first occurrence only (and is counted in
//! [`OutsideCalendar::simplified`]).
//!
//! Times are kept as the file gives them: UTC, in a named zone (the usual
//! Windows names are mapped to IANA names; one that is not known counts as
//! floating) or floating. Floating times are in the zone of whoever looks,
//! which is only known when the occurrences are asked for, so a parsed
//! calendar is the same for every viewer and can be kept.
//!
//! Expanding repeats is bounded: occurrences between two days, at most
//! [`MAX_OCCURRENCES`] per event and a fixed number of steps for the whole
//! calendar, so that a hostile file ends instead of looping.

use std::collections::{HashMap, HashSet};

use jiff::tz::TimeZone;

use crate::calendar::{known_zone, last_day, local_ms};
use crate::day::{Day, Time};
use crate::event::{MAX_EVENT_DAYS, Occurrence, Shown, civil, from_civil, show, zone};
use crate::ics_rule::{Rule, Window};

/// The most bytes of a file that are read.
pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
/// The most `VEVENT`s a file may hold.
pub const MAX_EVENTS: usize = 5000;
/// The most occurrences one event shows in one question.
pub const MAX_OCCURRENCES: usize = 2000;
/// The steps one question may take over the whole calendar.
const MAX_STEPS: u32 = 400_000;
/// The most occurrences one question returns, over the whole calendar.
const MAX_LISTED: usize = 20_000;

/// Why a file is not read at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum OutsideError {
    #[error("the file is larger than 4 MB")]
    TooLarge,
    #[error("this is not a calendar file")]
    NotACalendar,
    #[error("the calendar has more than {MAX_EVENTS} events")]
    TooManyEvents,
}

/// A calendar of somebody else, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideCalendar {
    /// `X-WR-CALNAME`, or empty.
    pub name: String,
    pub events: Vec<OutsideEvent>,
    /// How many `VEVENT`s were left out because they could not be
    /// understood.
    pub skipped: u32,
    /// How many events repeat by a rule that is not understood, and so show
    /// their first occurrence only.
    pub simplified: u32,
}

/// One event of the file, with its repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideEvent {
    /// The file's `UID`; with the series day it identifies an occurrence.
    pub uid: String,
    pub title: String,
    pub place: String,
    start: Stamp,
    length: Length,
    rule: Option<Rule>,
    /// The rule was there but not understood.
    simplified: bool,
    rdates: Vec<Stamp>,
    exdates: Vec<Stamp>,
    /// Occurrences that were moved or changed (`RECURRENCE-ID`); `None`
    /// shape: taken out.
    overrides: Vec<Override>,
}

/// One occurrence as a viewer sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutsideOccurrence {
    pub uid: String,
    pub title: String,
    pub place: String,
    pub repeats: bool,
    /// The times in the viewer's zone. `day` is the series day.
    pub shown: Shown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Override {
    id: Stamp,
    shape: Option<Shape>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shape {
    start: Stamp,
    length: Length,
    title: String,
    place: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Length {
    /// An all-day event: how many days.
    Days(i64),
    /// A timed one: minutes, wall clock to wall clock.
    Minutes(i64),
}

/// Where a time of the file is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Zone {
    Utc,
    /// No zone, or one that is not known: the viewer's.
    Floating,
    Named(String),
}

impl Zone {
    fn tz(&self, viewer: &TimeZone) -> TimeZone {
        match self {
            Self::Utc => TimeZone::UTC,
            Self::Floating => viewer.clone(),
            Self::Named(name) => zone(name),
        }
    }
}

/// A date, or a date and a minute, as the file wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stamp {
    day: Day,
    time: Option<Time>,
    zone: Zone,
}

impl Stamp {
    /// The same moment on the wall clock of `own`. A date stays the date.
    fn civil_in(&self, own: &TimeZone, viewer: &TimeZone) -> Option<(Day, Option<Time>)> {
        let Some(time) = self.time else {
            return Some((self.day, None));
        };
        let at = self
            .zone
            .tz(viewer)
            .to_zoned_datetime(civil(self.day, time)?)
            .ok()?;
        let (day, time) = from_civil(at.with_time_zone(own.clone()).datetime())?;
        Some((day, Some(time)))
    }

    /// The moment in milliseconds; floating counts as UTC.
    fn millis(&self) -> Option<i64> {
        let time = self.time.unwrap_or(Time::new(0, 0).ok()?);
        match &self.zone {
            Zone::Utc | Zone::Floating => local_ms(self.day, time, "UTC"),
            Zone::Named(name) => local_ms(self.day, time, name),
        }
    }
}

// ----- Lines

struct Prop {
    name: String,
    params: Vec<(String, String)>,
    value: String,
}

impl Prop {
    fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// Lines with the folds taken out: a line that starts with a space or a tab
/// continues the one before.
fn unfold(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        match (raw.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(raw.to_owned()),
        }
    }
    lines
}

fn parse_line(line: &str) -> Option<Prop> {
    // The name and the parameters end at the first colon outside quotes.
    let mut quoted = false;
    let mut colon = None;
    for (at, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => {
                colon = Some(at);
                break;
            }
            _ => {}
        }
    }
    let colon = colon?;
    let (head, value) = (&line[..colon], &line[colon + 1..]);
    let mut parts = Vec::new();
    let (mut from, mut quoted) = (0, false);
    for (at, c) in head.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&head[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    parts.push(&head[from..]);
    let name = parts[0].trim().to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let params = parts[1..]
        .iter()
        .filter_map(|part| {
            let (key, value) = part.split_once('=')?;
            Some((
                key.trim().to_ascii_uppercase(),
                value.trim().trim_matches('"').to_owned(),
            ))
        })
        .collect();
    Some(Prop {
        name,
        params,
        value: value.to_owned(),
    })
}

/// A text value: `\n`, `\,`, `\;` and `\\` unescaped, line breaks as
/// spaces, trimmed.
fn text_of(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push(' '),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ----- Times

/// The IANA name a `TZID` stands for: IANA names, those with a prefix such
/// as `/mozilla.org/20050126_1/Europe/Berlin`, and the Windows names.
fn iana(tzid: &str) -> Option<String> {
    let tzid = tzid.trim().trim_matches('"');
    if known_zone(tzid) {
        return Some(tzid.to_owned());
    }
    if let Some((_, name)) = WINDOWS
        .iter()
        .find(|(windows, _)| windows.eq_ignore_ascii_case(tzid))
    {
        return Some((*name).to_owned());
    }
    let parts: Vec<&str> = tzid.split('/').filter(|p| !p.is_empty()).collect();
    for take in [2, 3] {
        if parts.len() > take {
            let name = parts[parts.len() - take..].join("/");
            if known_zone(&name) {
                return Some(name);
            }
        }
    }
    None
}

/// The zones Windows calls by other names, as Outlook writes them.
const WINDOWS: &[(&str, &str)] = &[
    ("W. Europe Standard Time", "Europe/Berlin"),
    ("Central Europe Standard Time", "Europe/Budapest"),
    ("Central European Standard Time", "Europe/Warsaw"),
    ("Romance Standard Time", "Europe/Paris"),
    ("GMT Standard Time", "Europe/London"),
    ("Greenwich Standard Time", "Atlantic/Reykjavik"),
    ("E. Europe Standard Time", "Europe/Chisinau"),
    ("FLE Standard Time", "Europe/Kiev"),
    ("GTB Standard Time", "Europe/Bucharest"),
    ("Turkey Standard Time", "Europe/Istanbul"),
    ("Russian Standard Time", "Europe/Moscow"),
    ("Eastern Standard Time", "America/New_York"),
    ("Central Standard Time", "America/Chicago"),
    ("Mountain Standard Time", "America/Denver"),
    ("Pacific Standard Time", "America/Los_Angeles"),
    ("US Mountain Standard Time", "America/Phoenix"),
    ("Alaskan Standard Time", "America/Anchorage"),
    ("Hawaiian Standard Time", "Pacific/Honolulu"),
    ("Atlantic Standard Time", "America/Halifax"),
    ("Canada Central Standard Time", "America/Regina"),
    ("Mexico Standard Time", "America/Mexico_City"),
    ("SA Pacific Standard Time", "America/Bogota"),
    ("E. South America Standard Time", "America/Sao_Paulo"),
    ("Argentina Standard Time", "America/Argentina/Buenos_Aires"),
    ("Tokyo Standard Time", "Asia/Tokyo"),
    ("China Standard Time", "Asia/Shanghai"),
    ("India Standard Time", "Asia/Kolkata"),
    ("Singapore Standard Time", "Asia/Singapore"),
    ("Korea Standard Time", "Asia/Seoul"),
    ("Arab Standard Time", "Asia/Riyadh"),
    ("Arabian Standard Time", "Asia/Dubai"),
    ("Israel Standard Time", "Asia/Jerusalem"),
    ("Egypt Standard Time", "Africa/Cairo"),
    ("South Africa Standard Time", "Africa/Johannesburg"),
    ("W. Central Africa Standard Time", "Africa/Lagos"),
    ("W. Australia Standard Time", "Australia/Perth"),
    ("AUS Eastern Standard Time", "Australia/Sydney"),
    ("New Zealand Standard Time", "Pacific/Auckland"),
    ("UTC", "UTC"),
];

fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `YYYYMMDD` or `YYYYMMDDTHHMMSS[Z]`; seconds are dropped. `tzid` is the
/// parameter of the same name.
fn stamp(value: &str, tzid: Option<&str>) -> Option<Stamp> {
    let value = value.trim();
    // A period (`start/end` or `start/duration`) counts by its start.
    let value = value.split('/').next()?;
    let day = || {
        Day::new(
            i32::try_from(digits(value.get(0..4)?)?).ok()?,
            u8::try_from(digits(value.get(4..6)?)?).ok()?,
            u8::try_from(digits(value.get(6..8)?)?).ok()?,
        )
        .ok()
    };
    if value.len() == 8 {
        return Some(Stamp {
            day: day()?,
            time: None,
            zone: Zone::Floating,
        });
    }
    let utc = value.ends_with(['Z', 'z']);
    let body = value.trim_end_matches(['Z', 'z']);
    if !(body.len() == 15 || body.len() == 13) || body.get(8..9) != Some("T") {
        return None;
    }
    let time = Time::new(
        u8::try_from(digits(body.get(9..11)?)?).ok()?,
        u8::try_from(digits(body.get(11..13)?)?).ok()?,
    )
    .ok()?;
    if body.len() == 15 {
        digits(body.get(13..15)?)?;
    }
    let zone = if utc {
        Zone::Utc
    } else {
        tzid.and_then(iana).map_or(Zone::Floating, Zone::Named)
    };
    Some(Stamp {
        day: day()?,
        time: Some(time),
        zone,
    })
}

fn stamp_of(prop: &Prop) -> Option<Stamp> {
    stamp(&prop.value, prop.param("TZID"))
}

/// The stamps of a property that may hold a list (`EXDATE`, `RDATE`). One
/// that is not understood is left out.
fn stamps_of(prop: &Prop) -> Vec<Stamp> {
    prop.value
        .split(',')
        .filter_map(|value| stamp(value, prop.param("TZID")))
        .collect()
}

/// An ISO 8601 duration such as `P1D`, `PT1H30M`, `P2W`, in minutes.
fn duration(value: &str) -> Option<i64> {
    let value = value.trim();
    let (negative, rest) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value.strip_prefix('+').unwrap_or(value)),
    };
    let mut rest = rest.strip_prefix('P')?;
    let (mut total, mut timed) = (0i64, false);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('T') {
            timed = true;
            rest = after;
            continue;
        }
        let end = rest.find(|c: char| !c.is_ascii_digit())?;
        let n: i64 = rest[..end].parse().ok()?;
        let unit = match (&rest[end..end + 1], timed) {
            ("W", false) => 7 * 1440,
            ("D", false) => 1440,
            ("H", true) => 60,
            ("M", true) => 1,
            ("S", true) => 0,
            _ => return None,
        };
        total = total.checked_add(n.checked_mul(unit)?)?;
        rest = &rest[end + 1..];
    }
    Some(if negative { -total } else { total })
}

// ----- Events

/// One `VEVENT`, as the file says it.
struct Raw {
    uid: String,
    recurrence_id: Option<Stamp>,
    start: Stamp,
    length: Length,
    title: String,
    place: String,
    rule: Option<Rule>,
    simplified: bool,
    rdates: Vec<Stamp>,
    exdates: Vec<Stamp>,
    cancelled: bool,
}

fn raw_event(props: &[Prop], number: usize) -> Option<Raw> {
    let find = |name: &str| props.iter().find(|p| p.name == name);
    let start = stamp_of(find("DTSTART")?)?;
    let length = match (start.time.is_some(), find("DTEND"), find("DURATION")) {
        (timed, Some(end), _) => {
            let end = stamp_of(end)?;
            if timed {
                let ms = start.millis()?;
                let minutes = (end.millis()? - ms).div_euclid(60_000);
                Length::Minutes(minutes.max(0))
            } else {
                Length::Days(end.day.days_since(start.day).max(1))
            }
        }
        (timed, None, Some(length)) => {
            let minutes = duration(&length.value)?.max(0);
            if timed {
                Length::Minutes(minutes)
            } else {
                Length::Days(((minutes + 1439) / 1440).max(1))
            }
        }
        (true, None, None) => Length::Minutes(0),
        (false, None, None) => Length::Days(1),
    };
    let length = match length {
        Length::Days(n) => Length::Days(n.min(MAX_EVENT_DAYS)),
        Length::Minutes(n) => Length::Minutes(n.min(MAX_EVENT_DAYS * 1440)),
    };
    let title = find("SUMMARY")
        .map(|p| text_of(&p.value))
        .unwrap_or_default();
    let place = find("LOCATION")
        .map(|p| text_of(&p.value))
        .unwrap_or_default();
    let (rule, simplified) = match find("RRULE") {
        None => (None, false),
        Some(prop) => match Rule::parse(&prop.value, |value| {
            stamp(value, find("DTSTART").and_then(|p| p.param("TZID")))
        }) {
            Some(rule) => (Some(rule), false),
            None => (None, true),
        },
    };
    let uid = find("UID")
        .map(|p| text_of(&p.value))
        .filter(|uid| !uid.is_empty())
        .unwrap_or_else(|| format!("event-{number}"));
    Some(Raw {
        uid,
        recurrence_id: find("RECURRENCE-ID").and_then(stamp_of),
        start,
        length,
        title,
        place,
        rule,
        simplified,
        rdates: props
            .iter()
            .filter(|p| p.name == "RDATE")
            .flat_map(stamps_of)
            .collect(),
        exdates: props
            .iter()
            .filter(|p| p.name == "EXDATE")
            .flat_map(stamps_of)
            .collect(),
        cancelled: find("STATUS").is_some_and(|p| p.value.trim().eq_ignore_ascii_case("CANCELLED")),
    })
}

impl OutsideEvent {
    fn from_raw(raw: Raw) -> Self {
        Self {
            uid: raw.uid,
            title: raw.title,
            place: raw.place,
            start: raw.start,
            length: raw.length,
            rule: raw.rule,
            simplified: raw.simplified,
            rdates: raw.rdates,
            exdates: raw.exdates,
            overrides: Vec::new(),
        }
    }

    /// Whether the event comes again.
    pub fn repeats(&self) -> bool {
        self.rule.is_some() || !self.rdates.is_empty()
    }
}

/// Reads a calendar file.
pub fn read_calendar(text: &str) -> Result<OutsideCalendar, OutsideError> {
    if text.len() > MAX_FILE_BYTES {
        return Err(OutsideError::TooLarge);
    }
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut calendar = false;
    let mut name = String::new();
    // Other components (`VTIMEZONE`, `VTODO`) are walked over.
    let mut other = 0usize;
    let mut inside: Option<Vec<Prop>> = None;
    let mut nested = 0usize;
    let mut raws: Vec<Raw> = Vec::new();
    let (mut seen, mut skipped) = (0usize, 0u32);
    for line in unfold(text) {
        let Some(prop) = parse_line(&line) else {
            continue;
        };
        let begin = prop.name == "BEGIN";
        let end = prop.name == "END";
        let kind = prop.value.trim().to_ascii_uppercase();
        if let Some(props) = inside.as_mut() {
            if begin {
                nested += 1;
            } else if end && nested > 0 {
                nested -= 1;
            } else if end && kind == "VEVENT" {
                seen += 1;
                if seen > MAX_EVENTS {
                    return Err(OutsideError::TooManyEvents);
                }
                match raw_event(props, seen) {
                    Some(raw) => raws.push(raw),
                    None => skipped += 1,
                }
                inside = None;
            } else if nested == 0 {
                props.push(prop);
            }
            continue;
        }
        if begin && kind == "VEVENT" && other == 0 {
            inside = Some(Vec::new());
            nested = 0;
        } else if begin && kind == "VCALENDAR" {
            calendar = true;
        } else if begin {
            other += 1;
        } else if end && kind != "VCALENDAR" {
            other = other.saturating_sub(1);
        } else if other == 0
            && name.is_empty()
            && (prop.name == "X-WR-CALNAME" || prop.name == "NAME")
        {
            name = text_of(&prop.value);
        }
    }
    if !calendar {
        return Err(OutsideError::NotACalendar);
    }
    // A `VEVENT` the file ends in the middle of.
    if inside.is_some() {
        skipped += 1;
    }

    let mut events: Vec<OutsideEvent> = Vec::new();
    let mut by_uid: HashMap<String, usize> = HashMap::new();
    let mut gone: HashSet<String> = HashSet::new();
    let mut changes = Vec::new();
    for raw in raws {
        if raw.recurrence_id.is_some() {
            changes.push(raw);
        } else if raw.cancelled {
            gone.insert(raw.uid);
        } else {
            by_uid.entry(raw.uid.clone()).or_insert(events.len());
            events.push(OutsideEvent::from_raw(raw));
        }
    }
    for raw in changes {
        match by_uid.get(&raw.uid) {
            Some(at) => {
                let shape = (!raw.cancelled).then_some(Shape {
                    start: raw.start,
                    length: raw.length,
                    title: raw.title,
                    place: raw.place,
                });
                if let Some(id) = raw.recurrence_id {
                    events[*at].overrides.push(Override { id, shape });
                }
            }
            // A change of an event the file does not have is an event.
            None if !raw.cancelled && !gone.contains(&raw.uid) => {
                events.push(OutsideEvent::from_raw(Raw {
                    recurrence_id: None,
                    ..raw
                }));
            }
            None => {}
        }
    }
    let simplified = events.iter().filter(|e| e.simplified).count() as u32;
    Ok(OutsideCalendar {
        name,
        events,
        skipped,
        simplified,
    })
}

// ----- Occurrences

/// The occurrence that starts on `day` (at `time`) with a length, on the
/// wall clock of its own zone.
fn slot(day: Day, time: Option<Time>, length: Length) -> Option<Occurrence> {
    match (time, length) {
        (Some(time), Length::Minutes(minutes)) => {
            let total = day.epoch_days() * 1440 + i64::from(time.minutes()) + minutes;
            let end = Day::from_epoch_days(total.div_euclid(1440))?;
            let of_day = total.rem_euclid(1440);
            Some(Occurrence {
                day,
                start: day,
                start_time: Some(time),
                end,
                end_time: Time::new(
                    u8::try_from(of_day / 60).ok()?,
                    u8::try_from(of_day % 60).ok()?,
                )
                .ok(),
            })
        }
        (None, Length::Days(days)) => Some(Occurrence {
            day,
            start: day,
            start_time: None,
            end: day.plus_days(days.max(1) - 1)?,
            end_time: None,
        }),
        _ => None,
    }
}

impl OutsideEvent {
    fn expand(
        &self,
        from: Day,
        to: Day,
        viewer: &TimeZone,
        steps: &mut u32,
        out: &mut Vec<OutsideOccurrence>,
    ) {
        let own = self.start.zone.tz(viewer);
        let repeats = self.repeats();
        let mut push = |series_day: Day,
                        occurrence: Option<Occurrence>,
                        tz: &TimeZone,
                        title: &str,
                        place: &str| {
            let Some(shown) = occurrence.and_then(|o| show(o, tz, viewer)) else {
                return;
            };
            if shown.start <= to && last_day(&shown) >= from {
                out.push(OutsideOccurrence {
                    uid: self.uid.clone(),
                    title: title.to_owned(),
                    place: place.to_owned(),
                    repeats,
                    shown: Shown {
                        day: series_day,
                        ..shown
                    },
                });
            }
        };

        // A series day can be a duration plus a day of zone offset away.
        let first = from.plus_days(-(MAX_EVENT_DAYS + 2)).unwrap_or(Day::MIN);
        let last = to.plus_days(2).unwrap_or(Day::MAX);
        let time = self.start.time;
        let mut days: Vec<(Day, Option<Time>)> = match &self.rule {
            Some(rule) => {
                let until = rule
                    .until
                    .as_ref()
                    .and_then(|until| until.civil_in(&own, viewer));
                let window = Window {
                    first,
                    last,
                    until,
                    time,
                    most: MAX_OCCURRENCES,
                };
                rule.days(self.start.day, &window, steps)
                    .into_iter()
                    .map(|day| (day, time))
                    .collect()
            }
            None if (first..=last).contains(&self.start.day) => vec![(self.start.day, time)],
            None => Vec::new(),
        };
        for rdate in &self.rdates {
            if let Some((day, at)) = rdate.civil_in(&own, viewer)
                && (first..=last).contains(&day)
            {
                days.push((day, if time.is_some() { at.or(time) } else { None }));
            }
        }
        days.sort_unstable();
        days.dedup();
        days.truncate(MAX_OCCURRENCES);

        let day_of = |stamp: &Stamp| stamp.civil_in(&own, viewer).map(|(day, _)| day);
        let out_of: HashSet<Day> = self.exdates.iter().filter_map(day_of).collect();
        let changed: HashSet<Day> = self
            .overrides
            .iter()
            .filter_map(|o| day_of(&o.id))
            .collect();
        for (day, at) in days {
            if !out_of.contains(&day) && !changed.contains(&day) {
                push(
                    day,
                    slot(day, at, self.length),
                    &own,
                    &self.title,
                    &self.place,
                );
            }
        }
        for change in &self.overrides {
            let Some(shape) = &change.shape else { continue };
            let Some(series_day) = day_of(&change.id) else {
                continue;
            };
            push(
                series_day,
                slot(shape.start.day, shape.start.time, shape.length),
                &shape.start.zone.tz(viewer),
                &shape.title,
                &shape.place,
            );
        }
    }
}

impl OutsideCalendar {
    /// What a viewer in `viewer` (an IANA name; unknown is UTC) sees on the
    /// days `from..=to` of their own calendar, sorted by start. What began
    /// earlier and still runs into the range is included.
    pub fn occurrences(&self, from: Day, to: Day, viewer: &str) -> Vec<OutsideOccurrence> {
        let viewer = zone(viewer);
        let mut steps = MAX_STEPS;
        let mut found = Vec::new();
        for event in &self.events {
            let before = found.len();
            event.expand(from, to, &viewer, &mut steps, &mut found);
            found.truncate((before + MAX_OCCURRENCES).min(MAX_LISTED));
            if found.len() >= MAX_LISTED {
                break;
            }
        }
        found.sort_by(|a, b| {
            (a.shown.start_ms, &a.uid, a.shown.day).cmp(&(b.shown.start_ms, &b.uid, b.shown.day))
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn d(s: &str) -> Day {
        s.parse().unwrap()
    }

    fn t(s: &str) -> Time {
        s.parse().unwrap()
    }

    fn wrap(body: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{body}END:VCALENDAR\r\n")
    }

    fn event(lines: &[&str]) -> String {
        let mut body = String::from("BEGIN:VEVENT\r\n");
        for line in lines {
            body.push_str(line);
            body.push_str("\r\n");
        }
        body.push_str("END:VEVENT\r\n");
        body
    }

    /// `start title` of what a viewer sees from `from` to `to`.
    fn seen(calendar: &OutsideCalendar, from: &str, to: &str, viewer: &str) -> Vec<String> {
        calendar
            .occurrences(d(from), d(to), viewer)
            .iter()
            .map(|o| match o.shown.start_time {
                Some(time) => format!("{} {time} {}", o.shown.start, o.title),
                None => format!("{} {}", o.shown.start, o.title),
            })
            .collect()
    }

    fn days_of(rule: &str, start: &str, from: &str, to: &str) -> Vec<String> {
        let calendar = read_calendar(&wrap(&event(&[
            "UID:r@x",
            &format!("DTSTART;VALUE=DATE:{start}"),
            &format!("RRULE:{rule}"),
            "SUMMARY:R",
        ])))
        .unwrap();
        assert_eq!(calendar.simplified, 0, "{rule} is understood");
        seen(&calendar, from, to, "UTC")
            .into_iter()
            .map(|line| line.trim_end_matches(" R").to_owned())
            .collect()
    }

    #[test]
    fn a_municipal_waste_calendar_with_crlf_folds_and_a_byte_order_mark() {
        let file = "\u{feff}BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
            PRODID:-//Abfallwirtschaft Beispielstadt//Abfuhrkalender//DE\r\n\
            X-WR-CALNAME:Abfuhrtermine\\, Beispielstadt\r\n\
            X-WR-TIMEZONE:Europe/Berlin\r\n\
            BEGIN:VEVENT\r\nUID:rest-20261229@abfall.example\r\n\
            DTSTAMP:20261101T080000Z\r\nDTSTART;VALUE=DATE:20261229\r\n\
            DTEND;VALUE=DATE:20261230\r\nSUMMARY:Restm\u{fc}ll (graue Tonne)\r\n\
            DESCRIPTION:Bitte bis 6 Uhr\\nan die Stra\u{df}e stellen.\r\n\
            X-CUSTOM:whatever\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:bio-20270112@abfall.example\r\n\
            DTSTART;VALUE=DATE:20270112\r\nDTEND;VALUE=DATE:20270113\r\n\
            SUMMARY:Biotonne (Bioabfall, ge\r\n \
            br\u{fc}hrenpflichtig)\r\n\
            LOCATION:Sammelplatz\\, Hauptstra\u{df}e\r\n\
            BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT12H\r\nEND:VALARM\r\n\
            END:VEVENT\r\nEND:VCALENDAR\r\n";
        let calendar = read_calendar(file).unwrap();
        assert_eq!(calendar.name, "Abfuhrtermine, Beispielstadt");
        assert_eq!(calendar.events.len(), 2);
        assert_eq!((calendar.skipped, calendar.simplified), (0, 0));
        let found = calendar.occurrences(d("2026-12-24"), d("2027-01-31"), "Europe/Berlin");
        let titles: Vec<&str> = found.iter().map(|o| o.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Restm\u{fc}ll (graue Tonne)",
                "Biotonne (Bioabfall, gebr\u{fc}hrenpflichtig)"
            ]
        );
        assert_eq!(found[1].place, "Sammelplatz, Hauptstra\u{df}e");
        assert!(found.iter().all(|o| o.shown.all_day && !o.repeats));
        assert_eq!(found[0].shown.start, d("2026-12-29"));
        // The same file with bare LF lines reads the same.
        let unix = file.replace("\r\n", "\n");
        assert_eq!(read_calendar(&unix).unwrap(), calendar);
    }

    #[test]
    fn school_holidays_are_date_ranges_that_show_on_every_day() {
        let file = wrap(&format!(
            "X-WR-CALNAME:Ferien Th\u{fc}ringen\r\n{}{}",
            event(&[
                "UID:ferien-winter",
                "DTSTART;VALUE=DATE:20270201",
                "DTEND;VALUE=DATE:20270213",
                "SUMMARY:Winterferien",
            ]),
            event(&[
                "UID:ferien-ostern",
                "DTSTART;VALUE=DATE:20270329",
                "DTEND;VALUE=DATE:20270403",
                "SUMMARY:Osterferien",
            ]),
        ));
        let calendar = read_calendar(&file).unwrap();
        let found = calendar.occurrences(d("2027-02-12"), d("2027-02-12"), "Europe/Berlin");
        assert_eq!(found.len(), 1);
        let shown = found[0].shown;
        assert_eq!(
            (shown.start, last_day(&shown)),
            (d("2027-02-01"), d("2027-02-12"))
        );
        assert!(shown.all_day);
        assert!(
            calendar
                .occurrences(d("2027-02-13"), d("2027-03-28"), "Europe/Berlin")
                .is_empty()
        );
        assert_eq!(
            seen(&calendar, "2027-03-01", "2027-04-30", "UTC"),
            ["2027-03-29 Osterferien"]
        );
    }

    #[test]
    fn an_outlook_export_with_a_windows_zone_name() {
        let file = wrap(&format!(
            "BEGIN:VTIMEZONE\r\nTZID:W. Europe Standard Time\r\n\
             BEGIN:STANDARD\r\nDTSTART:16011028T030000\r\nTZOFFSETFROM:+0200\r\n\
             TZOFFSETTO:+0100\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n{}{}",
            event(&[
                "UID:040000008200E00074C5B7101A82E008",
                "DTSTART;TZID=W. Europe Standard Time:20270105T090000",
                "DTEND;TZID=W. Europe Standard Time:20270105T103000",
                "SUMMARY:Elternabend",
                "LOCATION:Aula",
            ]),
            event(&[
                "UID:custom",
                "DTSTART;TZID=Customized Time Zone:20270106T090000",
                "DTEND;TZID=Customized Time Zone:20270106T100000",
                "SUMMARY:Sprechstunde",
            ]),
        ));
        let calendar = read_calendar(&file).unwrap();
        let berlin = calendar.occurrences(d("2027-01-05"), d("2027-01-06"), "Europe/Berlin");
        assert_eq!(berlin[0].shown.start_time, Some(t("09:00")));
        assert_eq!(berlin[0].shown.end_time, Some(t("10:30")));
        assert_eq!(
            berlin[0].shown.start_ms,
            local_ms(d("2027-01-05"), t("08:00"), "UTC").unwrap()
        );
        let new_york = calendar.occurrences(d("2027-01-05"), d("2027-01-06"), "America/New_York");
        assert_eq!(new_york[0].shown.start_time, Some(t("03:00")));
        // A zone that is not known means the zone of the one who looks.
        assert_eq!(berlin[1].shown.start_time, Some(t("09:00")));
        assert_eq!(new_york[1].shown.start_time, Some(t("09:00")));
    }

    #[test]
    fn a_google_export_with_a_rule_an_excluded_day_and_moved_and_cancelled_occurrences() {
        let file = wrap(&format!(
            "X-WR-CALNAME:Chor\r\n{}{}{}",
            event(&[
                "UID:chor@google.com",
                "DTSTART;TZID=Europe/Berlin:20270105T180000",
                "DTEND;TZID=Europe/Berlin:20270105T190000",
                "RRULE:FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20270121T230000Z",
                "EXDATE;TZID=Europe/Berlin:20270112T180000",
                "SUMMARY:Chorprobe",
                "STATUS:CONFIRMED",
            ]),
            event(&[
                "UID:chor@google.com",
                "RECURRENCE-ID;TZID=Europe/Berlin:20270114T180000",
                "DTSTART;TZID=Europe/Berlin:20270115T190000",
                "DTEND;TZID=Europe/Berlin:20270115T200000",
                "SUMMARY:Chorprobe (verschoben)",
            ]),
            event(&[
                "UID:chor@google.com",
                "RECURRENCE-ID;TZID=Europe/Berlin:20270119T180000",
                "DTSTART;TZID=Europe/Berlin:20270119T180000",
                "STATUS:CANCELLED",
                "SUMMARY:Chorprobe",
            ]),
        ));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!(calendar.events.len(), 1);
        assert_eq!(
            seen(&calendar, "2027-01-01", "2027-01-31", "Europe/Berlin"),
            [
                "2027-01-05 18:00 Chorprobe",
                "2027-01-07 18:00 Chorprobe",
                "2027-01-15 19:00 Chorprobe (verschoben)",
                "2027-01-21 18:00 Chorprobe",
            ]
        );
        // Asked for the moved day alone, the moved occurrence is found
        // though the day it was moved from is outside.
        assert_eq!(
            seen(&calendar, "2027-01-15", "2027-01-15", "Europe/Berlin"),
            ["2027-01-15 19:00 Chorprobe (verschoben)"]
        );
        let found = calendar.occurrences(d("2027-01-05"), d("2027-01-05"), "Europe/Berlin");
        assert!(found[0].repeats);
        assert_eq!(found[0].shown.day, d("2027-01-05"));
        // The moved one keeps the day it was moved from as its series day.
        let moved = calendar.occurrences(d("2027-01-15"), d("2027-01-15"), "UTC");
        assert_eq!(moved[0].shown.day, d("2027-01-14"));
    }

    #[test]
    fn a_repeating_time_keeps_its_wall_clock_through_summer_time() {
        let file = wrap(&event(&[
            "UID:w",
            "DTSTART;TZID=Europe/Berlin:20270320T090000",
            "DTEND;TZID=Europe/Berlin:20270320T100000",
            "RRULE:FREQ=WEEKLY;COUNT=3",
            "SUMMARY:Markt",
        ]));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!(
            seen(&calendar, "2027-03-01", "2027-04-30", "Europe/Berlin"),
            [
                "2027-03-20 09:00 Markt",
                "2027-03-27 09:00 Markt",
                "2027-04-03 09:00 Markt"
            ]
        );
        // Summer time starts on 28 March: in UTC the later ones are an hour
        // earlier.
        assert_eq!(
            seen(&calendar, "2027-03-01", "2027-04-30", "UTC"),
            [
                "2027-03-20 08:00 Markt",
                "2027-03-27 08:00 Markt",
                "2027-04-03 07:00 Markt"
            ]
        );
    }

    #[test]
    fn floating_and_utc_times() {
        let file = wrap(&format!(
            "{}{}",
            event(&[
                "UID:a",
                "DTSTART:20270105T090000",
                "DTEND:20270105T100000",
                "SUMMARY:Floating"
            ]),
            event(&[
                "UID:b",
                "DTSTART:20270105T090000Z",
                "DURATION:PT1H30M",
                "SUMMARY:Utc"
            ]),
        ));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!(
            seen(&calendar, "2027-01-05", "2027-01-05", "Asia/Tokyo"),
            ["2027-01-05 09:00 Floating", "2027-01-05 18:00 Utc"]
        );
        let utc = calendar.occurrences(d("2027-01-05"), d("2027-01-05"), "UTC");
        assert_eq!(utc[1].shown.end_time, Some(t("10:30")));
    }

    #[test]
    fn rules_by_ordinal_weekday_month_day_and_month() {
        assert_eq!(
            days_of(
                "FREQ=MONTHLY;BYDAY=2TU",
                "20270112",
                "2027-01-01",
                "2027-03-31"
            ),
            ["2027-01-12", "2027-02-09", "2027-03-09"]
        );
        assert_eq!(
            days_of(
                "FREQ=MONTHLY;BYDAY=-1FR",
                "20270129",
                "2027-01-01",
                "2027-03-31"
            ),
            ["2027-01-29", "2027-02-26", "2027-03-26"]
        );
        assert_eq!(
            days_of(
                "FREQ=MONTHLY;BYMONTHDAY=-1",
                "20270131",
                "2027-01-01",
                "2027-03-31"
            ),
            ["2027-01-31", "2027-02-28", "2027-03-31"]
        );
        // A month without a 31st has no occurrence.
        assert_eq!(
            days_of("FREQ=MONTHLY", "20270131", "2027-01-01", "2027-04-30"),
            ["2027-01-31", "2027-03-31"]
        );
        assert_eq!(
            days_of(
                "FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU",
                "20251026",
                "2026-01-01",
                "2027-12-31"
            ),
            ["2026-10-25", "2027-10-31"]
        );
        assert_eq!(
            days_of(
                "FREQ=YEARLY;INTERVAL=2",
                "20240229",
                "2024-01-01",
                "2032-12-31"
            ),
            ["2024-02-29", "2028-02-29", "2032-02-29"]
        );
        assert_eq!(
            days_of(
                "FREQ=MONTHLY;BYDAY=FR;BYMONTHDAY=13",
                "20270101",
                "2027-01-01",
                "2027-12-31"
            ),
            ["2027-08-13"]
        );
    }

    #[test]
    fn counts_intervals_and_the_start_of_the_week() {
        // Counted from the start, however late the question starts.
        assert_eq!(
            days_of("FREQ=DAILY;COUNT=3", "20270101", "2027-01-02", "2027-01-10"),
            ["2027-01-02", "2027-01-03"]
        );
        assert_eq!(
            days_of(
                "FREQ=DAILY;INTERVAL=10",
                "20270101",
                "2027-02-01",
                "2027-03-01"
            ),
            ["2027-02-10", "2027-02-20"]
        );
        // The examples of RFC 5545 for a fortnightly rule on Tuesday and
        // Sunday: the week starting on Monday or on Sunday differ.
        assert_eq!(
            days_of(
                "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO",
                "19970805",
                "1997-08-01",
                "1997-09-30"
            ),
            ["1997-08-05", "1997-08-10", "1997-08-19", "1997-08-24"]
        );
        assert_eq!(
            days_of(
                "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU",
                "19970805",
                "1997-08-01",
                "1997-09-30"
            ),
            ["1997-08-05", "1997-08-17", "1997-08-19", "1997-08-31"]
        );
    }

    #[test]
    fn a_rule_that_is_not_understood_shows_the_first_occurrence_and_is_counted() {
        let file = wrap(&format!(
            "{}{}",
            event(&[
                "UID:last-workday",
                "DTSTART;VALUE=DATE:20270129",
                "RRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
                "SUMMARY:Abrechnung",
            ]),
            event(&[
                "UID:hourly",
                "DTSTART:20270129T100000Z",
                "RRULE:FREQ=HOURLY;COUNT=5",
                "SUMMARY:Stunde",
            ]),
        ));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!(calendar.simplified, 2);
        assert_eq!(
            seen(&calendar, "2027-01-01", "2027-06-30", "UTC"),
            ["2027-01-29 Abrechnung", "2027-01-29 10:00 Stunde"]
        );
    }

    #[test]
    fn extra_dates_join_the_series() {
        let file = wrap(&event(&[
            "UID:x",
            "DTSTART;VALUE=DATE:20270105",
            "RDATE;VALUE=DATE:20270201,20270301",
            "SUMMARY:Extra",
        ]));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!(
            seen(&calendar, "2027-01-01", "2027-12-31", "UTC"),
            ["2027-01-05 Extra", "2027-02-01 Extra", "2027-03-01 Extra"]
        );
    }

    #[test]
    fn one_broken_event_is_skipped_not_the_file() {
        let file = wrap(&format!(
            "{}{}{}",
            event(&["UID:a", "DTSTART;VALUE=DATE:20270105", "SUMMARY:Gut"]),
            event(&["UID:b", "DTSTART;VALUE=DATE:20271305", "SUMMARY:Kaputt"]),
            event(&["UID:c", "SUMMARY:Ohne Start"]),
        ));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!((calendar.events.len(), calendar.skipped), (1, 2));
        // A cancelled event is not on the calendar, and not skipped.
        let file = wrap(&event(&[
            "UID:a",
            "DTSTART;VALUE=DATE:20270105",
            "STATUS:CANCELLED",
            "SUMMARY:Abgesagt",
        ]));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!((calendar.events.len(), calendar.skipped), (0, 0));
    }

    #[test]
    fn what_is_no_calendar_or_too_large_is_refused() {
        assert_eq!(
            read_calendar("<html><body>Not found</body></html>"),
            Err(OutsideError::NotACalendar)
        );
        assert_eq!(read_calendar(""), Err(OutsideError::NotACalendar));
        let huge = format!(
            "BEGIN:VCALENDAR\n{}",
            "X-PAD:aaaaaaaaaaaaaaaa\n".repeat(200_000)
        );
        assert_eq!(read_calendar(&huge), Err(OutsideError::TooLarge));
        let many: String = (0..=MAX_EVENTS)
            .map(|n| event(&[&format!("UID:{n}"), "DTSTART;VALUE=DATE:20270105"]))
            .collect();
        assert_eq!(
            read_calendar(&wrap(&many)),
            Err(OutsideError::TooManyEvents)
        );
        let enough: String = (0..MAX_EVENTS)
            .map(|n| event(&[&format!("UID:{n}"), "DTSTART;VALUE=DATE:20270105"]))
            .collect();
        assert_eq!(
            read_calendar(&wrap(&enough)).unwrap().events.len(),
            MAX_EVENTS
        );
    }

    #[test]
    fn parameters_may_be_quoted() {
        let file = wrap(&event(&[
            "UID:q",
            "DTSTART;TZID=\"Europe/Berlin\";X-NOTE=\"a:b;c\":20270105T090000",
            "DTEND;TZID=\"Europe/Berlin\":20270105T100000",
            "SUMMARY;LANGUAGE=de:Mit Doppelpunkt: ja",
        ]));
        let calendar = read_calendar(&file).unwrap();
        assert_eq!(
            seen(&calendar, "2027-01-05", "2027-01-05", "Europe/Berlin"),
            ["2027-01-05 09:00 Mit Doppelpunkt: ja"]
        );
    }

    #[test]
    fn hostile_rules_end() {
        // Counted from year 1, the budget runs out; nothing loops.
        let file = wrap(&event(&[
            "UID:h",
            "DTSTART;VALUE=DATE:00010101",
            "RRULE:FREQ=DAILY;COUNT=4000000000",
            "SUMMARY:H",
        ]));
        let calendar = read_calendar(&file).unwrap();
        let _ = calendar.occurrences(d("2026-01-01"), d("2026-12-31"), "UTC");
        // A rule that never matches.
        let file = wrap(&event(&[
            "UID:n",
            "DTSTART;VALUE=DATE:20270105",
            "RRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30;COUNT=5",
            "SUMMARY:N",
        ]));
        let calendar = read_calendar(&file).unwrap();
        assert!(
            calendar
                .occurrences(d("2027-01-01"), d("2040-12-31"), "UTC")
                .len()
                <= 1
        );
        // Thousands of daily events: the answer is bounded.
        let many: String = (0..MAX_EVENTS)
            .map(|n| {
                event(&[
                    &format!("UID:{n}"),
                    "DTSTART;VALUE=DATE:20200101",
                    "RRULE:FREQ=DAILY",
                ])
            })
            .collect();
        let calendar = read_calendar(&wrap(&many)).unwrap();
        let found = calendar.occurrences(d("2026-01-01"), d("2027-01-31"), "UTC");
        assert!(found.len() <= MAX_LISTED);
        let one = read_calendar(&wrap(&event(&[
            "UID:d",
            "DTSTART;VALUE=DATE:20200101",
            "RRULE:FREQ=DAILY",
        ])))
        .unwrap();
        assert_eq!(
            one.occurrences(d("2026-01-01"), d("2027-01-31"), "UTC")
                .len(),
            396
        );
    }

    const REALISTIC: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:Chor\r\n\
        BEGIN:VEVENT\r\nUID:a\r\nDTSTART;TZID=Europe/Berlin:20270105T180000\r\n\
        DTEND;TZID=Europe/Berlin:20270105T190000\r\n\
        RRULE:FREQ=WEEKLY;BYDAY=TU,TH;UNTIL=20270121T230000Z\r\n\
        EXDATE;TZID=Europe/Berlin:20270112T180000\r\nSUMMARY:Chor\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:a\r\nRECURRENCE-ID;TZID=Europe/Berlin:20270114T180000\r\n\
        DTSTART;TZID=Europe/Berlin:20270115T190000\r\nSUMMARY:Chor 2\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n";

    #[test]
    fn a_file_cut_short_at_any_point_is_read_without_panic() {
        for end in 0..=REALISTIC.len() {
            if !REALISTIC.is_char_boundary(end) {
                continue;
            }
            if let Ok(calendar) = read_calendar(&REALISTIC[..end]) {
                let _ = calendar.occurrences(d("2027-01-01"), d("2027-02-28"), "Europe/Berlin");
            }
        }
    }

    proptest! {
        #[test]
        fn any_text_is_read_without_panic(text in "\\PC{0,1500}") {
            if let Ok(calendar) = read_calendar(&text) {
                let _ = calendar.occurrences(d("2027-01-01"), d("2027-12-31"), "UTC");
            }
        }

        #[test]
        fn any_rule_ends_and_stays_in_range(
            rule in "[A-Z=;,0-9+-]{0,80}",
            freq in prop::sample::select(vec!["DAILY", "WEEKLY", "MONTHLY", "YEARLY"]),
            by in "(BYDAY=[-+0-9]{0,3}(MO|TU|FR|SU)(,[-0-9]{0,2}TH)?)?",
            interval in 0u32..40,
            count in prop::option::of(0u32..100_000),
        ) {
            let wild = format!("DTSTART;VALUE=DATE:20270105\r\nRRULE:{rule}\r\n");
            let tame = format!(
                "DTSTART;TZID=Europe/Berlin:20270105T090000\r\nRRULE:FREQ={freq};INTERVAL={interval};{by}{}\r\n",
                count.map_or(String::new(), |c| format!(";COUNT={c}"))
            );
            for lines in [wild, tame] {
                let file = wrap(&format!("BEGIN:VEVENT\r\nUID:p\r\n{lines}END:VEVENT\r\n"));
                if let Ok(calendar) = read_calendar(&file) {
                    let (from, to) = (d("2027-01-01"), d("2028-03-31"));
                    let found = calendar.occurrences(from, to, "Europe/Berlin");
                    prop_assert!(found.len() <= MAX_OCCURRENCES);
                    for o in found {
                        prop_assert!(o.shown.start <= to && last_day(&o.shown) >= from);
                    }
                }
            }
        }
    }
}
