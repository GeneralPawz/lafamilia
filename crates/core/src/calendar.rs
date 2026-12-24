//! The family calendar: events, birthdays, what is on each day, reminders,
//! and secret feeds for other calendar apps.
//!
//! Events and birthdays are records like everything else; their fields and
//! how they are read are `lafamilia-model`'s, shared with the server that
//! writes the feeds. This module turns them into what a screen shows (an
//! agenda per day, in the viewer's zone), writes edits, and asks the server
//! for feeds. The entries of calendars of others (`crate::outside`) are in
//! the agenda and the reminders too, but not in the server's feeds. Days are
//! `YYYY-MM-DD`, times `HH:MM`; "today" and the viewer's zone are always
//! handed in.

use std::collections::BTreeMap;

use lafamilia_api::{Feed, Feeds, NewFeed, feed_paths};
use lafamilia_model::{
    BIRTHDAY, BirthdayRecord, Day, EVENT, Event, EventRecord, MAX_REMIND_MINUTES, MAX_REMINDERS,
    Repeat, Shown, Time, birthday_alarms, event_alarms, known_zone, last_day, local_ms, skip_field,
    utc_day,
};
use serde_json::{Value, json};

use crate::home::named;
use crate::repeat::RepeatRule;
use crate::{Core, CoreError, refusal};

const MAINTENANCE: &str = "maintenance";
const MS_PER_DAY: i64 = 86_400_000;
/// The longest range an agenda or a list of reminders covers, in days.
const MAX_RANGE_DAYS: i64 = 400;
/// The most reminders one answer holds.
const MAX_REMINDERS_LISTED: usize = 200;
const MAX_WHO: usize = 64;
/// The hour at which a task without a time reminds, on its due day.
const TASK_REMIND_HOUR: u8 = 8;
/// The hour at which a document reminds that it runs out.
const DOCUMENT_REMIND_HOUR: u8 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AgendaKind {
    Event,
    Birthday,
    Task,
    Maintenance,
    /// A paper that runs out.
    Document,
    /// A dose of a medicine, from the health vaults. Its title is empty
    /// unless the person turned discretion off.
    Medication,
    /// An entry of a calendar of others the household subscribes to. Read
    /// only; `id` is the subscription's, and `series_day` the file's UID
    /// and the day of the occurrence.
    Outside,
}

/// One thing on one day.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AgendaEntry {
    /// The record's id.
    pub id: String,
    pub kind: AgendaKind,
    pub title: String,
    pub place: String,
    /// Person ids it concerns; empty is everyone.
    pub who: Vec<String>,
    pub all_day: bool,
    /// `HH:MM` in the viewer's zone. `None` for all-day things and for what
    /// began on an earlier day.
    pub starts: Option<String>,
    /// `HH:MM` in the viewer's zone, when it ends on this very day.
    pub ends: Option<String>,
    /// UTC milliseconds. All-day: midnight UTC of the first day, and of the
    /// day after the last one.
    pub start_ms: i64,
    pub end_ms: i64,
    /// The first and last day it shows on, in the viewer's calendar.
    pub first_day: String,
    pub last_day: String,
    /// Which occurrence of a series this is; the argument of
    /// `save_occurrence` and its kin.
    pub series_day: String,
    pub repeats: bool,
    /// For a birthday: the age turned, when the year is known.
    pub age: Option<u32>,
    pub done: bool,
    /// For an entry of a calendar from outside: that calendar's name and
    /// picture (one of `outside_icons`). Empty for all others.
    pub source: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AgendaDay {
    pub day: String,
    /// Birthdays, all-day events and jobs, then the timed ones by start.
    pub entries: Vec<AgendaEntry>,
}

/// An event, to edit.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EventInfo {
    pub id: String,
    pub title: String,
    pub note: String,
    pub place: String,
    pub start_day: String,
    pub start_time: Option<String>,
    pub end_day: String,
    pub end_time: Option<String>,
    pub zone: String,
    pub repeat: RepeatRule,
    pub until: Option<String>,
    pub who: Vec<String>,
    pub remind: Vec<u32>,
    /// The series days taken out of a repeating event.
    pub skipped: Vec<String>,
}

