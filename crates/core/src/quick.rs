//! Reading a one-line entry: the "add" sheet's quick entry.
//!
//! The reader itself is `lafamilia_model::read`; this is its shape for the
//! apps. Days are `YYYY-MM-DD` and times `HH:MM`, as everywhere else.

use lafamilia_model::{Amount, Day, Person, Quick, Time, What};

use crate::CoreError;
use crate::repeat::RepeatRule;

/// A member the line may name with `@`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickPerson {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum QuickWhat {
    Day,
    Time,
    Repeat,
    Person,
}

/// A part of the line that was read, for highlighting: `start..end` in
/// UTF-16 code units of the line, which is what Android and iOS count in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickSpan {
    pub start: u32,
    pub end: u32,
    pub what: QuickWhat,
}

/// What a line says. `text` is the line without what was read; it is the
/// line itself, with nothing else set, if nothing is left.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickEntry {
    pub text: String,
    /// `YYYY-MM-DD`.
    pub day: Option<String>,
    /// `HH:MM`.
    pub time: Option<String>,
    pub end_time: Option<String>,
    /// A stated duration, in minutes.
    pub minutes: Option<u32>,
    pub repeat: RepeatRule,
    /// Ids of the people named with `@`.
    pub people: Vec<String>,
    pub found: Vec<QuickSpan>,
}

/// A shopping line split into the thing, how many and in what unit.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct QuickAmount {
    pub text: String,
    pub quantity: Option<f64>,
    /// `l`, `ml`, `cl`, `dl`, `g`, `kg` as symbols, any other unit as typed;
    /// empty for a plain count.
    pub unit: String,
}

fn span(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

impl From<Quick> for QuickEntry {
    fn from(q: Quick) -> Self {
        Self {
            text: q.text,
            day: q.day.map(|d| d.to_string()),
            time: q.time.map(|t| t.to_string()),
            end_time: q.end_time.map(|t| t.to_string()),
            minutes: q.minutes,
            repeat: q.repeat.into(),
            people: q.people,
            found: q
                .found
                .into_iter()
                .map(|f| QuickSpan {
                    start: span(f.start),
                    end: span(f.end),
                    what: match f.what {
                        What::Day => QuickWhat::Day,
                        What::Time => QuickWhat::Time,
                        What::Repeat => QuickWhat::Repeat,
                        What::Person => QuickWhat::Person,
                    },
                })
                .collect(),
        }
    }
}

/// Reads a number typed into a field; `comma` when the phone's language
/// writes `1.234,5`. `None` when it is no number, or a negative one.
#[cfg_attr(feature = "uniffi", uniffi::export)]
#[must_use]
pub fn read_typed_number(text: String, comma: bool) -> Option<f64> {
    lafamilia_model::read_typed(&text, comma)
}

/// Reads a line typed into the add sheet, in German and English at once.
/// `today` is `YYYY-MM-DD` and `now` `HH:MM`, both the phone's.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_quick(
    input: String,
    today: String,
    now: String,
    people: Vec<QuickPerson>,
) -> Result<QuickEntry, CoreError> {
    let today: Day = today
        .parse()
        .map_err(|_| invalid("today is a date YYYY-MM-DD"))?;
    let now: Time = now.parse().map_err(|_| invalid("now is a time HH:MM"))?;
    let people: Vec<Person> = people
        .iter()
        .map(|p| Person {
            id: &p.id,
            name: &p.name,
        })
        .collect();
    Ok(lafamilia_model::read(&input, today, now, &people).into())
}

/// Splits a shopping line such as `2 l Milch` or `Milch 2x`.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn read_amount(input: String) -> QuickAmount {
    let Amount {
        text,
        quantity,
        unit,
    } = lafamilia_model::read_amount(&input);
    QuickAmount {
        text,
        quantity,
        unit,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ada() -> Vec<QuickPerson> {
        vec![QuickPerson {
            id: "ada".into(),
            name: "Ada Lovelace".into(),
        }]
    }

    #[test]
    fn reads_a_line_for_the_bindings() {
        let q = read_quick(
            "@ada Müll jeden Dienstag um 8".into(),
            "2027-01-04".into(),
            "09:00".into(),
            ada(),
        )
        .unwrap();
        assert_eq!(q.text, "Müll");
        assert_eq!(q.day.as_deref(), Some("2027-01-05"));
        assert_eq!(q.time.as_deref(), Some("08:00"));
        assert_eq!(q.people, ["ada"]);
        assert_eq!(
            q.repeat,
            RepeatRule::Weeks {
                every: 1,
                on: vec![2]
            }
        );
        let kinds: Vec<_> = q.found.iter().map(|f| f.what).collect();
        assert_eq!(
            kinds,
            [QuickWhat::Person, QuickWhat::Repeat, QuickWhat::Time]
        );
        assert_eq!((q.found[0].start, q.found[0].end), (0, 4));
    }

    #[test]
    fn a_bad_day_or_time_is_refused() {
        for (today, now) in [("2027-1-4", "09:00"), ("2027-01-04", "9:00")] {
            let err = read_quick("Milch".into(), today.into(), now.into(), vec![]).unwrap_err();
            assert!(matches!(err, CoreError::Invalid { .. }), "{today} {now}");
        }
    }

    #[test]
    fn amounts_pass_through() {
        let a = read_amount("2 l Milch".into());
        assert_eq!(
            a,
            QuickAmount {
                text: "Milch".into(),
                quantity: Some(2.0),
                unit: "l".into()
            }
        );
    }

    #[test]
    fn rules_convert_both_ways() {
        use lafamilia_model::Repeat;
        for repeat in [
            Repeat::Never,
            Repeat::Days { every: 3 },
            Repeat::Weeks {
                every: 2,
                on: vec![1, 4],
            },
            Repeat::Months { every: 1 },
            Repeat::MonthsWeekday { every: 2 },
            Repeat::Years { every: 1 },
            Repeat::AfterDone { days: 5 },
        ] {
            let rule = RepeatRule::from(repeat.clone());
            assert_eq!(Repeat::from(rule), repeat);
        }
    }
}
