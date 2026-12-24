//! Calendar records, read out of a space.
//!
//! The family's calendar is two kinds of record: an `event` (a series with
//! times, see [`crate::Event`]) and a `birthday`. The phones and the server
//! read them the same way, with the same lenience: a record that cannot be
//! understood (a day that is no day, an event that fails its own checks) is
//! left out, never guessed at.
//!
//! The fields of an `event`: `title`, `note`, `place`, `start_day`,
//! `start_time` (`""` = all day), `end_day`, `end_time`, `zone`, `repeat`
//! (the JSON of a [`Repeat`], or null), `until` (`""` or a day), `who`
//! (person ids; empty = everyone), `remind` (minutes before the start; for
//! an all-day event counted from 09:00 on the first day) and one field
//! `skip_YYYY-MM-DD: true` per skipped occurrence, so that two phones that
//! skip different days both count.
//!
//! The fields of a `birthday`: `name`, `born` (`YYYY-MM-DD`, or `--MM-DD`
//! when the year is unknown) and `person` (`""` or a member's id).

use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

use lafamilia_sync::Record;
use serde_json::Value;

use crate::day::{Day, DayError, Time};
use crate::event::{Event, Shown, civil, zone};
use crate::ics::{Entry, When};
use crate::repeat::Repeat;

/// The `kind` of an event record.
pub const EVENT: &str = "event";
/// The `kind` of a birthday record.
pub const BIRTHDAY: &str = "birthday";

/// The longest a reminder may come before its event, in minutes.
pub const MAX_REMIND_MINUTES: u32 = 28 * 24 * 60;
/// How many reminders one event may have.
pub const MAX_REMINDERS: usize = 8;
/// The hour at which an all-day event, and a birthday, remind from.
pub const ALL_DAY_REMIND_HOUR: u8 = 9;

const MS_PER_DAY: i64 = 86_400_000;
const SKIP: &str = "skip_";

/// The record's field that names a day skipped out of a series.
pub fn skip_field(day: Day) -> String {
    format!("{SKIP}{day}")
}

fn text<'a>(record: &'a Record, field: &str) -> Option<&'a str> {
    record.get(field)?.as_str()
}

fn kind(record: &Record) -> Option<&str> {
    text(record, "kind")
}

/// A field that holds a day, or `""`/nothing for none. A text that is not a
/// day is an error, shown as `None` in the outer option.
fn optional_day(record: &Record, field: &str) -> Option<Option<Day>> {
    match text(record, field).map(str::trim) {
        None | Some("") => Some(None),
        Some(day) => day.parse().ok().map(Some),
    }
}

fn optional_time(record: &Record, field: &str) -> Option<Option<Time>> {
    match text(record, field).map(str::trim) {
        None | Some("") => Some(None),
        Some(time) => time.parse().ok().map(Some),
    }
}

fn strings(record: &Record, field: &str) -> Vec<String> {
    record
        .get(field)
        .and_then(Value::as_array)
        .map(|list| {
            let mut list: Vec<String> = list
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect();
            list.sort();
            list.dedup();
            list
        })
        .unwrap_or_default()
}

fn millis(record: &Record) -> i64 {
    record
        .latest()
        .map_or(0, |stamp| i64::try_from(stamp.millis).unwrap_or(i64::MAX))
}

/// An event record, understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventRecord {
    pub id: String,
    pub event: Event,
    /// Person ids it concerns; empty is everyone.
    pub who: Vec<String>,
    /// Minutes before the start, sorted, without duplicates.
    pub remind: Vec<u32>,
    /// When the record was last changed, UTC milliseconds.
    pub changed_ms: i64,
}

