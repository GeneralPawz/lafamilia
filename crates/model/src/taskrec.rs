//! Task records, read out of a space, and the days they fall on.
//!
//! The phones and the server read a `task` and its `done`s the same way,
//! with the same lenience: a field that cannot be understood is as if it
//! were not there. [`task_days`] says on which days of a range a task shows
//! in a calendar; it is pure, so a feed and an agenda agree.
//!
//! The fields of a `task`: `name`, `note`, `room`, `day` (`""`: whenever),
//! `time` (`""` or `HH:MM`, the viewer's local), `repeat`, `paused_until`,
//! `who` (person ids, in turn order), `rotates`, `points`, `check`. Of a
//! `done`: `task`, `name` (the task's, when it was done), `by`, `at`, `day`
//! (the due day it counts for), `on` (the day it was made on), `points`,
//! `skipped`, `checked_by`, `refused`.

use std::collections::HashSet;

use lafamilia_sync::Record;
use serde_json::Value;

use crate::calendar::utc_day;
use crate::day::{Day, Time};
use crate::repeat::Repeat;
use crate::task::{Completion, Schedule, counted, last_doer, turn, upcoming};

/// The `kind` of a task record.
pub const TASK: &str = "task";
/// The `kind` of a completion record.
pub const DONE: &str = "done";
/// The most points a task is worth.
pub const MAX_POINTS: u32 = 100;
/// The most days ahead a forecast of a task goes, in occurrences.
const MAX_AHEAD: i64 = 500;

fn text(record: &Record, field: &str) -> Option<String> {
    record.get(field)?.as_str().map(str::to_owned)
}

fn flag(record: &Record, field: &str) -> bool {
    record.get(field).and_then(Value::as_bool).unwrap_or(false)
}

fn day_field(record: &Record, field: &str) -> Option<Day> {
    text(record, field)?.parse().ok()
}

fn count(record: &Record, field: &str) -> u32 {
    record
        .get(field)
        .and_then(Value::as_f64)
        .map_or(0, |value| value.clamp(0.0, f64::from(u32::MAX)) as u32)
}

fn millis(record: &Record) -> i64 {
    record
        .latest()
        .map_or(0, |stamp| i64::try_from(stamp.millis).unwrap_or(i64::MAX))
}

/// A task record, understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    pub id: String,
    pub name: String,
    pub note: String,
    pub room: Option<String>,
    pub time: Option<Time>,
    pub schedule: Schedule,
    pub who: Vec<String>,
    pub rotates: bool,
    pub points: u32,
    pub check: bool,
    /// When the record was last changed, UTC milliseconds.
    pub changed_ms: i64,
}

impl TaskRecord {
    /// The task of a record, or `None` when it is not a task.
    pub fn read(id: &str, record: &Record) -> Option<Self> {
        if text(record, "kind")? != TASK {
            return None;
        }
        let who = record
            .get("who")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|value| value.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id: id.to_owned(),
            name: text(record, "name").unwrap_or_default(),
            note: text(record, "note").unwrap_or_default(),
            room: text(record, "room").filter(|room| !room.is_empty()),
            time: text(record, "time").and_then(|time| time.parse().ok()),
            schedule: Schedule {
                day: day_field(record, "day"),
                repeat: record
                    .get("repeat")
                    .and_then(Repeat::from_value)
                    .unwrap_or_default(),
                paused_until: day_field(record, "paused_until"),
            },
            who,
            rotates: flag(record, "rotates"),
            points: count(record, "points").min(MAX_POINTS),
            check: flag(record, "check"),
            changed_ms: millis(record),
        })
    }

    /// Whether the turn passes between several people.
    pub fn rotating(&self) -> bool {
        self.rotates && self.who.len() > 1
    }
}

/// A completion record, understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoneRecord {
    pub id: String,
    pub task: String,
    /// The task's name when it was done; empty for older records.
    pub name: String,
    pub by: String,
    pub at: i64,
    pub day: Option<Day>,
    /// The day it was made on, by the phone's calendar.
    pub on: Day,
    pub points: u32,
    pub skipped: bool,
    pub checked_by: String,
    pub refused: bool,
    /// The name of the photo that shows it was done; empty: none.
    pub photo: String,
}

impl DoneRecord {
    /// The completion of a record, or `None` when it is not one or names
    /// no task.
    pub fn read(id: &str, record: &Record) -> Option<Self> {
        if text(record, "kind")? != DONE {
            return None;
        }
        let at = record
            .get("at")
            .and_then(Value::as_f64)
            .map_or(0, |at| at as i64);
        Some(Self {
            id: id.to_owned(),
            task: text(record, "task").filter(|task| !task.is_empty())?,
            name: text(record, "name").unwrap_or_default(),
            by: text(record, "by").unwrap_or_default(),
            at,
            day: day_field(record, "day"),
            on: day_field(record, "on").unwrap_or_else(|| utc_day(at).unwrap_or(Day::MIN)),
            points: count(record, "points"),
            skipped: flag(record, "skipped"),
            checked_by: text(record, "checked_by").unwrap_or_default(),
            refused: flag(record, "refused"),
            photo: text(record, "photo").unwrap_or_default(),
        })
    }