/// What a person typed into the event form.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EventDraft {
    /// Empty for a new event.
    pub id: String,
    pub title: String,
    pub note: String,
    pub place: String,
    pub start_day: String,
    /// `None` for an all-day event; then `end_time` is `None` too.
    pub start_time: Option<String>,
    pub end_day: String,
    pub end_time: Option<String>,
    /// IANA name the times are in.
    pub zone: String,
    pub repeat: RepeatRule,
    pub until: Option<String>,
    pub who: Vec<String>,
    /// Minutes before the start. For an all-day event, counted from 09:00
    /// on its first day: 0 is 09:00 that day, 1440 is 09:00 the day before.
    pub remind: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct BirthdayInfo {
    pub id: String,
    pub name: String,
    /// `YYYY-MM-DD`, or `--MM-DD` when the year is unknown.
    pub born: String,
    pub person: Option<String>,
    /// The next one, today included.
    pub next: String,
    pub in_days: u32,
    /// The age it brings, when the year is known.
    pub turns: Option<u32>,
}

/// A notification the phone should show.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Reminder {
    /// The same for the same thing, occurrence and offset, so that a phone
    /// can schedule it again without doubling it.
    pub key: String,
    pub at_ms: i64,
    pub kind: AgendaKind,
    pub id: String,
    pub title: String,
    pub place: String,
    pub start_ms: i64,
    pub all_day: bool,
    /// Whose medicine it is, for a medication; empty for everything else.
    pub person: String,
}

/// A secret link to the calendar, for another calendar app.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FeedInfo {
    pub id: String,
    pub name: String,
    /// The link. Only in the answer to its creation: the server keeps no
    /// copy, so a lost link is replaced by a new feed.
    pub url: Option<String>,
    /// Only what concerns this member.
    pub person: Option<String>,
    pub tasks: bool,
    pub created_ms: i64,
    pub last_read_ms: Option<i64>,
}

impl From<Feed> for FeedInfo {
    fn from(feed: Feed) -> Self {
        Self {
            id: feed.id,
            name: feed.name,
            url: feed.url,
            person: feed.person,
            tasks: feed.tasks,
            created_ms: feed.created_ms,
            last_read_ms: feed.last_read_ms,
        }
    }
}

fn invalid(reason: impl Into<String>) -> CoreError {
    CoreError::Invalid {
        reason: reason.into(),
    }
}

fn day_of(text: &str, what: &str) -> Result<Day, CoreError> {
    text.trim()
        .parse()
        .map_err(|_| invalid(format!("{what} is a day written YYYY-MM-DD")))
}

fn time_of(text: Option<&str>, what: &str) -> Result<Option<Time>, CoreError> {
    match text.map(str::trim) {
        None | Some("") => Ok(None),
        Some(time) => time
            .parse()
            .map(Some)
            .map_err(|_| invalid(format!("{what} is a time written HH:MM"))),
    }
}

fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(invalid(format!("{what} has at most {most} characters")));
    }
    Ok(text.to_owned())
}

pub(crate) fn zone_of(name: &str) -> Result<&str, CoreError> {
    if known_zone(name) {
        Ok(name)
    } else {
        Err(invalid(format!("`{name}` is not a known time zone")))
    }
}

fn ms_of(day: Day) -> i64 {
    day.epoch_days() * MS_PER_DAY
}

/// A range of days, both included, of at most [`MAX_RANGE_DAYS`].
fn range(from: &str, to: &str) -> Result<(Day, Day), CoreError> {
    let (from, to) = (day_of(from, "the first day")?, day_of(to, "the last day")?);
    let days = to.days_since(from) + 1;
    if !(1..=MAX_RANGE_DAYS).contains(&days) {
        return Err(invalid(format!(
            "a range covers 1 to {MAX_RANGE_DAYS} days"
        )));
    }
    Ok((from, to))
}

