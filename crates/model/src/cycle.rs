//! What a menstrual diary says about the coming weeks.
//!
//! A diary is a flow for some days: 0 none, 1 spotting, 2 light, 3 medium,
//! 4 heavy. From it come the periods, how long the cycles were, and the days
//! between which the next one is likely to start. All of it is counting and
//! a range: good for packing a bag, not for contraception. Every
//! [`Forecast`] says so, and a screen that shows one has to as well.

use crate::Day;

/// The least flow that makes a day one of a period. Spotting is not.
pub const PERIOD_FLOW: u8 = 2;
/// Days without a flow that a period may have in between.
const GAP: i64 = 2;
/// Lengths outside these are a period nobody wrote down, or none.
pub const LENGTHS: std::ops::RangeInclusive<i64> = 15..=60;
/// How many of the latest cycles count.
const LATEST: usize = 6;
/// A range wider than this is called irregular.
const REGULAR_DAYS: i64 = 9;

/// Days of a period, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Period {
    pub start: Day,
    pub end: Day,
}

impl Period {
    pub fn days(self) -> i64 {
        self.end.days_since(self.start) + 1
    }

    pub fn contains(self, day: Day) -> bool {
        (self.start..=self.end).contains(&day)
    }
}

/// How long somebody's cycles are, in days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rhythm {
    pub typical: i64,
    pub shortest: i64,
    pub longest: i64,
    /// How long a period usually lasts.
    pub period_days: i64,
}

/// When the next period is likely to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forecast {
    pub earliest: Day,
    pub likely: Day,
    pub latest: Day,
    /// The days around a likely ovulation, roughly.
    pub fertile: Period,
    /// The cycles differ so much that the range says little.
    pub irregular: bool,
    /// Days since [`Forecast::latest`]; 0 while it has not passed. The range
    /// stays where it is: a late period is told, not explained away.
    pub late_days: i64,
    /// Always set: nobody may rely on this for contraception.
    pub contraception_notice: bool,
}

/// The lower of the two middles when there is no single one.
fn median(sorted: &[i64]) -> Option<i64> {
    sorted.get(sorted.len().checked_sub(1)? / 2).copied()
}

/// The periods in a diary, the oldest first. The days may come in any order
/// and more than once.
pub fn periods(diary: &[(Day, u8)]) -> Vec<Period> {
    let mut days: Vec<Day> = diary
        .iter()
        .filter(|(_, flow)| *flow >= PERIOD_FLOW)
        .map(|(day, _)| *day)
        .collect();
    days.sort_unstable();
    let mut periods: Vec<Period> = Vec::new();
    for day in days {
        match periods.last_mut() {
            Some(last) if day.days_since(last.end) <= GAP + 1 => last.end = day,
            _ => periods.push(Period {
                start: day,
                end: day,
            }),
        }
    }
    periods
}

/// What the latest cycles have in common; `None` while there are fewer than
/// two to compare.
pub fn rhythm(periods: &[Period]) -> Option<Rhythm> {
    let lengths: Vec<i64> = periods
        .windows(2)
        .map(|pair| pair[1].start.days_since(pair[0].start))
        .filter(|length| LENGTHS.contains(length))
        .collect();
    let mut latest = lengths[lengths.len().saturating_sub(LATEST)..].to_vec();
    if latest.len() < 2 {
        return None;
    }
    latest.sort_unstable();
    let typical = median(&latest)?;
    let mut lasted: Vec<i64> = periods
        .iter()
        .rev()
        .take(LATEST)
        .map(|period| period.days())
        .collect();
    lasted.sort_unstable();
    Some(Rhythm {
        typical,
        shortest: latest[0].min(typical - 1),
        longest: latest[latest.len() - 1].max(typical + 1),
        period_days: median(&lasted)?,
    })
}

