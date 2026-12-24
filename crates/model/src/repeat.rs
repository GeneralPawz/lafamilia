//! How things repeat, and when a repeating chore is due.
//!
//! A [`Series`] answers "on which days"; [`next_due`], [`counts_for`] and
//! [`open_on`] answer "what is open for this chore", given the last day that
//! was counted. Nothing iterates from the start to the asked range: every rule
//! jumps, so a start decades back costs the same as one last week.

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Value, json};

use crate::day::{Day, days_in_month};

/// The largest `every` that is read or built. Above it a value is a typo.
pub const MAX_EVERY: u32 = 1000;

/// A repeat rule. The JSON form is a contract, it is stored in records:
///
/// ```json
/// {"unit":"day","every":3}
/// {"unit":"week","every":1,"on":[1,4]}
/// {"unit":"month","every":1}
/// {"unit":"month_weekday","every":1}
/// {"unit":"year","every":1}
/// {"unit":"after_done","every":3}
/// ```
///
/// `Never` is `null`, an absent field, an empty string or `{}`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Never,
    /// Every `every` days from the start.
    Days { every: u32 },
    /// Every `every` weeks, on these ISO weekdays (1 Monday to 7 Sunday,
    /// sorted, unique). Empty means the start's weekday. Weeks are counted
    /// from the ISO week that holds the start.
    Weeks { every: u32, on: Vec<u8> },
    /// The start's day of the month, clamped to the month's end: the 31st is
    /// the 30th or 28th in short months and the 31st again later.
    Months { every: u32 },
    /// The start's nth weekday of the month; a 5th one means the last.
    MonthsWeekday { every: u32 },
    /// The start's day and month; 29 February is 28 February in common years.
    Years { every: u32 },
    /// `days` after the last completion. For tasks only.
    AfterDone { days: u32 },
}

/// Why a rule cannot be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RepeatError {
    #[error("`every` must be 1 to {MAX_EVERY}, got {0}")]
    Every(u32),
    #[error("weekdays must be sorted, unique and 1 (Monday) to 7 (Sunday)")]
    Weekdays,
}

impl Repeat {
    /// Building is strict: the rule is fit to be stored.
    pub fn check(&self) -> Result<(), RepeatError> {
        let every = match self {
            Self::Never => return Ok(()),
            Self::Days { every }
            | Self::Weeks { every, .. }
            | Self::Months { every }
            | Self::MonthsWeekday { every }
            | Self::Years { every } => *every,
            Self::AfterDone { days } => *days,
        };
        if !(1..=MAX_EVERY).contains(&every) {
            return Err(RepeatError::Every(every));
        }
        if let Self::Weeks { on, .. } = self
            && !(on.iter().all(|d| (1..=7).contains(d)) && on.windows(2).all(|w| w[0] < w[1]))
        {
            return Err(RepeatError::Weekdays);
        }
        Ok(())
    }

    /// Reading is lenient about the text, strict about the meaning: nothing,
    /// `null` and `{}` are `Never`; an unknown unit, an `every` of 0 or over
    /// [`MAX_EVERY`], or a bad weekday is `None`, which callers treat as
    /// `Never`. Weekdays are sorted and deduplicated.
    pub fn from_json(text: &str) -> Option<Self> {
        if text.trim().is_empty() {
            return Some(Self::Never);
        }
        Self::from_value(&serde_json::from_str(text).ok()?)
    }

    /// As [`Repeat::from_json`], from a parsed value.
    pub fn from_value(value: &Value) -> Option<Self> {
        let object = match value {
            Value::Null => return Some(Self::Never),
            Value::Object(o) if o.is_empty() => return Some(Self::Never),
            Value::Object(o) => o,
            _ => return None,
        };
        let every = u32::try_from(object.get("every")?.as_u64()?).ok()?;
        if !(1..=MAX_EVERY).contains(&every) {
            return None;
        }
        Some(match object.get("unit")?.as_str()? {
            "day" => Self::Days { every },
            "week" => {
                let mut on = match object.get("on") {
                    None | Some(Value::Null) => Vec::new(),
                    Some(list) => list
                        .as_array()?
                        .iter()
                        .map(|d| d.as_u64().and_then(|d| u8::try_from(d).ok()))
                        .collect::<Option<Vec<u8>>>()?,
                };
                if on.iter().any(|d| !(1..=7).contains(d)) {
                    return None;
                }
                on.sort_unstable();
                on.dedup();
                Self::Weeks { every, on }
            }
            "month" => Self::Months { every },
            "month_weekday" => Self::MonthsWeekday { every },
            "year" => Self::Years { every },
            "after_done" => Self::AfterDone { days: every },
            _ => return None,
        })
    }