/// What a draft says, checked: the event, who it concerns and when to
/// remind.
fn checked(draft: &EventDraft) -> Result<(Event, Vec<String>, Vec<u32>), CoreError> {
    let start = day_of(&draft.start_day, "the first day")?;
    let end = day_of(&draft.end_day, "the last day")?;
    let start_time = time_of(draft.start_time.as_deref(), "a start")?;
    let end_time = time_of(draft.end_time.as_deref(), "an end")?;
    let until = match draft.until.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(day) => Some(day_of(day, "the day a series ends")?),
    };
    let event = Event {
        title: named(&draft.title)?,
        note: short(&draft.note, 2000, "a note")?,
        place: short(&draft.place, 120, "a place")?,
        start,
        start_time,
        end,
        end_time,
        zone: if start_time.is_some() {
            draft.zone.trim().to_owned()
        } else {
            String::new()
        },
        repeat: draft.repeat.clone().into(),
        until,
        skipped: Default::default(),
    };
    event.check().map_err(|e| invalid(e.to_string()))?;
    if let Some(until) = until
        && until < start
    {
        return Err(invalid("a series cannot end before it starts"));
    }
    let mut who = draft.who.clone();
    who.sort();
    who.dedup();
    if who.len() > MAX_WHO || who.iter().any(|id| id.is_empty() || id.len() > 64) {
        return Err(invalid("an event concerns at most 64 people"));
    }
    let mut remind = draft.remind.clone();
    remind.sort_unstable();
    remind.dedup();
    if remind.len() > MAX_REMINDERS || remind.last().is_some_and(|m| *m > MAX_REMIND_MINUTES) {
        return Err(invalid(format!(
            "an event has at most {MAX_REMINDERS} reminders, each at most 28 days ahead"
        )));
    }
    Ok((event, who, remind))
}

fn event_fields(event: &Event, who: &[String], remind: &[u32]) -> Vec<(&'static str, Value)> {
    let time = |time: Option<Time>| time.map_or_else(String::new, |t| t.to_string());
    vec![
        ("title", json!(event.title)),
        ("note", json!(event.note)),
        ("place", json!(event.place)),
        ("start_day", json!(event.start.to_string())),
        ("start_time", json!(time(event.start_time))),
        ("end_day", json!(event.end.to_string())),
        ("end_time", json!(time(event.end_time))),
        ("zone", json!(event.zone)),
        ("repeat", event.repeat.to_value()),
        (
            "until",
            json!(event.until.map_or_else(String::new, |d| d.to_string())),
        ),
        ("who", json!(who)),
        ("remind", json!(remind)),
    ]
}

fn agenda_entry(kind: AgendaKind, id: &str, title: &str, day: Day) -> AgendaEntry {
    AgendaEntry {
        id: id.to_owned(),
        kind,
        title: title.to_owned(),
        place: String::new(),
        who: Vec::new(),
        all_day: true,
        starts: None,
        ends: None,
        start_ms: ms_of(day),
        end_ms: ms_of(day) + MS_PER_DAY,
        first_day: day.to_string(),
        last_day: day.to_string(),
        series_day: day.to_string(),
        repeats: false,
        age: None,
        done: false,
        source: String::new(),
        icon: String::new(),
    }
}

/// Where an entry sits within its day: birthdays, all-day things, then
/// what has a time.
fn rank(entry: &AgendaEntry, day: &str) -> u8 {
    match (entry.kind, entry.starts.is_some()) {
        (AgendaKind::Birthday, _) => 0,
        (_, true) => 3,
        (AgendaKind::Event | AgendaKind::Outside, false)
            if entry.all_day || entry.first_day != day =>
        {
            1
        }
        _ => 2,
    }
}

/// Puts an occurrence on each of the days it falls on within `from..=to`,
/// the times where it starts and ends. `base` has what does not depend on
/// the day.
fn spread(
    days: &mut BTreeMap<Day, Vec<AgendaEntry>>,
    base: AgendaEntry,
    shown: &Shown,
    from: Day,
    to: Day,
) {
    let last = last_day(shown);
    let mut day = shown.start.max(from);
    while day <= last.min(to) {
        let mut entry = base.clone();
        entry.all_day = shown.all_day;
        entry.start_ms = shown.start_ms;
        entry.end_ms = shown.end_ms;
        entry.first_day = shown.start.to_string();
        entry.last_day = last.to_string();
        if day == shown.start {
            entry.starts = shown.start_time.map(|t| t.to_string());
        }
        if day == shown.end {
            entry.ends = shown.end_time.map(|t| t.to_string());
        }
        days.entry(day).or_default().push(entry);
        match day.plus_days(1) {
            Some(next) => day = next,
            None => break,
        }
    }
}

