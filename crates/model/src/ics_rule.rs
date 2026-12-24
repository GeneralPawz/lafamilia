//! The `RRULE` of an outside calendar: which days a rule produces.
//!
//! Only what calendars in the wild use is understood: `FREQ` daily, weekly,
//! monthly and yearly, with `INTERVAL`, `COUNT`, `UNTIL`, `BYDAY` (with an
//! ordinal for monthly and yearly rules), `BYMONTHDAY`, `BYMONTH` and
//! `WKST`. Anything else makes [`Rule::parse`] say `None`, and the caller
//! shows the first occurrence only, rather than guess at the rest.
//!
//! Producing days is bounded: the caller hands in a budget of steps that
//! every period costs one of, so a rule that never matches (`31 February`)
//! or reaches back to year 1 ends instead of looping.

use crate::day::{Day, Time, days_in_month};
use crate::ics_read::Stamp;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Freq {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

/// A weekday of `BYDAY`: ISO number (1 Monday to 7 Sunday), with the nth
/// one of the month when there is an ordinal (negative counts from the
/// end).
type ByDay = (Option<i8>, u8);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    freq: Freq,
    interval: u32,
    count: Option<u32>,
    pub(crate) until: Option<Stamp>,
    by_day: Vec<ByDay>,
    by_month_day: Vec<i8>,
    by_month: Vec<u8>,
    /// The weekday a week starts on, ISO.
    wkst: u8,
}

/// Which days of a series are wanted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Window {
    pub(crate) first: Day,
    pub(crate) last: Day,
    /// Where the series ends, in its own zone: a day, and the time of day
    /// when `UNTIL` has one.
    pub(crate) until: Option<(Day, Option<Time>)>,
    /// The time of day of the occurrences, to compare with `until` on its
    /// last day.
    pub(crate) time: Option<Time>,
    /// At most this many days are returned.
    pub(crate) most: usize,
}

/// The days of one period (a day, a week, a month or a year of the rule),
/// and where it begins.
struct Period {
    begin: Day,
    days: Vec<Day>,
}

const WEEKDAYS: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

fn weekday(code: &str) -> Option<u8> {
    let at = WEEKDAYS.iter().position(|d| d.eq_ignore_ascii_case(code))?;
    u8::try_from(at + 1).ok()
}

fn by_day(part: &str) -> Option<ByDay> {
    let part = part.trim();
    let split = part
        .len()
        .checked_sub(2)
        .filter(|i| part.is_char_boundary(*i))?;
    let (ordinal, code) = part.split_at(split);
    let ordinal = match ordinal {
        "" => None,
        number => {
            let n: i8 = number.parse().ok()?;
            if n == 0 || n.unsigned_abs() > 53 {
                return None;
            }
            Some(n)
        }
    };
    Some((ordinal, weekday(code)?))
}

fn numbers<T: std::str::FromStr>(list: &str) -> Option<Vec<T>> {
    list.split(',').map(|n| n.trim().parse().ok()).collect()
}