/// The next period after one that started on `last_start`. `None` only past
/// the end of the calendar.
pub fn forecast(last_start: Day, rhythm: Rhythm, today: Day) -> Option<Forecast> {
    let earliest = last_start.plus_days(rhythm.shortest)?;
    let latest = last_start.plus_days(rhythm.longest)?;
    Some(Forecast {
        earliest,
        likely: last_start.plus_days(rhythm.typical)?,
        latest,
        fertile: Period {
            start: earliest.plus_days(-19)?,
            end: latest.plus_days(-13)?,
        },
        irregular: rhythm.longest - rhythm.shortest > REGULAR_DAYS,
        late_days: today.days_since(latest).max(0),
        contraception_notice: true,
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn day(text: &str) -> Day {
        text.parse().unwrap()
    }

    /// A diary with a period of `length` days from each start.
    fn diary(starts: &[&str], length: i64) -> Vec<(Day, u8)> {
        starts
            .iter()
            .flat_map(|start| (0..length).map(|n| (day(start).plus_days(n).unwrap(), 3)))
            .collect()
    }

    #[test]
    fn the_next_period_is_a_range_around_the_usual_length() {
        let periods = periods(&diary(
            &["2026-01-01", "2026-01-29", "2026-02-28", "2026-03-27"],
            5,
        ));
        let rhythm = rhythm(&periods).unwrap();
        assert_eq!(
            rhythm,
            Rhythm {
                typical: 28,
                shortest: 27,
                longest: 30,
                period_days: 5
            }
        );
        let next = forecast(periods[3].start, rhythm, day("2026-04-01")).unwrap();
        assert_eq!(next.earliest, day("2026-04-23"));
        assert_eq!(next.likely, day("2026-04-24"));
        assert_eq!(next.latest, day("2026-04-26"));
        assert_eq!(next.fertile.start, day("2026-04-04"));
        assert_eq!(next.fertile.end, day("2026-04-13"));
        assert!(!next.irregular);
        assert_eq!(next.late_days, 0);
        assert!(next.contraception_notice);
    }

    #[test]
    fn one_cycle_is_not_enough_to_say_anything() {
        assert_eq!(rhythm(&[]), None);
        assert_eq!(
            rhythm(&periods(&diary(&["2026-01-01", "2026-01-29"], 5))),
            None
        );
    }

    #[test]
    fn a_day_or_two_without_flow_do_not_end_a_period_and_three_do() {
        let with = |last: &str| {
            periods(&[
                (day("2026-01-01"), 3),
                (day("2026-01-02"), 0),
                (day(last), 2),
            ])
        };
        assert_eq!(with("2026-01-04").len(), 1);
        assert_eq!(with("2026-01-04")[0].days(), 4);
        assert_eq!(with("2026-01-05").len(), 2);
    }

    #[test]
    fn spotting_starts_no_period() {
        assert!(periods(&[(day("2026-01-01"), 1), (day("2026-01-02"), 1)]).is_empty());
        let found = periods(&[(day("2026-01-01"), 1), (day("2026-01-02"), 2)]);
        assert_eq!(found[0].start, day("2026-01-02"));
    }

    #[test]
    fn a_period_nobody_wrote_down_does_not_stretch_the_rhythm() {
        // February is missing: 59 days would count, 64 do not.
        let found = periods(&diary(
            &["2025-12-04", "2026-01-01", "2026-03-06", "2026-04-03"],
            4,
        ));
        let rhythm = rhythm(&found).unwrap();
        assert_eq!((rhythm.shortest, rhythm.longest), (27, 29));
    }

    #[test]
    fn a_late_period_is_told_in_days_and_the_range_stays() {
        let rhythm = Rhythm {
            typical: 28,
            shortest: 27,
            longest: 29,
            period_days: 5,
        };
        let on = |today| forecast(day("2026-01-01"), rhythm, day(today)).unwrap();
        assert_eq!(on("2026-01-30").late_days, 0);
        assert_eq!(on("2026-02-04").late_days, 5);
        assert_eq!(on("2026-02-04").latest, day("2026-01-30"));
    }

    #[test]
    fn cycles_that_differ_much_are_called_irregular() {
        let found = periods(&diary(&["2026-01-01", "2026-01-25", "2026-03-01"], 5));
        let rhythm = rhythm(&found).unwrap();
        assert!(
            forecast(found[2].start, rhythm, found[2].start)
                .unwrap()
                .irregular
        );
    }

    #[test]
    fn only_the_latest_six_cycles_count() {
        let mut starts = vec![day("2025-01-01"), day("2025-02-20")];
        for _ in 0..6 {
            starts.push(starts.last().unwrap().plus_days(28).unwrap());
        }
        let found: Vec<Period> = starts
            .into_iter()
            .map(|start| Period { start, end: start })
            .collect();
        assert_eq!(rhythm(&found).unwrap().longest, 29);
    }

    proptest! {
        #[test]
        fn periods_never_touch_and_any_order_gives_the_same(
            mut entries in prop::collection::vec((0i64..400, 0u8..5), 0..80)
        ) {
            let make = |entries: &[(i64, u8)]| periods(
                &entries.iter().map(|(n, flow)| (Day::from_epoch_days(20_000 + n).unwrap(), *flow)).collect::<Vec<_>>()
            );
            let found = make(&entries);
            for pair in found.windows(2) {
                prop_assert!(pair[1].start.days_since(pair[0].end) > GAP + 1);
            }
            entries.reverse();
            prop_assert_eq!(&found, &make(&entries));
            if let Some(rhythm) = rhythm(&found) {
                prop_assert!(rhythm.shortest < rhythm.typical && rhythm.typical < rhythm.longest);
                let next = forecast(found[found.len() - 1].start, rhythm, found[0].start).unwrap();
                prop_assert!(next.earliest < next.likely && next.likely < next.latest);
                prop_assert!(next.fertile.start < next.fertile.end);
            }
        }
    }
}
