//! Events: a series with times, kept in their own time zone and shown in the
//! viewer's.
//!
//! An all-day event is the same days for everybody. A timed event is a wall
//! clock time in its own zone: at 09:00 in Berlin it stays 09:00 in Berlin
//! when summer time starts, and a viewer in New York sees the instant that
//! corresponds. A time that does not exist (the hour skipped in spring) moves
//! forward by the gap, one that happens twice (autumn) is the first.

use std::collections::BTreeSet;

use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};

use crate::day::{Day, Time};
use crate::repeat::{Repeat, RepeatError, Series};

/// The longest an event may last, start to end, in days.
pub const MAX_EVENT_DAYS: i64 = 366;

const MS_PER_DAY: i64 = 86_400_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub title: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub place: String,
    pub start: Day,
    /// With `end_time`: both or neither. Neither is an all-day event.
    #[serde(default)]
    pub start_time: Option<Time>,
    /// The last day, included.
    pub end: Day,
    #[serde(default)]
    pub end_time: Option<Time>,
    /// IANA name the times are in. Unused by all-day events.
    #[serde(default)]
    pub zone: String,
    #[serde(default)]
    pub repeat: Repeat,
    #[serde(default)]
    pub until: Option<Day>,
    /// Occurrences taken out, by their series day.
    #[serde(default)]
    pub skipped: BTreeSet<Day>,
}

/// One occurrence in the event's own zone. `day` is the series day: it
/// identifies the occurrence, and is also the start day.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub day: Day,
    pub start: Day,
    pub start_time: Option<Time>,
    pub end: Day,
    pub end_time: Option<Time>,
}

/// One occurrence as the viewer sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// The series day, as in [`Occurrence`].
    pub day: Day,
    pub start: Day,
    pub start_time: Option<Time>,
    /// The last day, included. For an event that ends at midnight sharp it
    /// is the day that midnight starts.
    pub end: Day,
    pub end_time: Option<Time>,
    /// UTC milliseconds. All-day: midnight UTC of the first day, and of the
    /// day after the last; the same for everybody.
    pub start_ms: i64,
    pub end_ms: i64,
    pub all_day: bool,
}

/// Why an event cannot be stored.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventError {
    #[error("the event ends before it starts")]
    EndBeforeStart,
    #[error("the event lasts longer than {MAX_EVENT_DAYS} days")]
    TooLong,
    #[error("start and end must both have a time, or neither")]
    HalfTimed,
    #[error("`{0}` is not a known time zone")]
    BadZone(String),
    #[error("an event cannot repeat after it is done")]
    AfterDone,
    #[error(transparent)]
    Repeat(#[from] RepeatError),
}

/// A zone by IANA name; one that is not known is UTC.
pub(crate) fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

fn minutes(day: Day, time: Option<Time>) -> i64 {
    day.epoch_days() * 1440 + time.map_or(0, |t| i64::from(t.minutes()))
}

pub(crate) fn civil(day: Day, time: Time) -> Option<DateTime> {
    DateTime::new(
        i16::try_from(day.year()).ok()?,
        i8::try_from(day.month()).ok()?,
        i8::try_from(day.day()).ok()?,
        i8::try_from(time.hour()).ok()?,
        i8::try_from(time.minute()).ok()?,
        0,
        0,
    )
    .ok()
}

/// An occurrence in its own zone `own`, as a viewer in `viewer` sees it.
pub(crate) fn show(occurrence: Occurrence, own: &TimeZone, viewer: &TimeZone) -> Option<Shown> {
    let (Some(start_time), Some(end_time)) = (occurrence.start_time, occurrence.end_time) else {
        return Some(Shown {
            day: occurrence.day,
            start: occurrence.start,
            start_time: None,
            end: occurrence.end,
            end_time: None,
            start_ms: occurrence.start.epoch_days() * MS_PER_DAY,
            end_ms: (occurrence.end.epoch_days() + 1) * MS_PER_DAY,
            all_day: true,
        });
    };
    let starts = own
        .to_zoned_datetime(civil(occurrence.start, start_time)?)
        .ok()?;
    let ends = own
        .to_zoned_datetime(civil(occurrence.end, end_time)?)
        .ok()?;
    let (start, start_time) = from_civil(starts.with_time_zone(viewer.clone()).datetime())?;
    let (end, end_time) = from_civil(ends.with_time_zone(viewer.clone()).datetime())?;
    let start_ms = starts.timestamp().as_millisecond();
    let end_ms = ends.timestamp().as_millisecond().max(start_ms);
    Some(Shown {
        day: occurrence.day,
        start,
        start_time: Some(start_time),
        end,
        end_time: Some(end_time),
        start_ms,
        end_ms,
        all_day: false,
    })
}

