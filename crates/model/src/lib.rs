//! Days, recurrence and calendar files.
//!
//! A [`Day`] is a calendar date with no zone, a [`Time`] a minute of the
//! day. A [`Series`] says on which days something repeats; an [`Event`] is
//! a series with times and a zone, and shows itself in the viewer's zone; a
//! [`Feed`] writes entries as an `.ics` file and [`read_calendar`] reads
//! the file of somebody else's calendar. [`read`] turns a typed line
//! such as `Zahnarzt morgen 15:30` into those parts, in German and English.
//!
//! Nothing here reads a clock, a file or the network: "today" is always a
//! parameter, so the phones and the server give the same answer and a test
//! can pin any date. Time zone data is bundled, so it works where the system
//! has none.

mod calendar;
pub mod cycle;
mod day;
mod event;
mod ics;
mod ics_read;
mod ics_rule;
pub mod migraine;
mod quick;
pub mod recipe;
mod repeat;
mod shop;
mod task;
mod taskrec;
mod typed;

pub use calendar::{
    ALL_DAY_REMIND_HOUR, Alarm, BIRTHDAY, BirthdayRecord, Born, EVENT, EventRecord,
    MAX_REMIND_MINUTES, MAX_REMINDERS, birthday_alarms, event_alarms, feed_entries, known_zone,
    last_day, local_day, local_ms, skip_field, utc_day,
};
pub use day::{Day, DayError, Time};
pub use event::{Event, EventError, MAX_EVENT_DAYS, Occurrence, Shown};
pub use ics::{Entry, Feed, When};
pub use ics_read::{
    MAX_EVENTS, MAX_FILE_BYTES, MAX_OCCURRENCES, OutsideCalendar, OutsideError, OutsideEvent,
    OutsideOccurrence, read_calendar,
};
pub use quick::{Amount, Found, Person, Quick, What, read, read_amount};
pub use repeat::{Due, MAX_EVERY, Repeat, RepeatError, Series, counts_for, next_due, open_on};
pub use shop::{OTHER, SECTIONS, guess_section, normalise};
pub use task::{
    Completion, Schedule, Standing, Status, counted, last_counted, last_doer, status, turn,
    upcoming, within,
};
pub use taskrec::{DONE, DoneRecord, MAX_POINTS, TASK, TaskDay, TaskRecord, task_days};
pub use typed::read_typed;