impl Rule {
    /// The rule, or `None` when it uses something this reader does not
    /// understand. `stamp` reads the `UNTIL` value.
    pub(crate) fn parse(value: &str, stamp: impl Fn(&str) -> Option<Stamp>) -> Option<Self> {
        let mut rule = Self {
            freq: Freq::Daily,
            interval: 1,
            count: None,
            until: None,
            by_day: Vec::new(),
            by_month_day: Vec::new(),
            by_month: Vec::new(),
            wkst: 1,
        };
        let mut freq = None;
        for part in value.split(';').filter(|p| !p.trim().is_empty()) {
            let (key, val) = part.split_once('=')?;
            let val = val.trim();
            match key.trim().to_ascii_uppercase().as_str() {
                "FREQ" => {
                    freq = Some(match val.to_ascii_uppercase().as_str() {
                        "DAILY" => Freq::Daily,
                        "WEEKLY" => Freq::Weekly,
                        "MONTHLY" => Freq::Monthly,
                        "YEARLY" => Freq::Yearly,
                        _ => return None,
                    });
                }
                "INTERVAL" => {
                    rule.interval = val.parse().ok().filter(|n| (1..=10_000).contains(n))?;
                }
                "COUNT" => rule.count = Some(val.parse().ok().filter(|n| *n >= 1)?),
                "UNTIL" => rule.until = Some(stamp(val)?),
                "BYDAY" => {
                    rule.by_day = val.split(',').map(by_day).collect::<Option<_>>()?;
                }
                "BYMONTHDAY" => {
                    let days: Vec<i8> = numbers(val)?;
                    if days.iter().any(|d| *d == 0 || d.unsigned_abs() > 31) {
                        return None;
                    }
                    rule.by_month_day = days;
                }
                "BYMONTH" => {
                    let months: Vec<u8> = numbers(val)?;
                    if months.iter().any(|m| !(1..=12).contains(m)) {
                        return None;
                    }
                    rule.by_month = months;
                }
                "WKST" => rule.wkst = weekday(val)?,
                _ => return None,
            }
        }
        rule.freq = freq?;
        let ordinals = rule.by_day.iter().any(|(ordinal, _)| ordinal.is_some());
        let ordinals_fit = match rule.freq {
            Freq::Daily | Freq::Weekly => false,
            Freq::Monthly => true,
            Freq::Yearly => !rule.by_month.is_empty(),
        };
        if ordinals && !ordinals_fit {
            return None;
        }
        rule.by_month.sort_unstable();
        rule.by_month.dedup();
        Some(rule)
    }

    fn month_ok(&self, day: Day) -> bool {
        self.by_month.is_empty() || self.by_month.contains(&day.month())
    }

    fn month_day_ok(&self, day: Day) -> bool {
        let last = i16::from(days_in_month(day.year(), day.month()));
        self.by_month_day.is_empty()
            || self.by_month_day.iter().any(|d| {
                let at = if *d > 0 {
                    i16::from(*d)
                } else {
                    last + 1 + i16::from(*d)
                };
                at == i16::from(day.day())
            })
    }

    /// Whether `day` is the weekday of a `BYDAY` entry, the ordinal counted
    /// in its month.
    fn by_day_ok(&self, day: Day) -> bool {
        self.by_day.is_empty() || self.by_day.iter().any(|entry| in_month(*entry, day))
    }

    /// The first day of the week of `day`.
    fn week_start(&self, day: Day) -> Option<Day> {
        let back = (i64::from(day.weekday()) - i64::from(self.wkst)).rem_euclid(7);
        day.plus_days(-back)
    }

    /// The days of a month the rule picks, ascending.
    fn month_days(&self, start: Day, year: i32, month: u8) -> Vec<Day> {
        if !self.by_month.is_empty() && !self.by_month.contains(&month) {
            return Vec::new();
        }
        let last = days_in_month(year, month);
        let mut days: Vec<Day> = if self.by_month_day.is_empty() && self.by_day.is_empty() {
            // The day of the start; a month that has no such day has no
            // occurrence.
            vec![start.day()]
        } else {
            (1..=last).collect()
        }
        .into_iter()
        .filter_map(|d| Day::new(year, month, d).ok())
        .filter(|d| self.month_day_ok(*d) && self.by_day_ok(*d))
        .collect();
        days.sort_unstable();
        days
    }

