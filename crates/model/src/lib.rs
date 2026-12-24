//! Days, recurrence and calendar files.
//!
//! A [`Day`] is a calendar date with no zone, a [`Time`] a minute of the
//! day. A [`Series`] says on which days something repeats; an [`Event`] is
//! a series with times and a zone, and shows itself in the viewer's zone; a
//! [`Feed`] writes entries as an `.ics` file.
//!
//! Nothing here reads a clock, a file or the network: "today" is always a
//! parameter, so the phones and the server give the same answer and a test
//! can pin any date. Time zone data is bundled, so it works where the system
//! has none.

mod day;
mod event;
mod ics;
mod repeat;

pub use day::{Day, DayError, Time};
pub use event::{Event, EventError, MAX_EVENT_DAYS, Occurrence, Shown};
pub use ics::{Entry, Feed, When};
pub use repeat::{Due, MAX_EVERY, Repeat, RepeatError, Series, counts_for, next_due, open_on};