impl Core {
    /// The tasks on the days `from..=to`: the open one on its due day (an
    /// overdue one on `today`), the coming ones on theirs, and what was done
    /// on the day it was done. A task with a time is at that time in the
    /// viewer's `zone` and ends where it starts.
    fn task_entries(
        &self,
        space: &str,
        from: Day,
        to: Day,
        today: Day,
        zone: &str,
    ) -> Result<Vec<AgendaEntry>, CoreError> {
        let mut entries = Vec::new();
        for task in self.task_occurrences(space, today, from, to)? {
            let mut entry = agenda_entry(AgendaKind::Task, &task.task, &task.name, task.day);
            entry.who = task.who;
            entry.series_day = task.due.to_string();
            entry.repeats = task.repeats;
            entry.done = task.done;
            if let Some(time) = task.time {
                let Some(at) = local_ms(task.day, time, zone) else {
                    continue;
                };
                entry.all_day = false;
                entry.starts = Some(time.to_string());
                entry.start_ms = at;
                entry.end_ms = at;
            }
            entries.push(entry);
        }
        Ok(entries)
    }

    /// The reminders of tasks due in `from_ms..to_ms` for `person`: at the
    /// task's time on its due day, or at 08:00 for one without a time. A
    /// task that is done is not reminded of.
    fn task_reminders(
        &self,
        space: &str,
        person: &str,
        from_ms: i64,
        to_ms: i64,
        zone: &str,
    ) -> Result<Vec<Reminder>, CoreError> {
        // A day of zone offset either way.
        let (Some(today), Some(first), Some(last)) = (
            utc_day(from_ms),
            utc_day(from_ms).and_then(|day| day.plus_days(-2)),
            utc_day(to_ms).and_then(|day| day.plus_days(2)),
        ) else {
            return Ok(Vec::new());
        };
        let morning = Time::new(TASK_REMIND_HOUR, 0).expect("08:00 is a time");
        let mut reminders = Vec::new();
        for task in self
            .task_occurrences(space, today, first, last)?
            .into_iter()
            .filter(|task| !task.done && task.concerns(person))
        {
            let Some(at_ms) = local_ms(task.due, task.time.unwrap_or(morning), zone) else {
                continue;
            };
            if at_ms < from_ms || at_ms >= to_ms {
                continue;
            }
            reminders.push(Reminder {
                key: format!("task:{}:{}", task.task, task.due),
                at_ms,
                kind: AgendaKind::Task,
                id: task.task,
                title: task.name,
                place: String::new(),
                start_ms: at_ms,
                all_day: task.time.is_none(),
                person: String::new(),
            });
        }
        Ok(reminders)
    }

    fn events_of(&self, space: &str) -> Result<Vec<EventRecord>, CoreError> {
        Ok(self
            .of_kind(space, EVENT)?
            .iter()
            .filter_map(|(id, record)| EventRecord::read(id, record))
            .collect())
    }

    fn birthdays_of(&self, space: &str) -> Result<Vec<BirthdayRecord>, CoreError> {
        Ok(self
            .of_kind(space, BIRTHDAY)?
            .iter()
            .filter_map(|(id, record)| BirthdayRecord::read(id, record))
            .collect())
    }

    /// One event, as it is stored.
    fn event_record(&self, space: &str, id: &str) -> Result<EventRecord, CoreError> {
        let record = self.one(space, EVENT, id)?;
        EventRecord::read(id, &record).ok_or_else(|| invalid("there is no such event"))
    }

    /// The series day of an occurrence that exists.
    fn occurrence_of(
        &self,
        space: &str,
        id: &str,
        series_day: &str,
    ) -> Result<(EventRecord, Day), CoreError> {
        let record = self.event_record(space, id)?;
        let day = day_of(series_day, "an occurrence")?;
        if record.event.occurrences(day, day).is_empty() {
            return Err(invalid("there is no such occurrence"));
        }
        Ok((record, day))
    }

    /// Writes a draft as a new event.
    fn create_event(&self, space: &str, draft: &EventDraft) -> Result<String, CoreError> {
        let (event, who, remind) = checked(draft)?;
        self.create(space, EVENT, event_fields(&event, &who, &remind))
    }