pub(crate) fn from_civil(dt: DateTime) -> Option<(Day, Time)> {
    let day = Day::new(
        i32::from(dt.year()),
        u8::try_from(dt.month()).ok()?,
        u8::try_from(dt.day()).ok()?,
    )
    .ok()?;
    let time = Time::new(
        u8::try_from(dt.hour()).ok()?,
        u8::try_from(dt.minute()).ok()?,
    )
    .ok()?;
    Some((day, time))
}

impl Event {
    pub fn all_day(&self) -> bool {
        self.start_time.is_none() && self.end_time.is_none()
    }

    /// The rules an event must keep to be stored.
    pub fn check(&self) -> Result<(), EventError> {
        if self.start_time.is_some() != self.end_time.is_some() {
            return Err(EventError::HalfTimed);
        }
        self.repeat.check()?;
        if matches!(self.repeat, Repeat::AfterDone { .. }) {
            return Err(EventError::AfterDone);
        }
        let length = minutes(self.end, self.end_time) - minutes(self.start, self.start_time);
        if length < 0 {
            return Err(EventError::EndBeforeStart);
        }
        if length > MAX_EVENT_DAYS * 1440
            || (self.all_day() && self.end.days_since(self.start) >= MAX_EVENT_DAYS)
        {
            return Err(EventError::TooLong);
        }
        if !self.all_day() && TimeZone::get(&self.zone).is_err() {
            return Err(EventError::BadZone(self.zone.clone()));
        }
        Ok(())
    }

    /// The days it falls on.
    pub fn series(&self) -> Series {
        Series {
            start: self.start,
            repeat: self.repeat.clone(),
            until: self.until,
            skipped: self.skipped.clone(),
        }
    }

    /// The occurrence of series day `day`, in the event's zone.
    fn occurrence_of(&self, day: Day) -> Option<Occurrence> {
        let end = day.plus_days(self.end.days_since(self.start))?;
        Some(Occurrence {
            day,
            start: day,
            start_time: self.start_time,
            end,
            end_time: self.end_time,
        })
    }

    /// The occurrences whose series day lies in `from..=to`, in the event's
    /// zone. See [`Event::occurrences_in`] for what a viewer sees.
    pub fn occurrences(&self, from: Day, to: Day) -> Vec<Occurrence> {
        self.series()
            .occurrences(from, to)
            .into_iter()
            .filter_map(|day| self.occurrence_of(day))
            .collect()
    }

    fn shown(&self, occurrence: Occurrence, viewer: &TimeZone) -> Option<Shown> {
        show(occurrence, &zone(&self.zone), viewer)
    }