    /// The JSON value stored in records; `Never` is `null`.
    pub fn to_value(&self) -> Value {
        match self {
            Self::Never => Value::Null,
            Self::Days { every } => json!({"unit": "day", "every": every}),
            Self::Weeks { every, on } if on.is_empty() => json!({"unit": "week", "every": every}),
            Self::Weeks { every, on } => json!({"unit": "week", "every": every, "on": on}),
            Self::Months { every } => json!({"unit": "month", "every": every}),
            Self::MonthsWeekday { every } => json!({"unit": "month_weekday", "every": every}),
            Self::Years { every } => json!({"unit": "year", "every": every}),
            Self::AfterDone { days } => json!({"unit": "after_done", "every": days}),
        }
    }

    pub fn to_json(&self) -> String {
        self.to_value().to_string()
    }
}

impl Serialize for Repeat {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_value().serialize(s)
    }
}

/// Lenient, like [`Repeat::from_value`]: what does not read is `Never`.
impl<'de> Deserialize<'de> for Repeat {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self::from_value(&Value::deserialize(d)?).unwrap_or_default())
    }
}

/// A rule laid on a start: the days something falls on.
///
/// A rule that fails [`Repeat::check`] is read as `Never`: the series is its
/// start only. Build with `check` first to refuse it instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    pub start: Day,
    pub repeat: Repeat,
    /// The last day an occurrence may fall on.
    pub until: Option<Day>,
    /// Occurrences that were taken out, by their series day.
    pub skipped: BTreeSet<Day>,
}

/// A rule reduced to what the jumping needs.
enum Shape {
    /// Only the start.
    Single,
    Days(i64),
    /// Week step and the sorted weekdays.
    Weeks(i64, Vec<u8>),
    /// Months between occurrences, and whether it is "nth weekday".
    Months(i64, bool),
}

impl Series {
    pub fn new(start: Day, repeat: Repeat) -> Self {
        Self {
            start,
            repeat,
            until: None,
            skipped: BTreeSet::new(),
        }
    }

    fn shape(&self) -> Shape {
        if self.repeat.check().is_err() {
            return Shape::Single;
        }
        match &self.repeat {
            Repeat::Never | Repeat::AfterDone { .. } => Shape::Single,
            Repeat::Days { every } => Shape::Days(i64::from(*every)),
            Repeat::Weeks { every, on } => {
                let on = if on.is_empty() {
                    vec![self.start.weekday()]
                } else {
                    on.clone()
                };
                Shape::Weeks(i64::from(*every), on)
            }
            Repeat::Months { every } => Shape::Months(i64::from(*every), false),
            Repeat::MonthsWeekday { every } => Shape::Months(i64::from(*every), true),
            Repeat::Years { every } => Shape::Months(i64::from(*every) * 12, false),
        }
    }

    /// The `k`th day of a month-counted rule; `k` 0 is the start.
    fn month_nth(&self, step: i64, by_weekday: bool, k: i64) -> Option<Day> {
        let index = self.start.month_index().checked_add(k.checked_mul(step)?)?;
        let year = i32::try_from(index.div_euclid(12)).ok()?;
        let month = u8::try_from(index.rem_euclid(12) + 1).ok()?;
        let length = days_in_month(year, month);
        if !by_weekday {
            return Day::new(year, month, self.start.day().min(length)).ok();
        }
        let weekday = self.start.weekday();
        let nth = (self.start.day() - 1) / 7 + 1;
        if nth == 5 {
            let last = Day::new(year, month, length).ok()?;
            last.plus_days(-i64::from((last.weekday() + 7 - weekday) % 7))
        } else {
            let first = Day::new(year, month, 1).ok()?;
            first.plus_days(i64::from((weekday + 7 - first.weekday()) % 7) + 7 * i64::from(nth - 1))
        }
    }

    /// The last `k` whose day is not after `d`, for `d` at or after the start.
    fn month_floor(&self, step: i64, by_weekday: bool, d: Day) -> i64 {
        let k = (d.month_index() - self.start.month_index()).div_euclid(step);
        match self.month_nth(step, by_weekday, k) {
            Some(day) if day <= d => k,
            _ => k - 1,
        }
    }

