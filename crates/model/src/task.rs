//! Chores: what is open of one, whose turn it is, and what its completions
//! earn.
//!
//! A chore is a [`Schedule`] and the completions made of it. The rules that
//! say which day a repeating chore is due live in [`crate::repeat`]; this
//! module adds what a household makes of them: a chore can be paused, a
//! completion can wait for an adult to confirm it, the turn can pass from
//! person to person, and two phones that complete the same occurrence while
//! apart are one completion.
//!
//! Like the rest of the crate it reads no clock: "today" is a parameter.

use std::collections::{BTreeMap, BTreeSet};

use crate::day::Day;
use crate::repeat::{Repeat, Series, counts_for, next_due, open_on};

/// When a chore falls due.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Schedule {
    /// The first (or only) day it is due; `None`: whenever, until it is
    /// done. A chore without a day does not repeat.
    pub day: Option<Day>,
    pub repeat: Repeat,
    /// Nothing is due before this day.
    pub paused_until: Option<Day>,
}

impl Schedule {
    fn series(&self) -> Option<Series> {
        self.day.map(|day| Series::new(day, self.repeat.clone()))
    }

    fn paused(&self, today: Day) -> bool {
        self.paused_until.is_some_and(|until| today < until)
    }
}

/// One completion of a chore, as far as the rules need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    pub id: String,
    pub by: String,
    /// When it was made, in milliseconds.
    pub at: i64,
    /// The due day it counts for; `None` for a chore without a day.
    pub day: Option<Day>,
    /// Taken off the list without doing it: it counts as done, earns nothing.
    pub skipped: bool,
    /// An adult refused it: it counts for nothing, the chore is open again.
    pub refused: bool,
    /// It waits for an adult to confirm it.
    pub pending: bool,
}

/// What a chore is, as the lists show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Overdue,
    Today,
    /// Open with no day.
    Whenever,
    /// Done, and an adult has yet to confirm it.
    Waiting,
    Upcoming,
    /// Nothing is left to do.
    Done,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub state: Standing,
    /// The day the open or the next occurrence is due.
    pub due: Option<Day>,
    /// Days from today to `due`; negative once it is overdue.
    pub days_left: Option<i64>,
    /// Whether a completion is wanted now.
    pub open: bool,
    /// The day a completion made now counts for; `None` without a day. Also
    /// set for an upcoming chore, which may be done early: it counts for the
    /// next due day (for one after which the count restarts: for today).
    pub counts_for: Option<Day>,
    /// The occurrence that steps are ticked for: it changes when the chore
    /// is done, so the steps of a repeating chore start again by themselves.
    pub occurrence: Option<Day>,
}

fn newest<'a>(
    completions: impl Iterator<Item = &'a Completion>,
    keep: impl Fn(&Completion) -> bool,
) -> Option<&'a Completion> {
    completions
        .filter(|c| keep(c))
        .max_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)))
}

/// What is open of a chore on `today`.
///
/// Missed occurrences do not pile up (see [`open_on`]). Completions that
/// were refused do not count; skipped ones do. A pending completion counts
/// as done, and the chore shows as [`Standing::Waiting`] while the newest
/// completion is pending and nothing is open again.
pub fn status(schedule: &Schedule, completions: &[Completion], today: Day) -> Status {
    let pending =
        newest(completions.iter(), |c| !c.refused).is_some_and(|c| c.pending && !c.skipped);
    let paused = schedule.paused(today);
    let Some(series) = schedule.series() else {
        let done = completions.iter().any(|c| !c.refused);
        let (state, open) = match (done, paused) {
            (true, _) => (
                if pending {
                    Standing::Waiting
                } else {
                    Standing::Done
                },
                false,
            ),
            (false, true) => (Standing::Paused, false),
            (false, false) => (Standing::Whenever, true),
        };
        return Status {
            state,
            due: None,
            days_left: None,
            open,
            counts_for: None,
            occurrence: None,
        };
    };
    let last = last_counted(completions);
    let open = open_on(&series, last, today);
    let next = next_due(&series, last);
    let (state, is_open) = match (open, next) {
        (Some(_), _) if paused => (Standing::Paused, false),
        (Some(due), _) if due.overdue_days > 0 => (Standing::Overdue, true),
        (Some(_), _) => (Standing::Today, true),
        (None, Some(_)) if pending => (Standing::Waiting, false),
        (None, Some(_)) if paused => (Standing::Paused, false),
        (None, Some(_)) => (Standing::Upcoming, false),
        (None, None) if pending => (Standing::Waiting, false),
        (None, None) => (Standing::Done, false),
    };
    let counts = (is_open || state == Standing::Upcoming)
        .then(|| counts_for(&series, last, today))
        .flatten();
    let due = open.map(|open| open.day).or(next);
    Status {
        state,
        due,
        days_left: due.map(|due| due.days_since(today)),
        open: is_open && counts.is_some(),
        counts_for: counts,
        occurrence: due.or(schedule.day),
    }
}

