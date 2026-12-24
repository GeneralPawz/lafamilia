//! Calendar days and times of day, in one strict text form each.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Why a day or a time was refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DayError {
    #[error("`{0}` is not a day written YYYY-MM-DD")]
    BadDay(String),
    #[error("`{0}` is not a time written HH:MM")]
    BadTime(String),
    #[error("{0}-{1}-{2} is not a day of the calendar")]
    NoSuchDay(i32, u8, u8),
}

/// A day of the proleptic Gregorian calendar, years 1 to 9999.
///
/// Written and read only as `YYYY-MM-DD`. Days compare by date, and can be
/// counted: [`Day::epoch_days`] is the number of days since 1970-01-01.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    year: i32,
    month: u8,
    day: u8,
}

const fn leap(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

impl Day {
    pub const MIN: Day = Day {
        year: 1,
        month: 1,
        day: 1,
    };
    pub const MAX: Day = Day {
        year: 9999,
        month: 12,
        day: 31,
    };

    /// The day, or why there is no such day.
    pub fn new(year: i32, month: u8, day: u8) -> Result<Self, DayError> {
        let ok = (1..=9999).contains(&year)
            && (1..=12).contains(&month)
            && day >= 1
            && day <= days_in_month(year, month);
        if ok {
            Ok(Self { year, month, day })
        } else {
            Err(DayError::NoSuchDay(year, month, day))
        }
    }

    pub const fn year(self) -> i32 {
        self.year
    }

    pub const fn month(self) -> u8 {
        self.month
    }

    pub const fn day(self) -> u8 {
        self.day
    }

    /// Days since 1970-01-01 (negative before it).
    pub fn epoch_days(self) -> i64 {
        // Howard Hinnant's days_from_civil.
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The day `n` days after 1970-01-01, if it is within years 1 to 9999.
    pub fn from_epoch_days(n: i64) -> Option<Self> {
        let z = n.checked_add(719_468)?;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Self::new(
            i32::try_from(year).ok()?,
            u8::try_from(month).ok()?,
            u8::try_from(day).ok()?,
        )
        .ok()
    }

    /// This day moved by `n` days (negative goes back); `None` past the
    /// calendar's ends.
    pub fn plus_days(self, n: i64) -> Option<Self> {
        Self::from_epoch_days(self.epoch_days().checked_add(n)?)
    }

    /// Whole days from `earlier` to `self`; negative if `self` is first.
    pub fn days_since(self, earlier: Day) -> i64 {
        self.epoch_days() - earlier.epoch_days()
    }

    /// ISO weekday: 1 Monday to 7 Sunday.
    pub fn weekday(self) -> u8 {
        // 1970-01-01 was a Thursday.
        u8::try_from((self.epoch_days() + 3).rem_euclid(7) + 1).unwrap_or(1)
    }

    /// Months since year 0, to count months between two days.
    pub(crate) fn month_index(self) -> i64 {
        i64::from(self.year) * 12 + i64::from(self.month) - 1
    }

    /// This day's ISO week, counted in weeks from the one that holds
    /// 1970-01-01 (which starts on Monday 1969-12-29).
    pub(crate) fn week_index(self) -> i64 {
        (self.epoch_days() - i64::from(self.weekday() - 1) + 3).div_euclid(7)
    }

    /// The Monday of week `index`, see [`Day::week_index`].
    pub(crate) fn week_monday(index: i64) -> Option<Self> {
        Self::from_epoch_days(index.checked_mul(7)?.checked_sub(3)?)
    }
}

/// How many days `month` of `year` has.
pub(crate) const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        2 if leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl fmt::Display for Day {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Exactly ten bytes, `YYYY-MM-DD`: no sign, no spaces, no time part.
impl FromStr for Day {
    type Err = DayError;

    fn from_str(s: &str) -> Result<Self, DayError> {
        let bad = || DayError::BadDay(s.to_owned());
        let b = s.as_bytes();
        if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
            return Err(bad());
        }
        let num = |range: std::ops::Range<usize>| -> Option<u32> {
            let part = &b[range];
            part.iter()
                .all(u8::is_ascii_digit)
                .then(|| part.iter().fold(0, |n, d| n * 10 + u32::from(d - b'0')))
        };
        let (y, m, d) = (
            num(0..4).ok_or_else(bad)?,
            num(5..7).ok_or_else(bad)?,
            num(8..10).ok_or_else(bad)?,
        );
        Self::new(
            i32::try_from(y).map_err(|_| bad())?,
            u8::try_from(m).map_err(|_| bad())?,
            u8::try_from(d).map_err(|_| bad())?,
        )
    }
}

impl Serialize for Day {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Day {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// A minute of the day, `00:00` to `23:59`. Seconds do not exist here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time {
    hour: u8,
    minute: u8,
}

impl Time {
    pub fn new(hour: u8, minute: u8) -> Result<Self, DayError> {
        if hour < 24 && minute < 60 {
            Ok(Self { hour, minute })
        } else {
            Err(DayError::BadTime(format!("{hour}:{minute}")))
        }
    }

    pub const fn hour(self) -> u8 {
        self.hour
    }

    pub const fn minute(self) -> u8 {
        self.minute
    }

    /// Minutes since midnight.
    pub fn minutes(self) -> u32 {
        u32::from(self.hour) * 60 + u32::from(self.minute)
    }
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour, self.minute)
    }
}

/// Exactly five bytes, `HH:MM`.
impl FromStr for Time {
    type Err = DayError;

    fn from_str(s: &str) -> Result<Self, DayError> {
        let bad = || DayError::BadTime(s.to_owned());
        let b = s.as_bytes();
        if b.len() != 5 || b[2] != b':' {
            return Err(bad());
        }
        let digit = |i: usize| b[i].is_ascii_digit().then(|| b[i] - b'0');
        let hour = digit(0)
            .zip(digit(1))
            .map(|(a, c)| a * 10 + c)
            .ok_or_else(bad)?;
        let minute = digit(3)
            .zip(digit(4))
            .map(|(a, c)| a * 10 + c)
            .ok_or_else(bad)?;
        Self::new(hour, minute).map_err(|_| bad())
    }
}

impl Serialize for Time {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Time {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn day(s: &str) -> Day {
        s.parse().unwrap()
    }

    #[test]
    fn a_day_is_read_and_written_as_yyyy_mm_dd_only() {
        assert_eq!(day("2024-02-29").to_string(), "2024-02-29");
        for bad in [
            "2024-2-29",
            "2024-02-30",
            "2023-02-29",
            "24-02-29",
            "2024/02/29",
            " 2024-02-29",
            "2024-02-29T10:00",
            "+024-02-29",
            "2024-13-01",
            "2024-00-10",
            "0000-01-01",
            "",
            "２０２４-02-29",
        ] {
            assert!(bad.parse::<Day>().is_err(), "{bad}");
        }
    }

    #[test]
    fn a_time_is_read_and_written_as_hh_mm_only() {
        assert_eq!("07:05".parse::<Time>().unwrap().to_string(), "07:05");
        assert_eq!("23:59".parse::<Time>().unwrap().minutes(), 23 * 60 + 59);
        for bad in [
            "7:05", "24:00", "12:60", "12:5", "12:05:00", "1205", "-1:00", "ab:cd", "",
        ] {
            assert!(bad.parse::<Time>().is_err(), "{bad}");
        }
    }

    #[test]
    fn weekdays_follow_iso() {
        assert_eq!(day("1970-01-01").weekday(), 4);
        assert_eq!(day("2024-01-01").weekday(), 1);
        assert_eq!(day("2023-12-31").weekday(), 7);
    }

    #[test]
    fn days_count_across_the_calendar() {
        assert_eq!(day("2024-02-28").plus_days(2), Some(day("2024-03-01")));
        assert_eq!(day("2024-03-01").days_since(day("2023-03-01")), 366);
        assert_eq!(Day::MAX.plus_days(1), None);
        assert_eq!(Day::MIN.plus_days(-1), None);
    }

    #[test]
    fn days_are_json_strings() {
        let d = day("2024-05-06");
        assert_eq!(serde_json::to_string(&d).unwrap(), "\"2024-05-06\"");
        assert_eq!(serde_json::from_str::<Day>("\"2024-05-06\"").unwrap(), d);
        assert!(serde_json::from_str::<Day>("\"2024-05-06T00:00\"").is_err());
        assert!(serde_json::from_str::<Time>("\"9:00\"").is_err());
    }

    proptest! {
        #[test]
        fn epoch_days_round_trip(n in -700_000i64..2_900_000) {
            let d = Day::from_epoch_days(n).unwrap();
            prop_assert_eq!(d.epoch_days(), n);
            prop_assert_eq!(d.to_string().parse::<Day>().unwrap(), d);
        }

        #[test]
        fn epoch_days_agree_with_jiff(n in -700_000i64..2_900_000) {
            let d = Day::from_epoch_days(n).unwrap();
            let j = jiff::civil::date(d.year() as i16, d.month() as i8, d.day() as i8);
            let base = jiff::civil::date(1970, 1, 1);
            prop_assert_eq!(i64::from(j.since((jiff::Unit::Day, base)).unwrap().get_days()), n);
            prop_assert_eq!(j.weekday().to_monday_one_offset() as u8, d.weekday());
        }
    }
}