    /// The first day of the rule at or after `d`, ignoring `until` and `skipped`.
    fn next_candidate(&self, d: Day) -> Option<Day> {
        let d = d.max(self.start);
        match self.shape() {
            Shape::Single => (d == self.start).then_some(d),
            Shape::Days(every) => {
                let k = d.days_since(self.start).div_euclid(every)
                    + i64::from(d.days_since(self.start) % every != 0);
                self.start.plus_days(k * every)
            }
            Shape::Months(step, by_weekday) => {
                let k = self.month_floor(step, by_weekday, d);
                match self.month_nth(step, by_weekday, k) {
                    Some(day) if day >= d => Some(day),
                    _ => self.month_nth(step, by_weekday, k + 1),
                }
            }
            Shape::Weeks(every, on) => {
                let first_week = self.start.week_index();
                let week = d.week_index() - first_week;
                let block = week - week % every;
                if block == week
                    && let Some(w) = on.iter().find(|w| **w >= d.weekday())
                {
                    return d.plus_days(i64::from(*w) - i64::from(d.weekday()));
                }
                let monday = Day::week_monday(first_week + block + every)?;
                monday.plus_days(i64::from(on[0]) - 1)
            }
        }
    }

    /// The last day of the rule at or before `d`, ignoring `until` and `skipped`.
    fn prev_candidate(&self, d: Day) -> Option<Day> {
        if d < self.start {
            return None;
        }
        match self.shape() {
            Shape::Single => Some(self.start),
            Shape::Days(every) => {
                let k = d.days_since(self.start).div_euclid(every);
                self.start.plus_days(k * every)
            }
            Shape::Months(step, by_weekday) => {
                self.month_nth(step, by_weekday, self.month_floor(step, by_weekday, d))
            }
            Shape::Weeks(every, on) => {
                let first_week = self.start.week_index();
                let week = d.week_index() - first_week;
                let mut block = week - week % every;
                if block == week
                    && let Some(w) = on.iter().rev().find(|w| **w <= d.weekday())
                {
                    let day = d.plus_days(i64::from(*w) - i64::from(d.weekday()))?;
                    if day >= self.start {
                        return Some(day);
                    }
                }
                if block == week {
                    block -= every;
                }
                while block >= 0 {
                    let monday = Day::week_monday(first_week + block)?;
                    let day = monday.plus_days(i64::from(on[on.len() - 1]) - 1)?;
                    if day >= self.start {
                        return Some(day);
                    }
                    block -= every;
                }
                None
            }
        }
    }

    /// Every occurrence from `from` to `to`, both included, sorted. The cost
    /// is the number of occurrences, not the distance to the start. A rule
    /// that ends or an `AfterDone` rule has only what the start allows.
    pub fn occurrences(&self, from: Day, to: Day) -> Vec<Day> {
        let mut found = Vec::new();
        let mut at = from;
        while let Some(day) = self.next_candidate(at) {
            if day > to || self.until.is_some_and(|until| day > until) {
                break;
            }
            if !self.skipped.contains(&day) {
                found.push(day);
            }
            match day.plus_days(1) {
                Some(next) => at = next,
                None => break,
            }
        }
        found
    }

    /// The first occurrence on `day` or later.
    pub fn first_on_or_after(&self, day: Day) -> Option<Day> {
        let mut at = day;
        loop {
            let candidate = self.next_candidate(at)?;
            if self.until.is_some_and(|until| candidate > until) {
                return None;
            }
            if !self.skipped.contains(&candidate) {
                return Some(candidate);
            }
            at = candidate.plus_days(1)?;
        }
    }

    /// The last occurrence on `day` or earlier.
    pub fn last_on_or_before(&self, day: Day) -> Option<Day> {
        let mut at = self.until.map_or(day, |until| until.min(day));
        loop {
            let candidate = self.prev_candidate(at)?;
            if !self.skipped.contains(&candidate) {
                return Some(candidate);
            }
            at = candidate.plus_days(-1)?;
        }
    }
}

/// A chore that is open: the day it was due and how late it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    pub day: Day,
    /// Days from `day` to today; 0 on the day itself.
    pub overdue_days: i64,
}