    fn period(&self, start: Day, k: i64) -> Option<Period> {
        let step = k.checked_mul(i64::from(self.interval))?;
        match self.freq {
            Freq::Daily => {
                let day = start.plus_days(step)?;
                let ok = self.month_ok(day) && self.month_day_ok(day) && self.by_day_ok(day);
                Some(Period {
                    begin: day,
                    days: if ok { vec![day] } else { Vec::new() },
                })
            }
            Freq::Weekly => {
                let begin = self.week_start(start)?.plus_days(step.checked_mul(7)?)?;
                let mut days: Vec<Day> = if self.by_day.is_empty() {
                    let at = (i64::from(start.weekday()) - i64::from(self.wkst)).rem_euclid(7);
                    begin.plus_days(at).into_iter().collect()
                } else {
                    self.by_day
                        .iter()
                        .filter_map(|(_, wd)| {
                            let at = (i64::from(*wd) - i64::from(self.wkst)).rem_euclid(7);
                            begin.plus_days(at)
                        })
                        .collect()
                };
                days.retain(|d| self.month_ok(*d) && self.month_day_ok(*d));
                days.sort_unstable();
                days.dedup();
                Some(Period { begin, days })
            }
            Freq::Monthly => {
                let index = start.month_index().checked_add(step)?;
                let year = i32::try_from(index.div_euclid(12)).ok()?;
                let month = u8::try_from(index.rem_euclid(12) + 1).ok()?;
                Some(Period {
                    begin: Day::new(year, month, 1).ok()?,
                    days: self.month_days(start, year, month),
                })
            }
            Freq::Yearly => {
                let year = i32::try_from(i64::from(start.year()).checked_add(step)?).ok()?;
                let months: Vec<u8> = if !self.by_month.is_empty() {
                    self.by_month.clone()
                } else if self.by_month_day.is_empty() && self.by_day.is_empty() {
                    vec![start.month()]
                } else {
                    (1..=12).collect()
                };
                Some(Period {
                    begin: Day::new(year, 1, 1).ok()?,
                    days: months
                        .into_iter()
                        .flat_map(|month| self.month_days(start, year, month))
                        .collect(),
                })
            }
        }
    }

    /// A period index from which no day before `first` can come any more,
    /// less one to be safe. Only for rules without a `COUNT`, which has to
    /// be counted from the start.
    fn skip_to(&self, start: Day, first: Day) -> i64 {
        let interval = i64::from(self.interval);
        let periods = match self.freq {
            Freq::Daily => first.days_since(start),
            Freq::Weekly => {
                let begin = self.week_start(start).unwrap_or(start);
                first.days_since(begin) / 7
            }
            Freq::Monthly => first.month_index() - start.month_index(),
            Freq::Yearly => i64::from(first.year()) - i64::from(start.year()),
        };
        ((periods / interval) - 1).max(0)
    }

    /// The days in the window the rule produces for a series that starts on
    /// `start`, ascending. Every period costs one of `steps`.
    pub(crate) fn days(&self, start: Day, window: &Window, steps: &mut u32) -> Vec<Day> {
        let Window {
            first,
            last,
            until,
            time,
            most,
        } = *window;
        let mut found = Vec::new();
        let mut counted = 0u32;
        let mut k = if self.count.is_some() {
            0
        } else {
            self.skip_to(start, first)
        };
        loop {
            if *steps == 0 {
                break;
            }
            *steps -= 1;
            let Some(period) = self.period(start, k) else {
                break;
            };
            if period.begin > last {
                break;
            }
            for day in period.days {
                if day < start {
                    continue;
                }
                if let Some((end, at)) = until
                    && (day > end
                        || (day == end && at.zip(time).is_some_and(|(until, own)| own > until)))
                {
                    return found;
                }
                counted += 1;
                if self.count.is_some_and(|count| counted > count) {
                    return found;
                }
                if day >= first && day <= last {
                    found.push(day);
                    if found.len() >= most {
                        return found;
                    }
                }
            }
            k += 1;
        }
        found
    }
}

/// Whether `day` is the weekday of the entry, and the nth of its month when
/// the entry has an ordinal.
fn in_month((ordinal, wd): ByDay, day: Day) -> bool {
    if day.weekday() != wd {
        return false;
    }
    let Some(n) = ordinal else { return true };
    let from_start = i16::from((day.day() - 1) / 7 + 1);
    let from_end = i16::from((days_in_month(day.year(), day.month()) - day.day()) / 7 + 1);
    if n > 0 {
        from_start == i16::from(n)
    } else {
        from_end == -i16::from(n)
    }
}