    /// The documents that run out on the days `from..=to`, on the day they do.
    fn document_entries(
        &self,
        space: &str,
        from: Day,
        to: Day,
    ) -> Result<Vec<AgendaEntry>, CoreError> {
        Ok(self
            .documents_due(space)?
            .into_iter()
            .filter(|due| due.valid_until >= from && due.valid_until <= to)
            .map(|due| {
                let mut entry =
                    agenda_entry(AgendaKind::Document, &due.id, &due.name, due.valid_until);
                entry.who = due.who;
                entry
            })
            .collect())
    }

    /// The reminders of documents running out, at 09:00 `remind_days` before
    /// the last day and on it, for `person` when it concerns them.
    fn document_reminders(
        &self,
        space: &str,
        person: &str,
        from_ms: i64,
        to_ms: i64,
        zone: &str,
    ) -> Result<Vec<Reminder>, CoreError> {
        let morning = Time::new(DOCUMENT_REMIND_HOUR, 0).expect("09:00 is a time");
        let mut reminders = Vec::new();
        for due in self.documents_due(space)? {
            if !(due.who.is_empty() || due.who.iter().any(|who| who == person)) {
                continue;
            }
            let mut offsets = vec![0, i64::from(due.remind_days)];
            offsets.dedup();
            for ahead in offsets {
                let Some(at_ms) = due
                    .valid_until
                    .plus_days(-ahead)
                    .and_then(|day| local_ms(day, morning, zone))
                else {
                    continue;
                };
                if at_ms < from_ms || at_ms >= to_ms {
                    continue;
                }
                reminders.push(Reminder {
                    key: format!("document:{}:{}:{}", due.id, due.valid_until, ahead),
                    at_ms,
                    kind: AgendaKind::Document,
                    id: due.id.clone(),
                    title: due.name.clone(),
                    place: String::new(),
                    start_ms: ms_of(due.valid_until),
                    all_day: true,
                    person: String::new(),
                });
            }
        }
        Ok(reminders)
    }