/// The day the chore falls due next, given the last day that was *counted*
/// (see [`counts_for`]); `None` once nothing is left.
///
/// - `Never`: the start, until it is done.
/// - `AfterDone`: `days` after the last counted day, or the start.
/// - Fixed rules: the first occurrence after the last counted day.
pub fn next_due(series: &Series, last_counted: Option<Day>) -> Option<Day> {
    match (&series.repeat, last_counted) {
        (Repeat::Never, None) => Some(series.start),
        (Repeat::Never, Some(_)) => None,
        (Repeat::AfterDone { days }, Some(done)) if series.repeat.check().is_ok() => {
            let due = done.plus_days(i64::from(*days))?;
            series.until.is_none_or(|until| due <= until).then_some(due)
        }
        (Repeat::AfterDone { .. }, _) => series
            .until
            .is_none_or(|until| series.start <= until)
            .then_some(series.start),
        (_, None) => series.first_on_or_after(series.start),
        (_, Some(counted)) => series.first_on_or_after(counted.plus_days(1)?),
    }
}

/// Which day's occurrence a completion on `done_on` counts for.
///
/// For a fixed rule it is the latest occurrence not after `done_on` that is
/// still open (after `last_counted`): a chore done late counts for the day
/// it was due, however many were missed before. If there is none open, the
/// completion is early and counts for the next upcoming one. For `Never` it
/// is the start; for `AfterDone` the completion day itself, which the next
/// due day is counted from. `None` when nothing is left to count for.
pub fn counts_for(series: &Series, last_counted: Option<Day>, done_on: Day) -> Option<Day> {
    match &series.repeat {
        Repeat::Never => last_counted.is_none().then_some(series.start),
        Repeat::AfterDone { .. } if series.repeat.check().is_ok() => Some(done_on),
        _ => {
            if let Some(day) = series.last_on_or_before(done_on)
                && last_counted.is_none_or(|counted| day > counted)
            {
                return Some(day);
            }
            let after = last_counted.map_or(done_on, |counted| counted.max(done_on));
            series.first_on_or_after(after.plus_days(1)?)
        }
    }
}

