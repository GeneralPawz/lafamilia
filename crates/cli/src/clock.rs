//! Today, the time and the zone, from this machine.

use jiff::civil::{Date, DateTime};
use jiff::{Span, ZonedDateTime};

use crate::error::Fail;

pub struct Clock {
    now: DateTime,
    /// The machine's time zone, an IANA name.
    pub zone: String,
}

impl Clock {
    pub fn system() -> Result<Self, Fail> {
        let now = ZonedDateTime::now();
        let zone = now
            .time_zone()
            .iana_name()
            .map(str::to_owned)
            .ok_or_else(|| {
                Fail::failed(
                    "this machine's time zone has no IANA name: set TZ, such as TZ=Europe/Berlin",
                )
            })?;
        Ok(Self {
            now: now.datetime(),
            zone,
        })
    }

    pub fn today(&self) -> String {
        self.now.date().to_string()
    }

    /// `HH:MM`.
    pub fn time(&self) -> String {
        hhmm(self.now)
    }

    /// The day `days` after today, `YYYY-MM-DD`.
    pub fn in_days(&self, days: i64) -> Result<String, Fail> {
        self.now
            .date()
            .checked_add(Span::new().days(days))
            .map(|d| d.to_string())
            .map_err(|_| Fail::usage("that is too far away"))
    }
}

pub fn hhmm(at: DateTime) -> String {
    format!("{:02}:{:02}", at.hour(), at.minute())
}

/// The day and time `minutes` after `day` `time` (`YYYY-MM-DD`, `HH:MM`).
pub fn after(day: &str, time: &str, minutes: u32) -> Result<(String, String), Fail> {
    let bad = || Fail::usage("that start cannot be read");
    let date: Date = day.parse().map_err(|_| bad())?;
    let (hour, minute) = time.split_once(':').ok_or_else(bad)?;
    let start = date.at(
        hour.parse().map_err(|_| bad())?,
        minute.parse().map_err(|_| bad())?,
        0,
        0,
    );
    let end = start
        .checked_add(Span::new().minutes(i64::from(minutes)))
        .map_err(|_| Fail::usage("that is too far away"))?;
    Ok((end.date().to_string(), hhmm(end)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_end_may_fall_on_the_next_day() {
        assert_eq!(
            after("2027-01-04", "23:30", 90).unwrap(),
            ("2027-01-05".to_owned(), "01:00".to_owned())
        );
        assert_eq!(
            after("2027-01-04", "09:00", 60).unwrap(),
            ("2027-01-04".to_owned(), "10:00".to_owned())
        );
    }
}