    fn maintenance_entries(
        &self,
        space: &str,
        from: Day,
        to: Day,
        today: Day,
    ) -> Result<Vec<AgendaEntry>, CoreError> {
        let mut entries = Vec::new();
        for (id, record) in self.of_kind(space, MAINTENANCE)? {
            let every = crate::home::int(&record, "every_days")
                .unwrap_or(30)
                .clamp(1, 3650);
            // The same rule as `maintenance`: due `every` days after it was
            // last done, today when that is past or it was never done.
            let due = crate::home::number(&record, "done")
                .and_then(|done| utc_day(done as i64 + i64::from(every) * MS_PER_DAY))
                .map_or(today, |due| due.max(today));
            if due < from || due > to {
                continue;
            }
            let name = crate::home::text(&record, "name").unwrap_or_default();
            entries.push(agenda_entry(AgendaKind::Maintenance, &id, &name, due));
        }
        Ok(entries)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// What is on each day from `from` to `to` (both included, at most 400
    /// days), in the viewer's `zone`. Days with nothing on are left out.
    pub fn agenda(
        &self,
        space: String,
        from: String,
        to: String,
        today: String,
        zone: String,
    ) -> Result<Vec<AgendaDay>, CoreError> {
        let (from, to) = range(&from, &to)?;
        let today = day_of(&today, "today")?;
        let zone = zone_of(&zone)?;
        let mut days: BTreeMap<Day, Vec<AgendaEntry>> = BTreeMap::new();

        for record in self.events_of(&space)? {
            for shown in record.event.occurrences_in(from, to, zone) {
                let mut entry = agenda_entry(
                    AgendaKind::Event,
                    &record.id,
                    &record.event.title,
                    shown.start,
                );
                entry.place = record.event.place.clone();
                entry.who = record.who.clone();
                entry.series_day = shown.day.to_string();
                entry.repeats = record.event.repeat != Repeat::Never;
                spread(&mut days, entry, &shown, from, to);
            }
        }
        for record in self.birthdays_of(&space)? {
            for day in record.born.days(from, to) {
                let mut entry = agenda_entry(AgendaKind::Birthday, &record.id, &record.name, day);
                entry.repeats = true;
                entry.age = record.born.turns(day);
                days.entry(day).or_default().push(entry);
            }
        }
        for (sub, occurrences) in self.outside_shown(&space, from, to, zone)? {
            for occurrence in occurrences {
                let day = occurrence.shown.day;
                let mut entry = agenda_entry(
                    AgendaKind::Outside,
                    &sub.id,
                    &occurrence.title,
                    occurrence.shown.start,
                );
                entry.place = occurrence.place;
                entry.who = sub.who.clone();
                entry.source.clone_from(&sub.name);
                entry.icon.clone_from(&sub.icon);
                entry.series_day = format!("{}:{day}", occurrence.uid);
                entry.repeats = occurrence.repeats;
                spread(&mut days, entry, &occurrence.shown, from, to);
            }
        }
        for entry in self
            .maintenance_entries(&space, from, to, today)?
            .into_iter()
            .chain(self.document_entries(&space, from, to)?)
            .chain(self.task_entries(&space, from, to, today, zone)?)
        {
            if let Ok(day) = entry.first_day.parse::<Day>() {
                days.entry(day).or_default().push(entry);
            }
        }

        Ok(days
            .into_iter()
            .map(|(day, mut entries)| {
                let name = day.to_string();
                entries.sort_by(|a, b| {
                    (rank(a, &name), a.start_ms, &a.title, &a.id, &a.series_day).cmp(&(
                        rank(b, &name),
                        b.start_ms,
                        &b.title,
                        &b.id,
                        &b.series_day,
                    ))
                });
                AgendaDay { day: name, entries }
            })
            .collect())
    }

    /// One event, to edit.
    pub fn event(&self, space: String, id: String) -> Result<EventInfo, CoreError> {
        let EventRecord {
            id,
            event,
            who,
            remind,
            ..
        } = self.event_record(&space, &id)?;
        let time = |time: Option<Time>| time.map(|t| t.to_string());
        Ok(EventInfo {
            id,
            title: event.title,
            note: event.note,
            place: event.place,
            start_day: event.start.to_string(),
            start_time: time(event.start_time),
            end_day: event.end.to_string(),
            end_time: time(event.end_time),
            zone: event.zone,
            repeat: event.repeat.into(),
            until: event.until.map(|d| d.to_string()),
            who,
            remind,
            skipped: event.skipped.iter().map(Day::to_string).collect(),
        })
    }

    /// Makes an event, or changes the one with `draft.id`, and returns its
    /// id. Only what differs is written, so that somebody else's change to
    /// another property stands.
    pub fn save_event(&self, space: String, draft: EventDraft) -> Result<String, CoreError> {
        if draft.id.is_empty() {
            return self.create_event(&space, &draft);
        }
        let (event, who, remind) = checked(&draft)?;
        let record = self.one(&space, EVENT, &draft.id)?;
        let changed: Vec<_> = event_fields(&event, &who, &remind)
            .into_iter()
            .filter(|(field, value)| match record.get(field) {
                None => !value.is_null(),
                Some(held) => held != value,
            })
            .collect();
        self.put(&space, &draft.id, changed)?;
        Ok(draft.id)
    }

    /// Changes one occurrence of a repeating event only: the series skips
    /// that day, and a separate event, which does not repeat, is made from
    /// the draft. Returns the new event's id.
    pub fn save_occurrence(
        &self,
        space: String,
        id: String,
        series_day: String,
        draft: EventDraft,
    ) -> Result<String, CoreError> {
        let (_, day) = self.occurrence_of(&space, &id, &series_day)?;
        let single = EventDraft {
            id: String::new(),
            repeat: RepeatRule::Never,
            until: None,
            ..draft
        };
        // The new one first: if the second step fails, nothing is lost.
        let made = self.create_event(&space, &single)?;
        self.put(&space, &id, vec![(&skip_field(day), json!(true))])?;
        Ok(made)
    }

    /// Changes an occurrence and all that follow: the series ends the day
    /// before, and a new one starts from the draft. Returns the new
    /// series' id. From the first occurrence on it changes the series
    /// itself and returns its id.
    pub fn save_following(
        &self,
        space: String,
        id: String,
        series_day: String,
        draft: EventDraft,
    ) -> Result<String, CoreError> {
        let (record, day) = self.occurrence_of(&space, &id, &series_day)?;
        if day == record.event.start {
            return self.save_event(space, EventDraft { id, ..draft });
        }
        let before = day
            .plus_days(-1)
            .ok_or_else(|| invalid("there is no day before"))?;
        let made = self.create_event(
            &space,
            &EventDraft {
                id: String::new(),
                ..draft
            },
        )?;
        self.put(&space, &id, vec![("until", json!(before.to_string()))])?;
        Ok(made)
    }

    /// Deletes an event, all its occurrences.
    pub fn delete_event(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, EVENT, &id)?;
        self.remove(&space, &id)
    }