/// What is open on `today`, or `None` if nothing is yet.
///
/// Missed occurrences do not pile up: of several missed, only the latest one
/// not after `today` is open, and its `overdue_days` count from that one.
pub fn open_on(series: &Series, last_counted: Option<Day>, today: Day) -> Option<Due> {
    let day = match &series.repeat {
        Repeat::Never | Repeat::AfterDone { .. } => next_due(series, last_counted)?,
        _ => {
            let latest = series.last_on_or_before(today)?;
            if last_counted.is_some_and(|counted| latest <= counted) {
                return None;
            }
            latest
        }
    };
    (day <= today).then(|| Due {
        day,
        overdue_days: today.days_since(day),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn d(s: &str) -> Day {
        s.parse().unwrap()
    }

    fn series(start: &str, repeat: Repeat) -> Series {
        Series::new(d(start), repeat)
    }

    fn days(list: &[Day]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    fn on(s: &Series, from: &str, to: &str) -> Vec<String> {
        days(&s.occurrences(d(from), d(to)))
    }

    #[test]
    fn json_forms_read_and_write_back() {
        for text in [
            r#"{"unit":"day","every":3}"#,
            r#"{"unit":"week","every":1,"on":[1,4]}"#,
            r#"{"unit":"week","every":2}"#,
            r#"{"unit":"month","every":1}"#,
            r#"{"unit":"month_weekday","every":1}"#,
            r#"{"unit":"year","every":1}"#,
            r#"{"unit":"after_done","every":3}"#,
        ] {
            let repeat = Repeat::from_json(text).unwrap();
            repeat.check().unwrap();
            let written: Value = serde_json::from_str(&repeat.to_json()).unwrap();
            assert_eq!(written, serde_json::from_str::<Value>(text).unwrap());
        }
        assert_eq!(Repeat::Never.to_json(), "null");
    }

    #[test]
    fn nothing_is_never() {
        for text in ["", "  ", "null", "{}"] {
            assert_eq!(Repeat::from_json(text), Some(Repeat::Never), "{text:?}");
        }
    }

    #[test]
    fn reading_refuses_what_means_nothing() {
        for text in [
            r#"{"unit":"fortnight","every":1}"#,
            r#"{"unit":"day","every":0}"#,
            r#"{"unit":"day","every":1001}"#,
            r#"{"unit":"day","every":-1}"#,
            r#"{"unit":"day"}"#,
            r#"{"every":2}"#,
            r#"{"unit":"week","every":1,"on":[0]}"#,
            r#"{"unit":"week","every":1,"on":[8]}"#,
            r#"{"unit":"week","every":1,"on":"mon"}"#,
            "[1]",
            "not json",
        ] {
            assert_eq!(Repeat::from_json(text), None, "{text}");
        }
    }

    #[test]
    fn weekdays_are_sorted_and_deduplicated_on_reading() {
        let repeat = Repeat::from_json(r#"{"unit":"week","every":1,"on":[4,1,4]}"#).unwrap();
        assert_eq!(
            repeat,
            Repeat::Weeks {
                every: 1,
                on: vec![1, 4]
            }
        );
    }

    #[test]
    fn building_is_strict() {
        assert_eq!(
            Repeat::Days { every: 0 }.check(),
            Err(RepeatError::Every(0))
        );
        assert_eq!(
            Repeat::Days { every: 1001 }.check(),
            Err(RepeatError::Every(1001))
        );
        assert_eq!(
            Repeat::AfterDone { days: 0 }.check(),
            Err(RepeatError::Every(0))
        );
        assert_eq!(
            Repeat::Weeks {
                every: 1,
                on: vec![4, 1]
            }
            .check(),
            Err(RepeatError::Weekdays)
        );
        assert_eq!(
            Repeat::Weeks {
                every: 1,
                on: vec![1, 1]
            }
            .check(),
            Err(RepeatError::Weekdays)
        );
        assert_eq!(
            Repeat::Weeks {
                every: 1,
                on: vec![8]
            }
            .check(),
            Err(RepeatError::Weekdays)
        );
        assert_eq!(Repeat::Days { every: 1000 }.check(), Ok(()));
    }

    #[test]
    fn serde_goes_through_the_lenient_reader() {
        let repeat: Repeat = serde_json::from_str(r#"{"unit":"day","every":2}"#).unwrap();
        assert_eq!(repeat, Repeat::Days { every: 2 });
        let junk: Repeat = serde_json::from_str(r#"{"unit":"x","every":2}"#).unwrap();
        assert_eq!(junk, Repeat::Never);
    }

    #[test]
    fn never_is_the_start_alone() {
        let s = series("2024-03-10", Repeat::Never);
        assert_eq!(on(&s, "2024-01-01", "2024-12-31"), ["2024-03-10"]);
        assert!(on(&s, "2024-03-11", "2024-12-31").is_empty());
    }

    #[test]
    fn every_third_day() {
        let s = series("2024-02-27", Repeat::Days { every: 3 });
        assert_eq!(
            on(&s, "2024-02-20", "2024-03-10"),
            [
                "2024-02-27",
                "2024-03-01",
                "2024-03-04",
                "2024-03-07",
                "2024-03-10"
            ]
        );
        assert_eq!(on(&s, "2024-03-02", "2024-03-03"), Vec::<String>::new());
    }

    #[test]
    fn weekly_defaults_to_the_weekday_of_the_start() {
        // 2024-05-06 is a Monday.
        let s = series(
            "2024-05-06",
            Repeat::Weeks {
                every: 1,
                on: vec![],
            },
        );
        assert_eq!(
            on(&s, "2024-05-01", "2024-05-27"),
            ["2024-05-06", "2024-05-13", "2024-05-20", "2024-05-27"]
        );
    }

    #[test]
    fn weekly_on_several_days_starts_at_the_first_match() {
        // Start on a Wednesday, rule on Monday and Thursday.
        let s = series(
            "2024-05-08",
            Repeat::Weeks {
                every: 1,
                on: vec![1, 4],
            },
        );
        assert_eq!(
            on(&s, "2024-05-01", "2024-05-20"),
            ["2024-05-09", "2024-05-13", "2024-05-16", "2024-05-20"]
        );
    }

    #[test]
    fn every_other_week_counts_from_the_week_of_the_start() {
        // Start Wednesday 2024-05-08: its week is week 0, so Monday of week 2 counts, week 1 does not.
        let s = series(
            "2024-05-08",
            Repeat::Weeks {
                every: 2,
                on: vec![1, 5],
            },
        );
        assert_eq!(
            on(&s, "2024-05-01", "2024-06-10"),
            [
                "2024-05-10",
                "2024-05-20",
                "2024-05-24",
                "2024-06-03",
                "2024-06-07"
            ]
        );
    }

    #[test]
    fn weeks_cross_the_new_year_by_iso_week() {
        // 2024-12-30 (Monday) starts ISO week 1 of 2025, which is week 1 of
        // the count: skipped when every other week; the week of 6 January is next.
        let s = series(
            "2024-12-26",
            Repeat::Weeks {
                every: 2,
                on: vec![1, 4],
            },
        );
        assert_eq!(
            on(&s, "2024-12-20", "2025-01-20"),
            ["2024-12-26", "2025-01-06", "2025-01-09", "2025-01-20"]
        );
        let s = series(
            "2024-12-26",
            Repeat::Weeks {
                every: 1,
                on: vec![1, 4],
            },
        );
        assert_eq!(
            on(&s, "2024-12-26", "2025-01-06"),
            ["2024-12-26", "2024-12-30", "2025-01-02", "2025-01-06"]
        );
    }

    #[test]
    fn monthly_clamps_to_the_month_end_and_comes_back() {
        let s = series("2023-01-31", Repeat::Months { every: 1 });
        assert_eq!(
            on(&s, "2023-01-01", "2023-06-30"),
            [
                "2023-01-31",
                "2023-02-28",
                "2023-03-31",
                "2023-04-30",
                "2023-05-31",
                "2023-06-30"
            ]
        );
        assert_eq!(on(&s, "2024-02-01", "2024-02-29"), ["2024-02-29"]);
    }

    #[test]
    fn monthly_every_three_months() {
        let s = series("2024-11-30", Repeat::Months { every: 3 });
        assert_eq!(
            on(&s, "2024-01-01", "2025-12-31"),
            [
                "2024-11-30",
                "2025-02-28",
                "2025-05-30",
                "2025-08-30",
                "2025-11-30"
            ]
        );
    }

    #[test]
    fn the_nth_weekday_of_the_month() {
        // 2024-05-09 is the 2nd Thursday.
        let s = series("2024-05-09", Repeat::MonthsWeekday { every: 1 });
        assert_eq!(
            on(&s, "2024-05-01", "2024-09-30"),
            [
                "2024-05-09",
                "2024-06-13",
                "2024-07-11",
                "2024-08-08",
                "2024-09-12"
            ]
        );
    }

    #[test]
    fn a_fifth_weekday_means_the_last() {
        // 2024-05-31 is the 5th Friday (and the last).
        let s = series("2024-05-31", Repeat::MonthsWeekday { every: 1 });
        assert_eq!(
            on(&s, "2024-05-01", "2024-09-30"),
            [
                "2024-05-31",
                "2024-06-28",
                "2024-07-26",
                "2024-08-30",
                "2024-09-27"
            ]
        );
    }

    #[test]
    fn yearly_moves_29_february_to_the_28th_and_back() {
        let s = series("2020-02-29", Repeat::Years { every: 1 });
        assert_eq!(
            on(&s, "2020-01-01", "2024-12-31"),
            [
                "2020-02-29",
                "2021-02-28",
                "2022-02-28",
                "2023-02-28",
                "2024-02-29"
            ]
        );
        let s = series("2020-02-29", Repeat::Years { every: 4 });
        assert_eq!(
            on(&s, "2020-01-01", "2030-12-31"),
            ["2020-02-29", "2024-02-29", "2028-02-29"]
        );
    }

    #[test]
    fn after_done_has_only_the_start_in_the_calendar() {
        let s = series("2024-03-10", Repeat::AfterDone { days: 3 });
        assert_eq!(on(&s, "2024-01-01", "2024-12-31"), ["2024-03-10"]);
    }

    #[test]
    fn until_is_included_and_ends_the_series() {
        let mut s = series("2024-05-01", Repeat::Days { every: 7 });
        s.until = Some(d("2024-05-15"));
        assert_eq!(
            on(&s, "2024-05-01", "2024-12-31"),
            ["2024-05-01", "2024-05-08", "2024-05-15"]
        );
        assert_eq!(s.first_on_or_after(d("2024-05-16")), None);
        assert_eq!(s.last_on_or_before(d("2025-01-01")), Some(d("2024-05-15")));
    }

    #[test]
    fn skipped_days_are_left_out_everywhere() {
        let mut s = series("2024-05-01", Repeat::Days { every: 7 });
        s.skipped = [d("2024-05-01"), d("2024-05-08"), d("2024-05-22")].into();
        assert_eq!(
            on(&s, "2024-05-01", "2024-05-31"),
            ["2024-05-15", "2024-05-29"]
        );
        assert_eq!(s.first_on_or_after(d("2024-05-01")), Some(d("2024-05-15")));
        assert_eq!(s.last_on_or_before(d("2024-05-28")), Some(d("2024-05-15")));
        assert_eq!(s.last_on_or_before(d("2024-05-10")), None);
    }

    #[test]
    fn a_start_decades_back_is_jumped_to() {
        let s = series("1990-01-31", Repeat::Months { every: 1 });
        assert_eq!(
            on(&s, "2026-02-01", "2026-03-31"),
            ["2026-02-28", "2026-03-31"]
        );
        let s = series(
            "1900-01-01",
            Repeat::Weeks {
                every: 3,
                on: vec![2, 6],
            },
        );
        assert_eq!(
            s.first_on_or_after(d("2026-12-24"))
                .map(|x| x.weekday())
                .map(|w| w == 2 || w == 6),
            Some(true)
        );
    }

    #[test]
    fn an_invalid_rule_is_only_its_start() {
        let s = series("2024-05-01", Repeat::Days { every: 0 });
        assert_eq!(on(&s, "2024-01-01", "2024-12-31"), ["2024-05-01"]);
    }

    #[test]
    fn first_and_last_for_a_day_before_the_start() {
        let s = series("2024-05-01", Repeat::Days { every: 2 });
        assert_eq!(s.first_on_or_after(d("2020-01-01")), Some(d("2024-05-01")));
        assert_eq!(s.last_on_or_before(d("2024-04-30")), None);
    }

    // The chore examples. A weekly chore on Mondays, starting 2024-05-06.
    fn weekly() -> Series {
        series(
            "2024-05-06",
            Repeat::Weeks {
                every: 1,
                on: vec![],
            },
        )
    }

    #[test]
    fn a_fresh_chore_is_due_on_its_start() {
        assert_eq!(next_due(&weekly(), None), Some(d("2024-05-06")));
        assert_eq!(open_on(&weekly(), None, d("2024-05-05")), None);
        assert_eq!(
            open_on(&weekly(), None, d("2024-05-06")),
            Some(Due {
                day: d("2024-05-06"),
                overdue_days: 0
            })
        );
    }

    #[test]
    fn missed_occurrences_do_not_pile_up() {
        // Nothing done for three Mondays: only the latest one is open, 2 days late on Wednesday.
        let due = open_on(&weekly(), Some(d("2024-05-06")), d("2024-05-29")).unwrap();
        assert_eq!(
            due,
            Due {
                day: d("2024-05-27"),
                overdue_days: 2
            }
        );
    }

    #[test]
    fn done_late_counts_for_the_day_it_was_due() {
        // Done on Wednesday the 22nd for Monday the 20th; nothing else is open, the next is the 27th.
        let counted = counts_for(&weekly(), Some(d("2024-05-13")), d("2024-05-22")).unwrap();
        assert_eq!(counted, d("2024-05-20"));
        assert_eq!(next_due(&weekly(), Some(counted)), Some(d("2024-05-27")));
        assert_eq!(open_on(&weekly(), Some(counted), d("2024-05-22")), None);
    }

    #[test]
    fn done_after_several_missed_counts_for_the_latest_only() {
        let counted = counts_for(&weekly(), Some(d("2024-05-06")), d("2024-05-29")).unwrap();
        assert_eq!(counted, d("2024-05-27"));
    }

    #[test]
    fn done_early_counts_for_the_next_upcoming() {
        // The 20th is already counted; doing it on the 23rd counts for the 27th.
        let counted = counts_for(&weekly(), Some(d("2024-05-20")), d("2024-05-23")).unwrap();
        assert_eq!(counted, d("2024-05-27"));
        // And done once more before then: the following one, nothing is counted twice.
        assert_eq!(
            counts_for(&weekly(), Some(counted), d("2024-05-24")),
            Some(d("2024-06-03"))
        );
        // Open nothing today, since the 27th is counted.
        assert_eq!(open_on(&weekly(), Some(counted), d("2024-05-28")), None);
    }

    #[test]
    fn done_before_the_first_occurrence_counts_for_the_start() {
        assert_eq!(
            counts_for(&weekly(), None, d("2024-05-01")),
            Some(d("2024-05-06"))
        );
    }

    #[test]
    fn a_one_off_task_is_done_once() {
        let s = series("2024-05-06", Repeat::Never);
        assert_eq!(counts_for(&s, None, d("2024-05-09")), Some(d("2024-05-06")));
        assert_eq!(next_due(&s, Some(d("2024-05-06"))), None);
        assert_eq!(open_on(&s, Some(d("2024-05-06")), d("2024-05-09")), None);
        assert_eq!(
            open_on(&s, None, d("2024-05-09")),
            Some(Due {
                day: d("2024-05-06"),
                overdue_days: 3
            })
        );
        assert_eq!(counts_for(&s, Some(d("2024-05-06")), d("2024-05-10")), None);
    }

    #[test]
    fn after_done_counts_from_the_completion() {
        let s = series("2024-05-06", Repeat::AfterDone { days: 10 });
        assert_eq!(next_due(&s, None), Some(d("2024-05-06")));
        assert_eq!(counts_for(&s, None, d("2024-05-09")), Some(d("2024-05-09")));
        assert_eq!(next_due(&s, Some(d("2024-05-09"))), Some(d("2024-05-19")));
        assert_eq!(open_on(&s, Some(d("2024-05-09")), d("2024-05-18")), None);
        assert_eq!(
            open_on(&s, Some(d("2024-05-09")), d("2024-05-21")),
            Some(Due {
                day: d("2024-05-19"),
                overdue_days: 2
            })
        );
    }

    #[test]
    fn a_chore_past_its_until_has_nothing_due() {
        let mut s = weekly();
        s.until = Some(d("2024-05-20"));
        assert_eq!(next_due(&s, Some(d("2024-05-20"))), None);
        assert_eq!(open_on(&s, Some(d("2024-05-20")), d("2024-06-30")), None);
        let mut a = series("2024-05-06", Repeat::AfterDone { days: 10 });
        a.until = Some(d("2024-05-10"));
        assert_eq!(next_due(&a, Some(d("2024-05-09"))), None);
    }

    fn arb_repeat() -> impl Strategy<Value = Repeat> {
        prop_oneof![
            Just(Repeat::Never),
            (1u32..40).prop_map(|every| Repeat::Days { every }),
            ((1u32..6), proptest::collection::btree_set(1u8..=7, 0..4)).prop_map(|(every, on)| {
                Repeat::Weeks {
                    every,
                    on: on.into_iter().collect(),
                }
            }),
            (1u32..15).prop_map(|every| Repeat::Months { every }),
            (1u32..15).prop_map(|every| Repeat::MonthsWeekday { every }),
            (1u32..6).prop_map(|every| Repeat::Years { every }),
            (1u32..20).prop_map(|days| Repeat::AfterDone { days }),
        ]
    }

    fn arb_day() -> impl Strategy<Value = Day> {
        (-3000i64..3000).prop_map(|n| Day::from_epoch_days(18_000 + n).unwrap())
    }

    fn arb_series() -> impl Strategy<Value = Series> {
        (
            arb_day(),
            arb_repeat(),
            proptest::option::of(arb_day()),
            proptest::collection::btree_set(arb_day(), 0..5),
        )
            .prop_map(|(start, repeat, until, skipped)| Series {
                start,
                repeat,
                until,
                skipped,
            })
    }

    proptest! {
        #[test]
        fn occurrences_are_sorted_unique_and_in_range(s in arb_series(), a in arb_day(), len in 0i64..800) {
            let b = a.plus_days(len).unwrap();
            let found = s.occurrences(a, b);
            prop_assert!(found.windows(2).all(|w| w[0] < w[1]));
            prop_assert!(found.iter().all(|x| *x >= a && *x <= b && *x >= s.start));
            prop_assert!(found.iter().all(|x| !s.skipped.contains(x) && s.until.is_none_or(|u| *x <= u)));
        }

        #[test]
        fn ranges_add_up(s in arb_series(), a in arb_day(), l1 in 0i64..400, l2 in 0i64..400) {
            let b = a.plus_days(l1).unwrap();
            let c = b.plus_days(l2 + 1).unwrap();
            let mut joined = s.occurrences(a, b);
            joined.extend(s.occurrences(b.plus_days(1).unwrap(), c));
            prop_assert_eq!(joined, s.occurrences(a, c));
        }

        #[test]
        fn first_and_last_agree_with_occurrences(s in arb_series(), a in arb_day()) {
            let window_end = a.plus_days(3000).unwrap();
            let after = s.occurrences(a, window_end);
            prop_assert_eq!(s.first_on_or_after(a).filter(|x| *x <= window_end), after.first().copied());
            let window_start = a.plus_days(-3000).unwrap();
            let before = s.occurrences(window_start, a);
            prop_assert_eq!(s.last_on_or_before(a).filter(|x| *x >= window_start), before.last().copied());
        }

        #[test]
        fn repeat_json_round_trips(r in arb_repeat()) {
            prop_assert!(r.check().is_ok());
            prop_assert_eq!(Repeat::from_json(&r.to_json()), Some(r));
        }

        #[test]
        fn a_counted_day_is_never_counted_again(s in arb_series(), done in arb_day()) {
            if let Some(first) = counts_for(&s, None, done)
                && let Some(second) = counts_for(&s, Some(first), done)
                && !matches!(s.repeat, Repeat::AfterDone { .. })
            {
                prop_assert!(second > first);
            }
        }
    }
}