impl EventRecord {
    /// The event of a record, or `None` when it is not an event or cannot
    /// be understood.
    pub fn read(id: &str, record: &Record) -> Option<Self> {
        if kind(record)? != EVENT {
            return None;
        }
        let start: Day = text(record, "start_day")?.trim().parse().ok()?;
        let end: Day = text(record, "end_day")?.trim().parse().ok()?;
        let repeat = match record.get("repeat") {
            None => Repeat::Never,
            Some(Value::String(json)) => Repeat::from_json(json)?,
            Some(value) => Repeat::from_value(value)?,
        };
        let skipped: BTreeSet<Day> = record
            .live()
            .filter(|(_, value)| value.as_bool() == Some(true))
            .filter_map(|(name, _)| name.strip_prefix(SKIP)?.parse().ok())
            .collect();
        let event = Event {
            title: text(record, "title")?.to_owned(),
            note: text(record, "note").unwrap_or_default().to_owned(),
            place: text(record, "place").unwrap_or_default().to_owned(),
            start,
            start_time: optional_time(record, "start_time")?,
            end,
            end_time: optional_time(record, "end_time")?,
            zone: text(record, "zone").unwrap_or_default().to_owned(),
            repeat,
            until: optional_day(record, "until")?,
            skipped,
        };
        event.check().ok()?;
        let mut remind: Vec<u32> = record
            .get("remind")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|v| u32::try_from(v.as_u64()?).ok())
                    .filter(|m| *m <= MAX_REMIND_MINUTES)
                    .collect()
            })
            .unwrap_or_default();
        remind.sort_unstable();
        remind.dedup();
        remind.truncate(MAX_REMINDERS);
        Some(Self {
            id: id.to_owned(),
            event,
            who: strings(record, "who"),
            remind,
            changed_ms: millis(record),
        })
    }

    /// Whether the event concerns `person`.
    pub fn concerns(&self, person: &str) -> bool {
        self.who.is_empty() || self.who.iter().any(|who| who == person)
    }
}

/// The last day an occurrence shows on: an end at midnight sharp belongs to
/// the day before.
pub fn last_day(shown: &Shown) -> Day {
    let midnight_end =
        shown.end_time.is_some_and(|t| t.minutes() == 0) && shown.end_ms > shown.start_ms;
    if midnight_end {
        shown.end.plus_days(-1).unwrap_or(shown.end)
    } else {
        shown.end
    }
}

/// When a day and a time of day are, in a zone (unknown is UTC), as UTC
/// milliseconds. A time the zone skips moves forward by the gap.
pub fn local_ms(day: Day, time: Time, zone_name: &str) -> Option<i64> {
    let at = zone(zone_name).to_zoned_datetime(civil(day, time)?).ok()?;
    Some(at.timestamp().as_millisecond())
}

/// Whether `name` is an IANA time zone this build knows.
pub fn known_zone(name: &str) -> bool {
    jiff::tz::TimeZone::get(name).is_ok()
}

/// The day a moment of UTC milliseconds falls on in UTC.
pub fn utc_day(millis: i64) -> Option<Day> {
    Day::from_epoch_days(millis.div_euclid(MS_PER_DAY))
}

/// The day a moment falls on in a time zone.
pub fn local_day(millis: i64, zone_name: &str) -> Option<Day> {
    let at = jiff::Timestamp::from_millisecond(millis).ok()?;
    let date = zone(zone_name).to_datetime(at).date();
    Day::new(
        i32::from(date.year()),
        u8::try_from(date.month()).ok()?,
        u8::try_from(date.day()).ok()?,
    )
    .ok()
}

/// A birth date; the year may be unknown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Born {
    pub year: Option<i32>,
    pub month: u8,
    pub day: u8,
}

impl Born {
    /// The birthday in `year`; 29 February is 28 February in a common year.
    pub fn on(&self, year: i32) -> Option<Day> {
        match Day::new(year, self.month, self.day) {
            Ok(day) => Some(day),
            Err(_) if (self.month, self.day) == (2, 29) => Day::new(year, 2, 28).ok(),
            Err(_) => None,
        }
    }

    /// The first birthday on `today` or later.
    pub fn next(&self, today: Day) -> Option<Day> {
        let first = self.year.map_or(today.year(), |y| y.max(today.year()));
        (first..=first + 1)
            .filter_map(|year| self.on(year))
            .find(|day| *day >= today)
    }

    /// The age turned on a birthday, when the year is known.
    pub fn turns(&self, on: Day) -> Option<u32> {
        u32::try_from(on.year() - self.year?).ok()
    }

    /// The birthdays from `from` to `to`, both included.
    pub fn days(&self, from: Day, to: Day) -> Vec<Day> {
        (from.year()..=to.year())
            .filter(|year| self.year.is_none_or(|born| *year >= born))
            .filter_map(|year| self.on(year))
            .filter(|day| *day >= from && *day <= to)
            .collect()
    }
}