    /// Deletes one occurrence of a repeating event. An event that does not
    /// repeat is deleted.
    pub fn delete_occurrence(
        &self,
        space: String,
        id: String,
        series_day: String,
    ) -> Result<(), CoreError> {
        let (record, day) = self.occurrence_of(&space, &id, &series_day)?;
        if record.event.repeat == Repeat::Never {
            return self.remove(&space, &id);
        }
        self.put(&space, &id, vec![(&skip_field(day), json!(true))])
    }

    /// Deletes an occurrence and all that follow. From the first occurrence
    /// on, the event is deleted.
    pub fn delete_following(
        &self,
        space: String,
        id: String,
        series_day: String,
    ) -> Result<(), CoreError> {
        let (record, day) = self.occurrence_of(&space, &id, &series_day)?;
        if day == record.event.start {
            return self.remove(&space, &id);
        }
        let before = day
            .plus_days(-1)
            .ok_or_else(|| invalid("there is no day before"))?;
        self.put(&space, &id, vec![("until", json!(before.to_string()))])
    }

    /// The birthdays, the next one first.
    pub fn birthdays(&self, space: String, today: String) -> Result<Vec<BirthdayInfo>, CoreError> {
        let today = day_of(&today, "today")?;
        let mut found: Vec<(Day, BirthdayInfo)> = self
            .birthdays_of(&space)?
            .into_iter()
            .filter_map(|record| {
                let next = record.born.next(today)?;
                Some((
                    next,
                    BirthdayInfo {
                        id: record.id,
                        name: record.name,
                        born: record.born.to_string(),
                        person: record.person,
                        next: next.to_string(),
                        in_days: u32::try_from(next.days_since(today)).ok()?,
                        turns: record.born.turns(next),
                    },
                ))
            })
            .collect();
        found.sort_by(|(a, x), (b, y)| {
            (a, x.name.to_lowercase(), &x.id).cmp(&(b, y.name.to_lowercase(), &y.id))
        });
        Ok(found.into_iter().map(|(_, info)| info).collect())
    }

    /// Makes a birthday, or changes the one with `id`, and returns its id.
    /// `born` is `YYYY-MM-DD`, or `--MM-DD` when the year is not known.
    pub fn save_birthday(
        &self,
        space: String,
        id: Option<String>,
        name: String,
        born: String,
        person: Option<String>,
    ) -> Result<String, CoreError> {
        let born: lafamilia_model::Born = born.trim().parse().map_err(|_| {
            invalid("a birth date is written YYYY-MM-DD, or --MM-DD without the year")
        })?;
        let person = person.unwrap_or_default();
        if person.len() > 64 || person.chars().any(char::is_control) {
            return Err(invalid("a person's id has at most 64 characters"));
        }
        let fields = vec![
            ("name", json!(named(&name)?)),
            ("born", json!(born.to_string())),
            ("person", json!(person)),
        ];
        match id {
            Some(id) => {
                let record = self.one(&space, BIRTHDAY, &id)?;
                let changed: Vec<_> = fields
                    .into_iter()
                    .filter(|(field, value)| record.get(field) != Some(value))
                    .collect();
                self.put(&space, &id, changed)?;
                Ok(id)
            }
            None => self.create(&space, BIRTHDAY, fields),
        }
    }