/// The greatest day any completion counts for, refused ones apart.
pub fn last_counted(completions: &[Completion]) -> Option<Day> {
    completions
        .iter()
        .filter(|c| !c.refused)
        .filter_map(|c| c.day)
        .max()
}

/// The next days the chore is due, the open one first: for a forecast.
/// A chore after which the next one is counted from the day it is done is
/// taken to be done on the day it is due.
pub fn upcoming(
    schedule: &Schedule,
    completions: &[Completion],
    today: Day,
    count: usize,
) -> Vec<Day> {
    let Some(series) = schedule.series() else {
        return Vec::new();
    };
    let last = last_counted(completions);
    let Some(mut at) = open_on(&series, last, today)
        .map(|open| open.day)
        .or_else(|| next_due(&series, last))
    else {
        return Vec::new();
    };
    let mut days = Vec::new();
    while days.len() < count {
        days.push(at);
        let following = match &series.repeat {
            Repeat::Never => None,
            Repeat::AfterDone { days } if series.repeat.check().is_ok() => {
                at.plus_days(i64::from(*days))
            }
            _ => at
                .plus_days(1)
                .and_then(|after| series.first_on_or_after(after)),
        };
        match following {
            Some(day) => at = day,
            None => break,
        }
    }
    days
}

/// Whose turn it is: the person after `last` in `who`, or the first; away
/// people are passed over. If all are away, it is as if nobody were.
/// `None` for an empty list.
pub fn turn<'a>(
    who: &'a [String],
    last: Option<&str>,
    away: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    let count = who.len();
    if count == 0 {
        return None;
    }
    let start = last
        .and_then(|last| who.iter().position(|person| person == last))
        .map_or(0, |at| (at + 1) % count);
    (0..count)
        .map(|step| who[(start + step) % count].as_str())
        .find(|person| !away(person))
        .or(Some(who[start].as_str()))
}

/// Who did the chore last: not skipped, not refused, and one of `who`.
pub fn last_doer<'a>(completions: &'a [Completion], who: &[String]) -> Option<&'a str> {
    newest(completions.iter(), |c| {
        !c.skipped && !c.refused && who.contains(&c.by)
    })
    .map(|c| c.by.as_str())
}

/// The completions that count: of several for one due day, which two
/// phones made while apart, the earliest (then the smallest id) alone.
/// Chores without a day count every completion. Skipped and refused ones
/// never count. Pending ones do: they count once confirmed.
pub fn counted(completions: &[Completion]) -> BTreeSet<&str> {
    let mut counted = BTreeSet::new();
    let mut by_day: BTreeMap<Day, &Completion> = BTreeMap::new();
    for completion in completions.iter().filter(|c| !c.skipped && !c.refused) {
        match completion.day {
            None => {
                counted.insert(completion.id.as_str());
            }
            Some(day) => {
                by_day
                    .entry(day)
                    .and_modify(|best| {
                        if (completion.at, &completion.id) < (best.at, &best.id) {
                            *best = completion;
                        }
                    })
                    .or_insert(completion);
            }
        }
    }
    counted.extend(by_day.values().map(|c| c.id.as_str()));
    counted
}