impl fmt::Display for Born {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.year {
            Some(year) => write!(f, "{year:04}-{:02}-{:02}", self.month, self.day),
            None => write!(f, "--{:02}-{:02}", self.month, self.day),
        }
    }
}

impl FromStr for Born {
    type Err = DayError;

    /// `YYYY-MM-DD`, or `--MM-DD` for an unknown year (where 29 February
    /// is allowed).
    fn from_str(s: &str) -> Result<Self, DayError> {
        if let Some(rest) = s.strip_prefix("--") {
            // 2000 was a leap year: any day that exists in some year.
            let day: Day = format!("2000-{rest}")
                .parse()
                .map_err(|_| DayError::BadDay(s.to_owned()))?;
            return Ok(Self {
                year: None,
                month: day.month(),
                day: day.day(),
            });
        }
        let day: Day = s.parse()?;
        Ok(Self {
            year: Some(day.year()),
            month: day.month(),
            day: day.day(),
        })
    }
}

/// A birthday record, understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BirthdayRecord {
    pub id: String,
    pub name: String,
    pub born: Born,
    /// The member it is, if it is one.
    pub person: Option<String>,
    pub changed_ms: i64,
}

impl BirthdayRecord {
    pub fn read(id: &str, record: &Record) -> Option<Self> {
        if kind(record)? != BIRTHDAY {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            name: text(record, "name")?.to_owned(),
            born: text(record, "born")?.trim().parse().ok()?,
            person: text(record, "person")
                .filter(|p| !p.is_empty())
                .map(str::to_owned),
            changed_ms: millis(record),
        })
    }
}

/// A reminder that is due at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alarm {
    /// Stable per thing, occurrence and offset.
    pub key: String,
    pub at_ms: i64,
    pub id: String,
    pub birthday: bool,
    pub title: String,
    pub place: String,
    pub start_ms: i64,
    pub all_day: bool,
}

/// The reminders of an event for `person` that are due in `from_ms..to_ms`
/// (the end excluded), in no particular order.
pub fn event_alarms(
    record: &EventRecord,
    person: &str,
    from_ms: i64,
    to_ms: i64,
    viewer: &str,
) -> Vec<Alarm> {
    let Some(latest) = record.remind.last() else {
        return Vec::new();
    };
    if !record.concerns(person) {
        return Vec::new();
    }
    // A day of zone offset either way, and the longest lead.
    let first = utc_day(from_ms).and_then(|d| d.plus_days(-2));
    let last =
        utc_day(to_ms.saturating_add(i64::from(*latest) * 60_000)).and_then(|d| d.plus_days(2));
    let (Some(first), Some(last)) = (first, last) else {
        return Vec::new();
    };
    let nine = Time::new(ALL_DAY_REMIND_HOUR, 0).expect("09:00 is a time");
    let mut alarms = Vec::new();
    for shown in record.event.occurrences_in(first, last, viewer) {
        let base = if shown.all_day {
            local_ms(shown.start, nine, viewer)
        } else {
            Some(shown.start_ms)
        };
        let Some(base) = base else { continue };
        for minutes in &record.remind {
            let at_ms = base - i64::from(*minutes) * 60_000;
            if at_ms >= from_ms && at_ms < to_ms {
                alarms.push(Alarm {
                    key: format!("event:{}:{}:{minutes}", record.id, shown.day),
                    at_ms,
                    id: record.id.clone(),
                    birthday: false,
                    title: record.event.title.clone(),
                    place: record.event.place.clone(),
                    start_ms: shown.start_ms,
                    all_day: shown.all_day,
                });
            }
        }
    }
    alarms
}

/// The reminders of a birthday, at 09:00 on the day in the viewer's zone,
/// due in `from_ms..to_ms`.
pub fn birthday_alarms(
    record: &BirthdayRecord,
    from_ms: i64,
    to_ms: i64,
    viewer: &str,
) -> Vec<Alarm> {
    let first = utc_day(from_ms).and_then(|d| d.plus_days(-2));
    let last = utc_day(to_ms).and_then(|d| d.plus_days(2));
    let (Some(first), Some(last)) = (first, last) else {
        return Vec::new();
    };
    let nine = Time::new(ALL_DAY_REMIND_HOUR, 0).expect("09:00 is a time");
    record
        .born
        .days(first, last)
        .into_iter()
        .filter_map(|day| Some((day, local_ms(day, nine, viewer)?)))
        .filter(|(_, at_ms)| *at_ms >= from_ms && *at_ms < to_ms)
        .map(|(day, at_ms)| Alarm {
            key: format!("birthday:{}:{day}:0", record.id),
            at_ms,
            id: record.id.clone(),
            birthday: true,
            title: record.name.clone(),
            place: String::new(),
            start_ms: at_ms,
            all_day: true,
        })
        .collect()
}