    /// Waits for an adult to confirm it, for a task that is `check`ed.
    pub fn pending(&self, check: bool) -> bool {
        check && !self.skipped && !self.refused && self.checked_by.is_empty()
    }

    pub fn completion(&self, check: bool) -> Completion {
        Completion {
            id: self.id.clone(),
            by: self.by.clone(),
            at: self.at,
            day: self.day,
            skipped: self.skipped,
            refused: self.refused,
            pending: self.pending(check),
        }
    }
}

/// One occurrence of a task, on the day a calendar shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDay {
    pub task: String,
    pub name: String,
    /// The day it shows on: when done, the day it was done; when open and
    /// overdue, today.
    pub day: Day,
    /// The due day of the occurrence, which names it.
    pub due: Day,
    /// The viewer's local time of day.
    pub time: Option<Time>,
    /// Whom it concerns: the one whose turn it is, where that is known,
    /// else who may do it. Empty: anybody.
    pub who: Vec<String>,
    pub done: bool,
    pub repeats: bool,
    pub changed_ms: i64,
}

impl TaskDay {
    /// Whether it concerns `person`.
    pub fn concerns(&self, person: &str) -> bool {
        self.who.is_empty() || self.who.iter().any(|who| who == person)
    }
}

/// The days of `from..=to` a task shows on, in no particular order.
///
/// A task with no day does not show, and a paused one has nothing open or
/// coming, only what was done. The open occurrence shows on its due day, or
/// on `today` when it is overdue; the coming ones on theirs, but of a task
/// that repeats a number of days after it was done only the next. What was
/// done shows on the day it was done, with `done` set. Whose turn it is
/// follows the rotation of a task that rotates, passing over those `away`
/// on the due day.
pub fn task_days(
    task: &TaskRecord,
    dones: &[DoneRecord],
    today: Day,
    from: Day,
    to: Day,
    away: impl Fn(&str, Day) -> bool,
) -> Vec<TaskDay> {
    let mut found = Vec::new();
    if task.schedule.day.is_none() {
        return found;
    }
    let completions: Vec<Completion> = dones.iter().map(|d| d.completion(task.check)).collect();
    let make = |day: Day, due: Day, who: Vec<String>, done: bool| TaskDay {
        task: task.id.clone(),
        name: task.name.clone(),
        day,
        due,
        time: task.time,
        who,
        done,
        repeats: task.schedule.repeat != Repeat::Never,
        changed_ms: task.changed_ms,
    };
    let counting: HashSet<&str> = counted(&completions).into_iter().collect();
    for done in dones.iter().filter(|d| counting.contains(d.id.as_str())) {
        if (from..=to).contains(&done.on) {
            found.push(make(
                done.on,
                done.day.unwrap_or(done.on),
                task.who.clone(),
                true,
            ));
        }
    }
    if task
        .schedule
        .paused_until
        .is_some_and(|until| today < until)
    {
        return found;
    }
    let count = match task.schedule.repeat {
        Repeat::AfterDone { .. } => 1,
        _ => to.days_since(today).clamp(0, MAX_AHEAD) as usize + 2,
    };
    let mut last = last_doer(&completions, &task.who);
    for due in upcoming(&task.schedule, &completions, today, count) {
        let who = if task.rotating() {
            let person = turn(&task.who, last, |person| away(person, due));
            last = person;
            person.map_or_else(|| task.who.clone(), |person| vec![person.to_owned()])
        } else {
            task.who.clone()
        };
        let day = due.max(today);
        if (from..=to).contains(&day) {
            found.push(make(day, due, who, false));
        }
    }
    found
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

    fn task(fields: &[(&str, Value)]) -> TaskRecord {
        let mut all = vec![("kind", json!("task")), ("name", json!("Müll"))];
        all.extend_from_slice(fields);
        TaskRecord::read("t1", &record(&all)).unwrap()
    }

    fn done(id: &str, by: &str, day: &str, on: &str) -> DoneRecord {
        DoneRecord::read(
            id,
            &record(&[
                ("kind", json!("done")),
                ("task", json!("t1")),
                ("by", json!(by)),
                ("at", json!(1_000)),
                ("day", json!(day)),
                ("on", json!(on)),
            ]),
        )
        .unwrap()
    }

    fn weekly() -> Value {
        json!({"unit": "week", "every": 1})
    }

    fn shown(days: &[TaskDay]) -> Vec<(String, String, bool)> {
        let mut list: Vec<_> = days
            .iter()
            .map(|t| (t.day.to_string(), t.due.to_string(), t.done))
            .collect();
        list.sort();
        list
    }

    fn none(_: &str, _: Day) -> bool {
        false
    }

    #[test]
    fn records_are_read_leniently_and_by_kind() {
        let t = task(&[
            ("time", json!("17:00")),
            ("points", json!(500)),
            ("day", json!("x")),
        ]);
        assert_eq!(t.time, Some(Time::new(17, 0).unwrap()));
        assert_eq!((t.points, t.schedule.day), (MAX_POINTS, None));
        assert!(TaskRecord::read("x", &record(&[("kind", json!("event"))])).is_none());
        assert!(DoneRecord::read("x", &record(&[("kind", json!("done"))])).is_none());
        let old = done("a", "rosa", "2026-12-21", "2026-12-21");
        assert_eq!((old.name.as_str(), old.on), ("", d("2026-12-21")));
    }

    #[test]
    fn open_overdue_and_coming_occurrences_show() {
        let t = task(&[("day", json!("2026-12-14")), ("repeat", weekly())]);
        // Overdue (the 21st) moves to today; the 28th is on its own day.
        let days = task_days(
            &t,
            &[],
            d("2026-12-23"),
            d("2026-12-20"),
            d("2026-12-31"),
            none,
        );
        assert_eq!(
            shown(&days),
            [
                ("2026-12-23".to_owned(), "2026-12-21".to_owned(), false),
                ("2026-12-28".to_owned(), "2026-12-28".to_owned(), false),
            ]
        );
        let narrow = task_days(
            &t,
            &[],
            d("2026-12-23"),
            d("2026-12-24"),
            d("2026-12-27"),
            none,
        );
        assert!(narrow.is_empty());
    }

    #[test]
    fn done_shows_where_it_was_done_and_after_done_only_the_next() {
        let t = task(&[("day", json!("2026-12-21")), ("repeat", weekly())]);
        let dones = [done("a", "rosa", "2026-12-21", "2026-12-20")];
        let days = task_days(
            &t,
            &dones,
            d("2026-12-22"),
            d("2026-12-01"),
            d("2026-12-31"),
            none,
        );
        assert_eq!(
            shown(&days),
            [
                ("2026-12-20".to_owned(), "2026-12-21".to_owned(), true),
                ("2026-12-28".to_owned(), "2026-12-28".to_owned(), false),
            ]
        );
        let after = task(&[
            ("day", json!("2026-12-21")),
            ("repeat", json!({"unit": "after_done", "every": 3})),
        ]);
        let days = task_days(
            &after,
            &[],
            d("2026-12-22"),
            d("2026-12-01"),
            d("2027-03-31"),
            none,
        );
        assert_eq!(days.len(), 1);
    }

    #[test]
    fn paused_and_dayless_tasks_show_nothing_ahead() {
        let t = task(&[
            ("day", json!("2026-12-21")),
            ("repeat", weekly()),
            ("paused_until", json!("2027-01-10")),
        ]);
        let range = (d("2026-12-01"), d("2026-12-31"));
        assert!(task_days(&t, &[], d("2026-12-23"), range.0, range.1, none).is_empty());
        let dayless = task(&[]);
        assert!(task_days(&dayless, &[], d("2026-12-23"), range.0, range.1, none).is_empty());
    }

    #[test]
    fn the_turn_rotates_through_the_forecast_and_skips_the_away() {
        let t = task(&[
            ("day", json!("2026-12-21")),
            ("repeat", weekly()),
            ("who", json!(["ada", "bo", "cy"])),
            ("rotates", json!(true)),
        ]);
        let dones = [done("a", "ada", "2026-12-14", "2026-12-14")];
        let away = |person: &str, day: Day| person == "cy" && day == d("2026-12-28");
        let days = task_days(
            &t,
            &dones,
            d("2026-12-22"),
            d("2026-12-14"),
            d("2027-01-04"),
            away,
        );
        let mut turns: Vec<_> = days
            .iter()
            .filter(|t| !t.done)
            .map(|t| (t.due.to_string(), t.who.clone()))
            .collect();
        turns.sort();
        assert_eq!(
            turns,
            [
                ("2026-12-21".to_owned(), vec!["bo".to_owned()]),
                ("2026-12-28".to_owned(), vec!["ada".to_owned()]),
                ("2027-01-04".to_owned(), vec!["bo".to_owned()]),
            ]
        );
        assert!(days.iter().find(|t| t.done).unwrap().concerns("ada"));
    }
}