/// Whether `day` is one of the last `days` days up to and including `today`.
pub fn within(today: Day, day: Day, days: i64) -> bool {
    (0..days).contains(&today.days_since(day))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> Day {
        s.parse().unwrap()
    }

    fn done(id: &str, by: &str, at: i64, day: Option<&str>) -> Completion {
        Completion {
            id: id.to_owned(),
            by: by.to_owned(),
            at,
            day: day.map(d),
            skipped: false,
            refused: false,
            pending: false,
        }
    }

    fn done_for(id: &str, day: &str) -> Completion {
        done(id, "x", 1, Some(day))
    }

    fn weekly(start: &str) -> Schedule {
        Schedule {
            day: Some(d(start)),
            repeat: Repeat::Weeks {
                every: 1,
                on: Vec::new(),
            },
            paused_until: None,
        }
    }

    fn people(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_chore_is_upcoming_then_today_then_overdue() {
        let schedule = weekly("2026-12-21");
        let early = status(&schedule, &[], d("2026-12-19"));
        assert_eq!(early.state, Standing::Upcoming);
        assert_eq!(early.days_left, Some(2));
        assert!(!early.open);
        let now = status(&schedule, &[], d("2026-12-21"));
        assert_eq!((now.state, now.days_left), (Standing::Today, Some(0)));
        assert_eq!(now.counts_for, Some(d("2026-12-21")));
        let late = status(&schedule, &[], d("2026-12-23"));
        assert_eq!((late.state, late.days_left), (Standing::Overdue, Some(-2)));
    }

    #[test]
    fn an_upcoming_chore_counts_for_its_next_day_but_is_not_open() {
        let early = status(&weekly("2026-12-21"), &[], d("2026-12-19"));
        assert!(!early.open);
        assert_eq!(early.counts_for, Some(d("2026-12-21")));
        // Done on the 21st, the next one is the 28th.
        let counted = [done_for("a", "2026-12-21")];
        let next = status(&weekly("2026-12-21"), &counted, d("2026-12-22"));
        assert_eq!(next.counts_for, Some(d("2026-12-28")));
        // Counted from the day it is done: early means from today.
        let after = Schedule {
            day: Some(d("2026-12-21")),
            repeat: Repeat::AfterDone { days: 3 },
            paused_until: None,
        };
        let finished = [done_for("a", "2026-12-21")];
        let waiting = status(&after, &finished, d("2026-12-22"));
        assert_eq!(waiting.state, Standing::Upcoming);
        assert_eq!(waiting.counts_for, Some(d("2026-12-22")));
        // Nothing may be done for what is finished, waits or is paused.
        let once = Schedule {
            day: Some(d("2026-12-21")),
            ..Schedule::default()
        };
        let over = status(
            &once,
            &[done("a", "x", 1, Some("2026-12-21"))],
            d("2026-12-19"),
        );
        assert_eq!((over.state, over.counts_for), (Standing::Done, None));
        let paused = Schedule {
            paused_until: Some(d("2027-01-01")),
            ..weekly("2026-12-21")
        };
        assert_eq!(status(&paused, &[], d("2026-12-19")).counts_for, None);
    }

    #[test]
    fn missed_occurrences_do_not_pile_up() {
        let schedule = weekly("2026-12-01");
        let late = status(&schedule, &[], d("2026-12-24"));
        // Of the 1st, 8th, 15th and 22nd only the latest is open.
        assert_eq!(late.due, Some(d("2026-12-22")));
        assert_eq!(late.days_left, Some(-2));
        let after = status(
            &schedule,
            &[done("a", "x", 1, Some("2026-12-22"))],
            d("2026-12-24"),
        );
        assert_eq!(after.state, Standing::Upcoming);
        assert_eq!(after.due, Some(d("2026-12-29")));
    }

    #[test]
    fn a_chore_without_a_day_is_open_until_it_is_done() {
        let schedule = Schedule::default();
        let open = status(&schedule, &[], d("2026-12-24"));
        assert_eq!(open.state, Standing::Whenever);
        assert!(open.open);
        assert_eq!(open.counts_for, None);
        let finished = status(&schedule, &[done("a", "x", 1, None)], d("2026-12-24"));
        assert_eq!(finished.state, Standing::Done);
        assert!(!finished.open);
    }

    #[test]
    fn a_chore_after_which_the_next_counts_from_the_day_it_was_done() {
        let schedule = Schedule {
            day: Some(d("2026-12-01")),
            repeat: Repeat::AfterDone { days: 10 },
            paused_until: None,
        };
        let first = status(&schedule, &[], d("2026-12-05"));
        assert_eq!(first.state, Standing::Overdue);
        assert_eq!(first.counts_for, Some(d("2026-12-05")));
        let after = status(
            &schedule,
            &[done("a", "x", 1, Some("2026-12-05"))],
            d("2026-12-06"),
        );
        assert_eq!(
            (after.state, after.due),
            (Standing::Upcoming, Some(d("2026-12-15")))
        );
    }

    #[test]
    fn a_paused_chore_is_not_due_until_the_day_it_wakes() {
        let mut schedule = weekly("2026-12-21");
        schedule.paused_until = Some(d("2026-12-30"));
        let paused = status(&schedule, &[], d("2026-12-24"));
        assert_eq!(paused.state, Standing::Paused);
        assert!(!paused.open);
        let awake = status(&schedule, &[], d("2026-12-30"));
        assert_eq!(awake.state, Standing::Overdue);
        assert!(awake.open);
    }

    #[test]
    fn a_pending_completion_counts_as_done_but_waits_and_a_refusal_reopens() {
        let schedule = weekly("2026-12-21");
        let mut pending = done("a", "x", 1, Some("2026-12-21"));
        pending.pending = true;
        let waiting = status(&schedule, std::slice::from_ref(&pending), d("2026-12-22"));
        assert_eq!(waiting.state, Standing::Waiting);
        assert!(!waiting.open);
        pending.refused = true;
        pending.pending = false;
        let reopened = status(&schedule, &[pending], d("2026-12-22"));
        assert_eq!(reopened.state, Standing::Overdue);
        assert!(reopened.open);
    }

    #[test]
    fn a_new_occurrence_hides_an_old_waiting_completion() {
        let schedule = weekly("2026-12-14");
        let mut pending = done("a", "x", 1, Some("2026-12-14"));
        pending.pending = true;
        let next = status(&schedule, &[pending], d("2026-12-21"));
        assert_eq!(next.state, Standing::Today);
    }

    #[test]
    fn the_turn_passes_on_and_skips_those_who_are_away() {
        let who = people(&["ann", "ben", "cy"]);
        assert_eq!(turn(&who, None, |_| false), Some("ann"));
        assert_eq!(turn(&who, Some("ann"), |_| false), Some("ben"));
        assert_eq!(turn(&who, Some("cy"), |_| false), Some("ann"));
        assert_eq!(turn(&who, Some("ann"), |p| p == "ben"), Some("cy"));
        assert_eq!(turn(&who, Some("ann"), |_| true), Some("ben"));
        assert_eq!(turn(&[], None, |_| false), None);
        // Somebody who is no longer in the list starts the round again.
        assert_eq!(turn(&who, Some("zoe"), |_| false), Some("ann"));
    }

    #[test]
    fn the_last_doer_leaves_out_skipped_refused_and_strangers() {
        let who = people(&["ann", "ben"]);
        let mut skipped = done("c", "ben", 30, Some("2026-12-21"));
        skipped.skipped = true;
        let mut refused = done("d", "ben", 40, Some("2026-12-22"));
        refused.refused = true;
        let list = [
            done("a", "ann", 10, Some("2026-12-19")),
            done("b", "zoe", 20, Some("2026-12-20")),
            skipped,
            refused,
        ];
        assert_eq!(last_doer(&list, &who), Some("ann"));
    }

    #[test]
    fn two_completions_of_one_day_count_once_the_earliest() {
        let mut skipped = done("s", "x", 1, Some("2026-12-21"));
        skipped.skipped = true;
        let list = [
            done("b", "ben", 20, Some("2026-12-21")),
            done("a", "ann", 20, Some("2026-12-21")),
            done("c", "cy", 10, Some("2026-12-22")),
            done("d", "cy", 11, Some("2026-12-22")),
            skipped,
        ];
        let counted = counted(&list);
        assert_eq!(counted.into_iter().collect::<Vec<_>>(), ["a", "c"]);
    }

    #[test]
    fn completions_without_a_day_all_count() {
        let list = [done("a", "x", 1, None), done("b", "y", 2, None)];
        assert_eq!(counted(&list).len(), 2);
    }

    #[test]
    fn the_forecast_walks_the_occurrences_from_the_open_one() {
        let schedule = weekly("2026-12-07");
        let days = upcoming(&schedule, &[], d("2026-12-16"), 3);
        let shown: Vec<String> = days.iter().map(ToString::to_string).collect();
        assert_eq!(shown, ["2026-12-14", "2026-12-21", "2026-12-28"]);
        let once = Schedule {
            day: Some(d("2026-12-30")),
            ..Schedule::default()
        };
        assert_eq!(upcoming(&once, &[], d("2026-12-16"), 3), [d("2026-12-30")]);
        let after = Schedule {
            day: Some(d("2026-12-01")),
            repeat: Repeat::AfterDone { days: 5 },
            paused_until: None,
        };
        let shown: Vec<String> = upcoming(&after, &[], d("2026-12-03"), 3)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(shown, ["2026-12-01", "2026-12-06", "2026-12-11"]);
    }

    #[test]
    fn a_window_of_days_includes_today_and_excludes_the_future() {
        assert!(within(d("2026-12-24"), d("2026-12-24"), 7));
        assert!(within(d("2026-12-24"), d("2026-12-18"), 7));
        assert!(!within(d("2026-12-24"), d("2026-12-17"), 7));
        assert!(!within(d("2026-12-24"), d("2026-12-25"), 7));
    }
}