/// The entries of a calendar file for the days `from..=to`: every
/// occurrence of every event that concerns `person` (everybody's when
/// `None`), and every birthday. Timed entries are in UTC, so no viewer's
/// zone matters. The UID is the record's id, the series day and
/// `@lafamilia`.
pub fn feed_entries(
    events: &[EventRecord],
    birthdays: &[BirthdayRecord],
    person: Option<&str>,
    from: Day,
    to: Day,
) -> Vec<Entry> {
    let mut entries = Vec::new();
    for record in events {
        if person.is_some_and(|p| !record.concerns(p)) {
            continue;
        }
        for shown in record.event.occurrences_in(from, to, "UTC") {
            let when = if shown.all_day {
                When::AllDay {
                    first: shown.start,
                    last_inclusive: shown.end,
                }
            } else {
                When::Timed {
                    start_ms: shown.start_ms,
                    end_ms: shown.end_ms,
                }
            };
            entries.push(Entry {
                uid: format!("{}-{}@lafamilia", record.id, shown.day),
                stamp_millis: record.changed_ms,
                summary: record.event.title.clone(),
                description: record.event.note.clone(),
                location: record.event.place.clone(),
                when,
                url: None,
            });
        }
    }
    for record in birthdays {
        for day in record.born.days(from, to) {
            let summary = match record.born.turns(day) {
                Some(age) => format!("\u{1f382} {} ({age})", record.name),
                None => format!("\u{1f382} {}", record.name),
            };
            entries.push(Entry {
                uid: format!("{}-{day}@lafamilia", record.id),
                stamp_millis: record.changed_ms,
                summary,
                description: String::new(),
                location: String::new(),
                when: When::AllDay {
                    first: day,
                    last_inclusive: day,
                },
                url: None,
            });
        }
    }
    entries.sort_by(|a, b| a.uid.cmp(&b.uid));
    entries
}

#[cfg(test)]
mod tests {
    use lafamilia_sync::{Change, Stamp};
    use serde_json::json;

    use super::*;

    fn d(s: &str) -> Day {
        s.parse().unwrap()
    }

    fn record(fields: &[(&str, Value)]) -> Record {
        let mut record = Record::default();
        for (i, (field, value)) in fields.iter().enumerate() {
            record.apply(
                Stamp {
                    millis: 1000 + i as u64,
                    counter: 0,
                    device: 1,
                },
                &Change::Set {
                    field: (*field).to_owned(),
                    value: value.clone(),
                },
            );
        }
        record
    }

    fn lunch() -> Record {
        record(&[
            ("kind", json!("event")),
            ("title", json!("Mittagessen")),
            ("start_day", json!("2026-03-28")),
            ("start_time", json!("12:00")),
            ("end_day", json!("2026-03-28")),
            ("end_time", json!("13:00")),
            ("zone", json!("Europe/Berlin")),
            ("repeat", json!({"unit": "day", "every": 1})),
            ("who", json!(["rosa"])),
            ("remind", json!([60, 0, 60])),
            ("skip_2026-03-30", json!(true)),
            ("skip_2026-03-31", json!(false)),
        ])
    }

    #[test]
    fn an_event_record_is_read_with_its_skips_and_reminders() {
        let event = EventRecord::read("e1", &lunch()).unwrap();
        assert_eq!(event.event.title, "Mittagessen");
        assert_eq!(event.event.skipped, BTreeSet::from([d("2026-03-30")]));
        assert_eq!(event.remind, [0, 60]);
        assert!(event.concerns("rosa") && !event.concerns("grace"));
        assert_eq!(event.changed_ms, 1011);
    }