    pub fn delete_birthday(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, BIRTHDAY, &id)?;
        self.remove(&space, &id)
    }

    /// The notifications `person` should get from `from_ms` (included) to
    /// `to_ms` (excluded), oldest first, at most 200: the reminders of the
    /// events that concern them, and every birthday at 09:00 in `zone`.
    pub fn reminders(
        &self,
        space: String,
        person: String,
        from_ms: i64,
        to_ms: i64,
        zone: String,
    ) -> Result<Vec<Reminder>, CoreError> {
        let zone = zone_of(&zone)?;
        if to_ms < from_ms || to_ms - from_ms > MAX_RANGE_DAYS * MS_PER_DAY {
            return Err(invalid(format!(
                "reminders are asked for {MAX_RANGE_DAYS} days at most"
            )));
        }
        let mut found = Vec::new();
        for record in self.events_of(&space)? {
            for alarm in event_alarms(&record, &person, from_ms, to_ms, zone) {
                found.push((alarm, AgendaKind::Event));
            }
        }
        for record in self.birthdays_of(&space)? {
            for alarm in birthday_alarms(&record, from_ms, to_ms, zone) {
                found.push((alarm, AgendaKind::Birthday));
            }
        }
        let mut reminders: Vec<Reminder> = found
            .into_iter()
            .map(|(alarm, kind)| Reminder {
                key: alarm.key,
                at_ms: alarm.at_ms,
                kind,
                id: alarm.id,
                title: alarm.title,
                place: alarm.place,
                start_ms: alarm.start_ms,
                all_day: alarm.all_day,
                person: String::new(),
            })
            .chain(self.outside_reminders(&space, &person, from_ms, to_ms, zone)?)
            .chain(self.task_reminders(&space, &person, from_ms, to_ms, zone)?)
            .chain(self.document_reminders(&space, &person, from_ms, to_ms, zone)?)
            .chain(self.medication_reminders(&person, from_ms, to_ms, zone)?)
            .collect();
        reminders.sort_by(|a, b| (a.at_ms, &a.key).cmp(&(b.at_ms, &b.key)));
        reminders.truncate(MAX_REMINDERS_LISTED);
        Ok(reminders)
    }

    /// The calendar feeds the signed-in person may see: their own, and all
    /// of the household's when they are an admin. Their links are not
    /// among them.
    pub async fn calendar_feeds(&self, space: String) -> Result<Vec<FeedInfo>, CoreError> {
        let answer: Feeds = self.call("GET", &feeds_path(&space)?, None::<&()>).await?;
        Ok(answer.feeds.into_iter().map(FeedInfo::from).collect())
    }

    /// Makes a feed, for `person` only (a member's id) or for everything,
    /// with or without tasks. The answer holds its link, once.
    pub async fn create_calendar_feed(
        &self,
        space: String,
        name: String,
        person: Option<String>,
        tasks: bool,
    ) -> Result<FeedInfo, CoreError> {
        let new = NewFeed {
            name: named(&name)?,
            person,
            tasks,
        };
        let feed: Feed = self.call("POST", &feeds_path(&space)?, Some(&new)).await?;
        Ok(feed.into())
    }

    /// Ends a feed: its link stops working.
    pub async fn delete_calendar_feed(&self, space: String, id: String) -> Result<(), CoreError> {
        let url = format!(
            "{}{}/{}",
            self.server()?.url,
            feeds_path(&space)?,
            path_segment(&id)?
        );
        let response = self.authorized("DELETE", &url, None).await?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(refusal(&response))
        }
    }
}

/// An id as one segment of a path: the ids the server makes are letters,
/// digits and hyphens.
pub(crate) fn path_segment(id: &str) -> Result<&str, CoreError> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(invalid("an id has 1 to 64 letters, digits and hyphens"));
    }
    Ok(id)
}

fn feeds_path(space: &str) -> Result<String, CoreError> {
    Ok(format!(
        "{}/{}{}",
        feed_paths::SPACES,
        path_segment(space)?,
        feed_paths::FEEDS_SUFFIX
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_in_a_path_are_plain() {
        assert!(path_segment("0b9e-4C_1").is_ok());
        assert!(path_segment("../x").is_err());
        assert!(path_segment("").is_err());
        assert_eq!(
            feeds_path("abc").unwrap(),
            "/v1/spaces/abc/feeds".to_owned()
        );
    }

    #[test]
    fn the_zone_must_be_known() {
        assert!(zone_of("Europe/Berlin").is_ok());
        assert!(zone_of("Mars/Olympus").is_err());
    }
}