    /// What a viewer in `viewer` (an IANA name; unknown is UTC) sees on the
    /// days `from..=to` of their own calendar, sorted by start. Events that
    /// began earlier and still run into the range are included, and an
    /// overnight event shows on both days.
    pub fn occurrences_in(&self, from: Day, to: Day, viewer: &str) -> Vec<Shown> {
        let viewer = zone(viewer);
        // A series day can be a duration plus a day of zone offset away.
        let first = from.plus_days(-(MAX_EVENT_DAYS + 2)).unwrap_or(Day::MIN);
        let last = to.plus_days(2).unwrap_or(Day::MAX);
        let mut shown: Vec<Shown> = self
            .occurrences(first, last)
            .into_iter()
            .filter_map(|occurrence| self.shown(occurrence, &viewer))
            .filter(|s| {
                // An end at midnight sharp belongs to the day before.
                let midnight_end =
                    s.end_time.is_some_and(|t| t.minutes() == 0) && s.end_ms > s.start_ms;
                let last_day = if midnight_end {
                    s.end.plus_days(-1).unwrap_or(s.end)
                } else {
                    s.end
                };
                s.start <= to && last_day >= from
            })
            .collect();
        shown.sort_by_key(|s| (s.start_ms, s.day));
        shown
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn d(s: &str) -> Day {
        s.parse().unwrap()
    }

    fn t(s: &str) -> Time {
        s.parse().unwrap()
    }

    fn timed(start: &str, st: &str, end: &str, et: &str, zone: &str) -> Event {
        Event {
            title: "x".into(),
            note: String::new(),
            place: String::new(),
            start: d(start),
            start_time: Some(t(st)),
            end: d(end),
            end_time: Some(t(et)),
            zone: zone.into(),
            repeat: Repeat::Never,
            until: None,
            skipped: BTreeSet::new(),
        }
    }

    fn all_day(start: &str, end: &str) -> Event {
        Event {
            start_time: None,
            end_time: None,
            zone: String::new(),
            ..timed(start, "00:00", end, "00:00", "")
        }
    }

    #[test]
    fn check_accepts_good_events_and_refuses_bad_ones() {
        assert_eq!(
            timed(
                "2024-05-01",
                "09:00",
                "2024-05-01",
                "10:00",
                "Europe/Berlin"
            )
            .check(),
            Ok(())
        );
        assert_eq!(
            timed("2024-05-01", "09:00", "2024-05-01", "09:00", "UTC").check(),
            Ok(())
        );
        assert_eq!(all_day("2024-05-01", "2024-05-01").check(), Ok(()));
        assert_eq!(
            timed("2024-05-01", "10:00", "2024-05-01", "09:00", "UTC").check(),
            Err(EventError::EndBeforeStart)
        );
        assert_eq!(
            all_day("2024-05-02", "2024-05-01").check(),
            Err(EventError::EndBeforeStart)
        );
        assert_eq!(
            timed("2024-05-01", "09:00", "2024-05-01", "10:00", "Mars/Olympus").check(),
            Err(EventError::BadZone("Mars/Olympus".into()))
        );
        assert_eq!(
            timed("2024-05-01", "09:00", "2025-05-03", "10:00", "UTC").check(),
            Err(EventError::TooLong)
        );
        assert_eq!(
            timed("2024-05-01", "09:00", "2025-05-02", "09:00", "UTC").check(),
            Ok(())
        );
        let mut half = timed("2024-05-01", "09:00", "2024-05-01", "10:00", "UTC");
        half.end_time = None;
        assert_eq!(half.check(), Err(EventError::HalfTimed));
        let mut after = all_day("2024-05-01", "2024-05-01");
        after.repeat = Repeat::AfterDone { days: 3 };
        assert_eq!(after.check(), Err(EventError::AfterDone));
        after.repeat = Repeat::Days { every: 0 };
        assert!(matches!(after.check(), Err(EventError::Repeat(_))));
    }

    #[test]
    fn an_all_day_event_is_the_same_day_for_everybody() {
        let e = all_day("2024-05-01", "2024-05-02");
        for viewer in [
            "Europe/Berlin",
            "Pacific/Auckland",
            "America/Los_Angeles",
            "nowhere",
        ] {
            let shown = e.occurrences_in(d("2024-05-01"), d("2024-05-01"), viewer);
            assert_eq!(shown.len(), 1, "{viewer}");
            assert!(shown[0].all_day && shown[0].start_time.is_none());
            assert_eq!(
                (shown[0].start, shown[0].end),
                (d("2024-05-01"), d("2024-05-02"))
            );
            assert_eq!(shown[0].start_ms, 1_714_521_600_000);
            assert_eq!(shown[0].end_ms, 1_714_521_600_000 + 2 * MS_PER_DAY);
        }
    }

    #[test]
    fn a_timed_event_is_shown_in_the_viewers_zone() {
        // 09:00 in Berlin (CEST, +2) is 07:00 UTC and 03:00 in New York (EDT, -4).
        let e = timed(
            "2024-05-01",
            "09:00",
            "2024-05-01",
            "10:30",
            "Europe/Berlin",
        );
        let berlin = &e.occurrences_in(d("2024-05-01"), d("2024-05-01"), "Europe/Berlin")[0];
        assert_eq!(
            (berlin.start_time, berlin.end_time),
            (Some(t("09:00")), Some(t("10:30")))
        );
        assert_eq!(berlin.start_ms, 1_714_546_800_000);
        assert_eq!(berlin.end_ms - berlin.start_ms, 90 * 60_000);
        let york = &e.occurrences_in(d("2024-05-01"), d("2024-05-01"), "America/New_York")[0];
        assert_eq!(
            (york.start, york.start_time),
            (d("2024-05-01"), Some(t("03:00")))
        );
        assert_eq!(york.start_ms, berlin.start_ms);
    }

    #[test]
    fn a_viewer_far_east_sees_it_on_the_next_day() {
        let e = timed(
            "2024-05-01",
            "20:00",
            "2024-05-01",
            "21:00",
            "Europe/Berlin",
        );
        // 18:00 UTC is 06:00 on the 2nd in Auckland (NZST, +12).
        assert!(
            e.occurrences_in(d("2024-05-01"), d("2024-05-01"), "Pacific/Auckland")
                .is_empty()
        );
        let shown = e.occurrences_in(d("2024-05-02"), d("2024-05-02"), "Pacific/Auckland");
        assert_eq!(
            (shown[0].start, shown[0].start_time),
            (d("2024-05-02"), Some(t("06:00")))
        );
        assert_eq!(shown[0].day, d("2024-05-01"));
    }

    #[test]
    fn an_unknown_zone_is_utc() {
        let e = timed("2024-05-01", "09:00", "2024-05-01", "10:00", "Nowhere/Land");
        let shown = &e.occurrences_in(d("2024-05-01"), d("2024-05-01"), "Also/Unknown")[0];
        assert_eq!(shown.start_time, Some(t("09:00")));
        assert_eq!(shown.start_ms, 1_714_554_000_000);
    }

    #[test]
    fn a_weekly_event_keeps_its_wall_clock_across_summer_time() {
        // Mondays 09:00 Berlin; summer time starts Sunday 2024-03-31.
        let mut e = timed(
            "2024-03-25",
            "09:00",
            "2024-03-25",
            "10:00",
            "Europe/Berlin",
        );
        e.repeat = Repeat::Weeks {
            every: 1,
            on: vec![],
        };
        let shown = e.occurrences_in(d("2024-03-25"), d("2024-04-01"), "Europe/Berlin");
        assert_eq!(shown.len(), 2);
        assert!(shown.iter().all(|s| s.start_time == Some(t("09:00"))));
        // 08:00 UTC before the change, 07:00 UTC after.
        assert_eq!(shown[0].start_ms.rem_euclid(MS_PER_DAY), 8 * 3_600_000);
        assert_eq!(shown[1].start_ms.rem_euclid(MS_PER_DAY), 7 * 3_600_000);
        // A viewer in UTC sees the clock move.
        let utc = e.occurrences_in(d("2024-03-25"), d("2024-04-01"), "UTC");
        assert_eq!(
            (utc[0].start_time, utc[1].start_time),
            (Some(t("08:00")), Some(t("07:00")))
        );
    }

    #[test]
    fn a_time_in_the_spring_gap_moves_forward() {
        // 02:30 does not exist in Berlin on 2024-03-31; it becomes 03:30 (+2) = 01:30 UTC.
        let e = timed(
            "2024-03-31",
            "02:30",
            "2024-03-31",
            "04:00",
            "Europe/Berlin",
        );
        let shown = &e.occurrences_in(d("2024-03-31"), d("2024-03-31"), "Europe/Berlin")[0];
        assert_eq!(shown.start_time, Some(t("03:30")));
        assert_eq!(shown.start_ms, 1_711_848_600_000);
    }

    #[test]
    fn a_time_in_the_autumn_overlap_is_the_first_one() {
        // 02:30 happens twice in Berlin on 2024-10-27; the first is +2 = 00:30 UTC.
        let e = timed(
            "2024-10-27",
            "02:30",
            "2024-10-27",
            "03:30",
            "Europe/Berlin",
        );
        let shown = &e.occurrences_in(d("2024-10-27"), d("2024-10-27"), "Europe/Berlin")[0];
        assert_eq!(shown.start_ms, 1_729_989_000_000);
        // One wall clock hour long, but two real hours with the repeated one.
        assert_eq!(shown.end_ms - shown.start_ms, 2 * 3_600_000);
    }

    #[test]
    fn an_overnight_event_shows_on_both_days_and_a_midnight_end_does_not() {
        let e = timed(
            "2024-05-10",
            "22:00",
            "2024-05-11",
            "01:00",
            "Europe/Berlin",
        );
        for day in ["2024-05-10", "2024-05-11"] {
            assert_eq!(
                e.occurrences_in(d(day), d(day), "Europe/Berlin").len(),
                1,
                "{day}"
            );
        }
        assert!(
            e.occurrences_in(d("2024-05-12"), d("2024-05-12"), "Europe/Berlin")
                .is_empty()
        );
        let e = timed(
            "2024-05-10",
            "22:00",
            "2024-05-11",
            "00:00",
            "Europe/Berlin",
        );
        assert_eq!(
            e.occurrences_in(d("2024-05-10"), d("2024-05-10"), "Europe/Berlin")
                .len(),
            1
        );
        assert!(
            e.occurrences_in(d("2024-05-11"), d("2024-05-11"), "Europe/Berlin")
                .is_empty()
        );
    }

    #[test]
    fn a_long_event_that_began_before_the_range_is_included() {
        let e = all_day("2024-01-01", "2024-12-31");
        let shown = e.occurrences_in(d("2024-09-01"), d("2024-09-02"), "UTC");
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].start, d("2024-01-01"));
    }

    #[test]
    fn a_repeating_multi_day_event_shows_each_run_once() {
        let mut e = all_day("2024-05-01", "2024-05-03");
        e.repeat = Repeat::Weeks {
            every: 1,
            on: vec![],
        };
        e.skipped.insert(d("2024-05-08"));
        let shown = e.occurrences_in(d("2024-05-02"), d("2024-05-16"), "UTC");
        let days: Vec<_> = shown.iter().map(|s| s.day.to_string()).collect();
        assert_eq!(days, ["2024-05-01", "2024-05-15"]);
    }

    #[test]
    fn events_round_trip_through_json_with_the_repeat_contract() {
        let mut e = timed(
            "2024-05-01",
            "09:00",
            "2024-05-01",
            "10:00",
            "Europe/Berlin",
        );
        e.repeat = Repeat::Weeks {
            every: 1,
            on: vec![1, 4],
        };
        e.until = Some(d("2024-12-31"));
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["start"], "2024-05-01");
        assert_eq!(json["start_time"], "09:00");
        assert_eq!(
            json["repeat"],
            serde_json::json!({"unit": "week", "every": 1, "on": [1, 4]})
        );
        assert_eq!(serde_json::from_value::<Event>(json).unwrap(), e);
    }

    proptest! {
        #[test]
        fn shown_events_always_touch_the_range(
            offset in 0i64..60, len in 0i64..5, zone_pick in 0usize..4, viewer_pick in 0usize..4, hour in 0u8..24,
        ) {
            let zones = ["Europe/Berlin", "America/New_York", "Pacific/Auckland", "UTC"];
            let start = d("2024-03-20").plus_days(offset).unwrap();
            let end = start.plus_days(len).unwrap();
            let mut e = timed(&start.to_string(), "00:00", &end.to_string(), "23:59", zones[zone_pick]);
            e.start_time = Some(Time::new(hour, 0).unwrap());
            e.repeat = Repeat::Days { every: 3 };
            let from = d("2024-04-01");
            let to = d("2024-04-20");
            for s in e.occurrences_in(from, to, zones[viewer_pick]) {
                prop_assert!(s.start <= to && s.end >= from);
                prop_assert!(s.end_ms >= s.start_ms);
            }
        }
    }
}