    #[test]
    fn a_repeat_may_be_stored_as_text() {
        let mut fields = vec![
            ("kind", json!("event")),
            ("title", json!("x")),
            ("start_day", json!("2026-03-28")),
            ("end_day", json!("2026-03-28")),
            ("repeat", json!(r#"{"unit":"week","every":2}"#)),
        ];
        let read = EventRecord::read("e", &record(&fields)).unwrap();
        assert_eq!(
            read.event.repeat,
            Repeat::Weeks {
                every: 2,
                on: vec![]
            }
        );
        fields.pop();
        let read = EventRecord::read("e", &record(&fields)).unwrap();
        assert_eq!(read.event.repeat, Repeat::Never);
    }

    #[test]
    fn what_cannot_be_understood_is_left_out() {
        let broken = |field: &str, value: Value| {
            let mut fields = vec![
                ("kind", json!("event")),
                ("title", json!("x")),
                ("start_day", json!("2026-03-28")),
                ("end_day", json!("2026-03-28")),
            ];
            fields.push((field, value));
            EventRecord::read("e", &record(&fields))
        };
        assert!(broken("note", json!("fine")).is_some());
        assert!(broken("start_day", json!("2026-02-30")).is_none());
        assert!(broken("end_day", json!("2026-03-29")).is_some());
        assert!(broken("end_day", json!("2026-03-27")).is_none());
        assert!(broken("start_time", json!("9:00")).is_none());
        assert!(broken("start_time", json!("09:00")).is_none());
        assert!(broken("repeat", json!({"unit": "x", "every": 1})).is_none());
        assert!(EventRecord::read("e", &record(&[("kind", json!("task"))])).is_none());
    }

    #[test]
    fn birth_dates_read_with_and_without_a_year() {
        assert_eq!(
            "1984-02-29".parse::<Born>().unwrap(),
            Born {
                year: Some(1984),
                month: 2,
                day: 29
            }
        );
        assert_eq!("--02-29".parse::<Born>().unwrap().to_string(), "--02-29");
        assert!("--02-30".parse::<Born>().is_err());
        assert!("1983-02-29".parse::<Born>().is_err());
        assert!("--13-01".parse::<Born>().is_err());
        assert!("1984-2-9".parse::<Born>().is_err());
    }

    #[test]
    fn a_leap_day_birthday_is_on_the_28th_in_common_years() {
        let born: Born = "1984-02-29".parse().unwrap();
        assert_eq!(born.next(d("2026-12-24")), Some(d("2027-02-28")));
        assert_eq!(born.next(d("2027-02-28")), Some(d("2027-02-28")));
        assert_eq!(born.next(d("2027-03-01")), Some(d("2028-02-29")));
        assert_eq!(born.turns(d("2027-02-28")), Some(43));
        assert_eq!(
            born.days(d("2026-01-01"), d("2028-12-31")),
            [d("2026-02-28"), d("2027-02-28"), d("2028-02-29")]
        );
    }

    #[test]
    fn nobody_has_a_birthday_before_being_born() {
        let born: Born = "2030-05-01".parse().unwrap();
        assert_eq!(born.next(d("2026-12-24")), Some(d("2030-05-01")));
        assert_eq!(born.turns(d("2030-05-01")), Some(0));
        assert!(born.days(d("2026-01-01"), d("2029-12-31")).is_empty());
        let unknown: Born = "--05-01".parse().unwrap();
        assert_eq!(unknown.turns(d("2030-05-01")), None);
    }

    #[test]
    fn a_reminder_follows_the_event_through_summer_time() {
        let event = EventRecord::read("e1", &lunch()).unwrap();
        // Clocks go forward in Berlin on 2026-03-29: 12:00 is 11:00 UTC
        // before it and 10:00 UTC after it.
        let from = local_ms(d("2026-03-28"), Time::new(0, 0).unwrap(), "UTC").unwrap();
        let to = from + 4 * MS_PER_DAY;
        let mut alarms = event_alarms(&event, "rosa", from, to, "Europe/Berlin");
        alarms.sort_by_key(|a| a.at_ms);
        let hours: Vec<(i64, &str)> = alarms
            .iter()
            .map(|a| ((a.at_ms - from) / 60_000, a.key.as_str()))
            .collect();
        assert_eq!(
            hours,
            [
                (11 * 60 - 60, "event:e1:2026-03-28:60"),
                (11 * 60, "event:e1:2026-03-28:0"),
                // 29 March: 12:00 CEST = 10:00 UTC.
                (24 * 60 + 9 * 60, "event:e1:2026-03-29:60"),
                (24 * 60 + 10 * 60, "event:e1:2026-03-29:0"),
                // 30 March is skipped; 31 March follows.
                (3 * 24 * 60 + 9 * 60, "event:e1:2026-03-31:60"),
                (3 * 24 * 60 + 10 * 60, "event:e1:2026-03-31:0"),
            ]
        );
        assert!(event_alarms(&event, "grace", from, to, "UTC").is_empty());
    }

    #[test]
    fn an_all_day_event_reminds_from_nine_in_the_morning() {
        let record = record(&[
            ("kind", json!("event")),
            ("title", json!("Ausflug")),
            ("start_day", json!("2026-05-01")),
            ("end_day", json!("2026-05-01")),
            ("remind", json!([0, 1440])),
        ]);
        let event = EventRecord::read("e", &record).unwrap();
        let midnight = local_ms(d("2026-04-29"), Time::new(0, 0).unwrap(), "UTC").unwrap();
        let alarms = event_alarms(&event, "anyone", midnight, midnight + 4 * MS_PER_DAY, "UTC");
        let mut at: Vec<_> = alarms
            .iter()
            .map(|a| (a.at_ms - midnight) / 3_600_000)
            .collect();
        at.sort_unstable();
        assert_eq!(at, [24 + 9, 2 * 24 + 9]);
        assert!(alarms.iter().all(|a| a.all_day));
    }

    #[test]
    fn a_birthday_reminds_at_nine_in_the_viewers_zone() {
        let birthday = BirthdayRecord::read(
            "b",
            &record(&[
                ("kind", json!("birthday")),
                ("name", json!("Oma")),
                ("born", json!("--07-04")),
            ]),
        )
        .unwrap();
        let from = local_ms(d("2026-07-01"), Time::new(0, 0).unwrap(), "UTC").unwrap();
        let alarms = birthday_alarms(&birthday, from, from + 10 * MS_PER_DAY, "America/New_York");
        assert_eq!(alarms.len(), 1);
        assert_eq!(
            alarms[0].at_ms,
            local_ms(
                d("2026-07-04"),
                Time::new(9, 0).unwrap(),
                "America/New_York"
            )
            .unwrap()
        );
        assert_eq!(alarms[0].key, "birthday:b:2026-07-04:0");
    }

    #[test]
    fn the_feed_has_one_entry_per_occurrence_with_a_stable_uid() {
        let event = EventRecord::read("e1", &lunch()).unwrap();
        let birthday = BirthdayRecord::read(
            "b1",
            &record(&[
                ("kind", json!("birthday")),
                ("name", json!("Zoë")),
                ("born", json!("2020-03-30")),
            ]),
        )
        .unwrap();
        let entries = feed_entries(
            &[event],
            &[birthday],
            None,
            d("2026-03-28"),
            d("2026-03-31"),
        );
        let uids: Vec<_> = entries.iter().map(|e| e.uid.as_str()).collect();
        assert_eq!(
            uids,
            [
                "b1-2026-03-30@lafamilia",
                "e1-2026-03-28@lafamilia",
                "e1-2026-03-29@lafamilia",
                "e1-2026-03-31@lafamilia",
            ]
        );
        assert_eq!(entries[0].summary, "\u{1f382} Zoë (6)");
        // 12:00 Berlin before and after the clocks change, in UTC.
        let When::Timed { start_ms, .. } = entries[1].when else {
            panic!("timed");
        };
        assert_eq!(start_ms % MS_PER_DAY, 11 * 3_600_000);
        let When::Timed { start_ms, .. } = entries[2].when else {
            panic!("timed");
        };
        assert_eq!(start_ms % MS_PER_DAY, 10 * 3_600_000);
    }

    #[test]
    fn the_feed_of_a_person_leaves_out_what_does_not_concern_them() {
        let event = EventRecord::read("e1", &lunch()).unwrap();
        let rosa = feed_entries(
            std::slice::from_ref(&event),
            &[],
            Some("rosa"),
            d("2026-03-28"),
            d("2026-03-28"),
        );
        let grace = feed_entries(
            std::slice::from_ref(&event),
            &[],
            Some("grace"),
            d("2026-03-28"),
            d("2026-03-28"),
        );
        assert_eq!((rosa.len(), grace.len()), (1, 0));
    }
}
