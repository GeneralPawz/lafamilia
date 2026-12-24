//! Fitness: workouts, weight, sleep and steps, in the person's fitness vault.
//!
//! Days are the day in UTC of the moment a record carries: the core is not
//! told a zone here. Anything that a phone's health service delivers goes
//! through [`Core::fitness_import`], which skips what it has seen before.

use std::collections::{BTreeMap, BTreeSet};

use lafamilia_model::Day;
use serde_json::{Value, json};

use super::fields::{
    Fields, MAX_NOTE, MAX_SOURCE, MS_PER_DAY, Pairs, day_at, day_of, invalid, moment, of_kind,
    one_of, pairs, range, short, within,
};
use super::{HealthArea, VaultEntry};
use crate::calendar::zone_of;
use crate::{Core, CoreError};

const WORKOUT: &str = "workout";
const WEIGHT: &str = "weight";
const SLEEP: &str = "sleep";
const STEPS: &str = "steps";
/// What is left of an imported entry that the person deleted: its kind and
/// source, so that the next import does not bring it back.
const IMPORT_GONE: &str = "import_gone";

const SPORTS: [&str; 9] = [
    "walk", "run", "cycle", "swim", "strength", "yoga", "ball", "hike", "other",
];
const MAX_MINUTES: u32 = 1_440;
const MAX_METRES: u32 = 1_000_000;
const MAX_KCAL: u32 = 50_000;
const MAX_STEPS: u32 = 200_000;
const MIN_GRAMS: u32 = 1_000;
const MAX_GRAMS: u32 = 500_000;
/// The most entries one import holds.
const MAX_IMPORT: usize = 2_000;
/// How many weeks the weight chart reaches back.
const SERIES_DAYS: i64 = 365;
const SERIES_POINTS: usize = 400;
const CHANGE_DAYS: i64 = 30;

/// What a workout can be, in the order they are shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn workout_sports() -> Vec<String> {
    super::fields::ids(&SPORTS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct WorkoutInfo {
    pub id: String,
    /// One of [`workout_sports`].
    pub sport: String,
    /// Milliseconds since 1970 when it began.
    pub at: i64,
    pub minutes: u32,
    /// 0: not known.
    pub metres: u32,
    /// 0: not known.
    pub kcal: u32,
    /// 1 to 5; 0: not said.
    pub effort: u8,
    pub note: String,
    /// What a health service calls it; empty for what was typed in.
    pub source: String,
}

/// A workout as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct WorkoutDraft {
    pub id: String,
    pub sport: String,
    pub at: i64,
    /// 1 to 1440.
    pub minutes: u32,
    pub metres: u32,
    pub kcal: u32,
    /// 0 to 5.
    pub effort: u8,
    pub note: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct WeightInfo {
    pub id: String,
    pub at: i64,
    /// In grams.
    pub grams: u32,
    pub note: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct WeightDraft {
    pub id: String,
    pub at: i64,
    /// 1000 to 500000.
    pub grams: u32,
    pub note: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SleepInfo {
    pub id: String,
    /// When the person fell asleep and woke, in milliseconds since 1970.
    pub from: i64,
    pub to: i64,
    pub minutes: u32,
    /// 1 to 5; 0: not said.
    pub quality: u8,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SleepDraft {
    pub id: String,
    pub from: i64,
    /// After `from`, at most 24 hours.
    pub to: i64,
    /// 0 to 5.
    pub quality: u8,
    pub source: String,
}

/// The steps of one day. When there are several records for a day, the
/// largest count is the day's.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StepsInfo {
    /// The record the count comes from.
    pub id: String,
    pub day: String,
    pub count: u32,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StepsDraft {
    pub id: String,
    pub day: String,
    /// 0 to 200000.
    pub count: u32,
    pub source: String,
}

/// What a phone's health service delivered: its own id for it, and what it
/// is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ImportedEntry {
    /// The service's id of this entry: what makes importing twice harmless.
    pub source: String,
    pub data: ImportedData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum ImportedData {
    Workout {
        sport: String,
        at: i64,
        minutes: u32,
        metres: u32,
        kcal: u32,
    },
    Weight {
        at: i64,
        grams: u32,
    },
    Sleep {
        from: i64,
        to: i64,
    },
    Steps {
        day: String,
        count: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DayMinutes {
    pub day: String,
    pub minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SportMinutes {
    pub sport: String,
    pub minutes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DaySteps {
    pub day: String,
    pub count: u32,
}

/// What the fitness screen draws.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct FitnessOverview {
    /// The Monday of this week.
    pub week_start: String,
    /// The seven days of this week, Monday first.
    pub minutes_per_day: Vec<DayMinutes>,
    /// This week, the most minutes first.
    pub minutes_per_sport: Vec<SportMinutes>,
    pub week_minutes: u32,
    /// The seven days up to and including today, oldest first.
    pub steps_per_day: Vec<DaySteps>,
    /// The latest weight up to today.
    pub weight: Option<WeightInfo>,
    /// From the first weight of the last 30 days to the latest, in grams;
    /// `None` while there is no second one in that time.
    pub weight_change_grams: Option<i32>,
    /// A year of weights, oldest first, for a chart.
    pub weight_series: Vec<WeightInfo>,
    /// The sleep that ended last, up to today.
    pub last_sleep: Option<SleepInfo>,
    /// The average of the sleeps that ended in the last seven days.
    pub sleep_average_minutes: Option<u32>,
    /// Weeks in a row, up to this one, with at least one workout. A week
    /// that has none yet does not end it until it is over.
    pub streak_weeks: u32,
    pub can_write: bool,
}

fn workout_of(entry: &VaultEntry) -> Option<WorkoutInfo> {
    let f = Fields(entry);
    let sport = f.str("sport");
    Some(WorkoutInfo {
        id: f.id(),
        sport: if SPORTS.contains(&sport) {
            sport
        } else {
            "other"
        }
        .to_owned(),
        at: f.moment("at")?,
        minutes: f.small("minutes", MAX_MINUTES)?,
        metres: f.small("metres", MAX_METRES).unwrap_or(0),
        kcal: f.small("kcal", MAX_KCAL).unwrap_or(0),
        effort: u8::try_from(f.small("effort", 5).unwrap_or(0)).unwrap_or(0),
        note: f.str("note").to_owned(),
        source: f.str("source").to_owned(),
    })
}

fn weight_of(entry: &VaultEntry) -> Option<WeightInfo> {
    let f = Fields(entry);
    Some(WeightInfo {
        id: f.id(),
        at: f.moment("at")?,
        grams: f.small("grams", MAX_GRAMS).filter(|g| *g >= MIN_GRAMS)?,
        note: f.str("note").to_owned(),
        source: f.str("source").to_owned(),
    })
}

fn sleep_of(entry: &VaultEntry) -> Option<SleepInfo> {
    let f = Fields(entry);
    let (from, to) = (f.moment("from")?, f.moment("to")?);
    let span = to
        .checked_sub(from)
        .filter(|span| (1..=MS_PER_DAY).contains(span))?;
    Some(SleepInfo {
        id: f.id(),
        from,
        to,
        minutes: u32::try_from(span / 60_000).ok()?,
        quality: u8::try_from(f.small("quality", 5).unwrap_or(0)).unwrap_or(0),
        source: f.str("source").to_owned(),
    })
}

fn steps_of(entry: &VaultEntry) -> Option<StepsInfo> {
    let f = Fields(entry);
    Some(StepsInfo {
        id: f.id(),
        day: f.day("day")?.to_string(),
        count: f.small("count", MAX_STEPS)?,
        source: f.str("source").to_owned(),
    })
}

fn source_of(text: &str) -> Result<String, CoreError> {
    short(text, MAX_SOURCE, "a source")
}

fn workout_fields(draft: &WorkoutDraft) -> Result<Vec<(String, Value)>, CoreError> {
    Ok(pairs([
        ("sport", json!(one_of(&draft.sport, &SPORTS, "a sport")?)),
        ("at", json!(moment(draft.at, "the start")?)),
        (
            "minutes",
            json!(within(draft.minutes, 1, MAX_MINUTES, "the minutes")?),
        ),
        (
            "metres",
            json!(within(draft.metres, 0, MAX_METRES, "the metres")?),
        ),
        (
            "kcal",
            json!(within(draft.kcal, 0, MAX_KCAL, "the kilocalories")?),
        ),
        (
            "effort",
            json!(within(draft.effort.into(), 0, 5, "the effort")?),
        ),
        ("note", json!(short(&draft.note, MAX_NOTE, "a note")?)),
        ("source", json!(source_of(&draft.source)?)),
    ]))
}

fn weight_fields(
    at: i64,
    grams: u32,
    note: &str,
    source: &str,
) -> Result<Vec<(String, Value)>, CoreError> {
    Ok(pairs([
        ("at", json!(moment(at, "the time")?)),
        (
            "grams",
            json!(within(grams, MIN_GRAMS, MAX_GRAMS, "the weight in grams")?),
        ),
        ("note", json!(short(note, MAX_NOTE, "a note")?)),
        ("source", json!(source_of(source)?)),
    ]))
}

fn sleep_fields(
    from: i64,
    to: i64,
    quality: u8,
    source: &str,
) -> Result<Vec<(String, Value)>, CoreError> {
    let (from, to) = (moment(from, "the start")?, moment(to, "the end")?);
    if !(1..=MS_PER_DAY).contains(&(to - from)) {
        return Err(invalid(
            "a sleep ends after it began and lasts at most 24 hours",
        ));
    }
    Ok(pairs([
        ("from", json!(from)),
        ("to", json!(to)),
        (
            "quality",
            json!(within(quality.into(), 0, 5, "the quality")?),
        ),
        ("source", json!(source_of(source)?)),
    ]))
}

fn steps_fields(day: &str, count: u32, source: &str) -> Result<Vec<(String, Value)>, CoreError> {
    Ok(pairs([
        ("day", json!(day_of(day, "the day")?.to_string())),
        ("count", json!(within(count, 0, MAX_STEPS, "the steps")?)),
        ("source", json!(source_of(source)?)),
    ]))
}

/// The day each count is for, the largest one of each.
fn steps_per_day(entries: &[VaultEntry]) -> BTreeMap<String, StepsInfo> {
    let mut days: BTreeMap<String, StepsInfo> = BTreeMap::new();
    for steps in of_kind(entries, STEPS).filter_map(steps_of) {
        match days.get(&steps.day) {
            Some(held) if held.count >= steps.count => {}
            _ => {
                days.insert(steps.day.clone(), steps);
            }
        }
    }
    days
}

fn in_days<T>(
    items: impl Iterator<Item = T>,
    at: impl Fn(&T) -> i64,
    (from, to): (Day, Day),
    zone: &str,
) -> Vec<T> {
    items
        .filter(|item| day_at(at(item), zone).is_some_and(|day| (from..=to).contains(&day)))
        .collect()
}

/// Whether an entry that was imported before is in the vault, or was and
/// was deleted, by its id and what it is. Steps count as known unless the
/// new count is larger than the one held: that one is then updated.
fn known(entries: &[VaultEntry], entry: &ImportedEntry) -> bool {
    let (kind, steps) = match &entry.data {
        ImportedData::Workout { .. } => (WORKOUT, None),
        ImportedData::Weight { .. } => (WEIGHT, None),
        ImportedData::Sleep { .. } => (SLEEP, None),
        ImportedData::Steps { count, .. } => (STEPS, Some(*count)),
    };
    let deleted = of_kind(entries, IMPORT_GONE).any(|gone| {
        let f = Fields(gone);
        f.str("of") == kind && f.str("source") == entry.source
    });
    deleted
        || of_kind(entries, kind).any(|held| {
            let f = Fields(held);
            f.str("source") == entry.source
                && steps.is_none_or(|count| f.small("count", MAX_STEPS).unwrap_or(0) >= count)
        })
}

/// The record of the steps a source gave before, if there is one: the one
/// that a larger count of the same source updates.
fn steps_of_source<'a>(entries: &'a [VaultEntry], entry: &ImportedEntry) -> Option<&'a VaultEntry> {
    if !matches!(entry.data, ImportedData::Steps { .. }) {
        return None;
    }
    of_kind(entries, STEPS).find(|held| Fields(held).str("source") == entry.source)
}

fn imported_fields(entry: &ImportedEntry) -> Result<(&'static str, Pairs), CoreError> {
    if entry.source.trim().is_empty() {
        return Err(invalid("an imported entry has a source id"));
    }
    let source = &entry.source;
    Ok(match &entry.data {
        ImportedData::Workout {
            sport,
            at,
            minutes,
            metres,
            kcal,
        } => (
            WORKOUT,
            workout_fields(&WorkoutDraft {
                id: String::new(),
                sport: sport.clone(),
                at: *at,
                minutes: *minutes,
                metres: *metres,
                kcal: *kcal,
                effort: 0,
                note: String::new(),
                source: source.clone(),
            })?,
        ),
        ImportedData::Weight { at, grams } => (WEIGHT, weight_fields(*at, *grams, "", source)?),
        ImportedData::Sleep { from, to } => (SLEEP, sleep_fields(*from, *to, 0, source)?),
        ImportedData::Steps { day, count } => (STEPS, steps_fields(day, *count, source)?),
    })
}

impl Core {
    /// Deletes a record. If it came from an import, what it was and its source
    /// are kept in a small record of the vault first, so that importing the
    /// same entry again does not bring it back.
    fn delete_imported(
        &self,
        vault: &super::VaultHandle,
        entries: &[VaultEntry],
        kind: &str,
        id: &str,
    ) -> Result<(), CoreError> {
        let source = of_kind(entries, kind)
            .find(|entry| entry.id == id)
            .map(|entry| Fields(entry).str("source").to_owned())
            .unwrap_or_default();
        let kept = of_kind(entries, IMPORT_GONE).any(|gone| {
            let f = Fields(gone);
            f.str("of") == kind && f.str("source") == source
        });
        if !source.is_empty() && !kept {
            let fields = pairs([("of", json!(kind)), ("source", json!(source))]);
            self.put_kind(vault, entries, IMPORT_GONE, "", fields)?;
        }
        self.delete_kind(vault, entries, kind, id)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The workouts on the days `from..=to` (at most 400), the latest first.
    pub fn workouts(
        &self,
        person: String,
        from: String,
        to: String,
        zone: String,
    ) -> Result<Vec<WorkoutInfo>, CoreError> {
        let zone = zone_of(&zone)?;
        let days = range(&from, &to)?;
        let (_, entries) = self.area_records(&person, HealthArea::Fitness)?;
        let mut found = in_days(
            of_kind(&entries, WORKOUT).filter_map(workout_of),
            |w| w.at,
            days,
            zone,
        );
        found.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
        Ok(found)
    }

    /// Adds a workout, or replaces the one with the draft's `id`.
    pub fn save_workout(&self, person: String, draft: WorkoutDraft) -> Result<String, CoreError> {
        let fields = workout_fields(&draft)?;
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.put_kind(&vault, &entries, WORKOUT, &draft.id, fields)
    }

    pub fn delete_workout(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.delete_imported(&vault, &entries, WORKOUT, &id)
    }

    /// The weights on the days `from..=to` (at most 400), the latest first.
    pub fn weights(
        &self,
        person: String,
        from: String,
        to: String,
        zone: String,
    ) -> Result<Vec<WeightInfo>, CoreError> {
        let zone = zone_of(&zone)?;
        let days = range(&from, &to)?;
        let (_, entries) = self.area_records(&person, HealthArea::Fitness)?;
        let mut found = in_days(
            of_kind(&entries, WEIGHT).filter_map(weight_of),
            |w| w.at,
            days,
            zone,
        );
        found.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
        Ok(found)
    }

    pub fn save_weight(&self, person: String, draft: WeightDraft) -> Result<String, CoreError> {
        let fields = weight_fields(draft.at, draft.grams, &draft.note, &draft.source)?;
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.put_kind(&vault, &entries, WEIGHT, &draft.id, fields)
    }

    pub fn delete_weight(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.delete_imported(&vault, &entries, WEIGHT, &id)
    }

    /// The sleeps that ended on the days `from..=to` (at most 400), the
    /// latest first.
    pub fn sleeps(
        &self,
        person: String,
        from: String,
        to: String,
        zone: String,
    ) -> Result<Vec<SleepInfo>, CoreError> {
        let zone = zone_of(&zone)?;
        let days = range(&from, &to)?;
        let (_, entries) = self.area_records(&person, HealthArea::Fitness)?;
        let mut found = in_days(
            of_kind(&entries, SLEEP).filter_map(sleep_of),
            |s| s.to,
            days,
            zone,
        );
        found.sort_by(|a, b| (b.to, &b.id).cmp(&(a.to, &a.id)));
        Ok(found)
    }

    pub fn save_sleep(&self, person: String, draft: SleepDraft) -> Result<String, CoreError> {
        let fields = sleep_fields(draft.from, draft.to, draft.quality, &draft.source)?;
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.put_kind(&vault, &entries, SLEEP, &draft.id, fields)
    }

    pub fn delete_sleep(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.delete_imported(&vault, &entries, SLEEP, &id)
    }

    /// The steps of each day `from..=to` (at most 400) that has any, the
    /// latest day first. Of several records for a day the largest count is
    /// the day's.
    pub fn steps(
        &self,
        person: String,
        from: String,
        to: String,
    ) -> Result<Vec<StepsInfo>, CoreError> {
        let (from, to) = range(&from, &to)?;
        let (_, entries) = self.area_records(&person, HealthArea::Fitness)?;
        let mut found: Vec<StepsInfo> = steps_per_day(&entries)
            .into_values()
            .filter(|steps| {
                steps
                    .day
                    .parse::<Day>()
                    .is_ok_and(|day| (from..=to).contains(&day))
            })
            .collect();
        found.reverse();
        Ok(found)
    }

    pub fn save_steps(&self, person: String, draft: StepsDraft) -> Result<String, CoreError> {
        let fields = steps_fields(&draft.day, draft.count, &draft.source)?;
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.put_kind(&vault, &entries, STEPS, &draft.id, fields)
    }

    pub fn delete_steps(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        self.delete_imported(&vault, &entries, STEPS, &id)
    }

    /// Adds what a health service delivered and the vault does not hold yet
    /// by its `source` id, and has not held and lost to a deletion; returns
    /// how many were added or, for steps, updated. Everything is checked
    /// first: one bad entry adds none.
    pub fn fitness_import(
        &self,
        person: String,
        entries: Vec<ImportedEntry>,
    ) -> Result<u32, CoreError> {
        if entries.len() > MAX_IMPORT {
            return Err(invalid(format!(
                "an import holds at most {MAX_IMPORT} entries"
            )));
        }
        let checked = entries
            .iter()
            .map(imported_fields)
            .collect::<Result<Vec<_>, _>>()?;
        let (vault, held) = self.area_records(&person, HealthArea::Fitness)?;
        let mut added = 0;
        let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (entry, (kind, fields)) in entries.iter().zip(checked) {
            if known(&held, entry) || !seen.insert((kind, &entry.source)) {
                continue;
            }
            // A higher count of a day updates the one record of it.
            let update = steps_of_source(&held, entry).map(|held| held.id.clone());
            self.put_kind(&vault, &held, kind, update.as_deref().unwrap_or(""), fields)?;
            added += 1;
        }
        Ok(added)
    }

    /// What the fitness screen draws, as of `today`.
    pub fn fitness_overview(
        &self,
        person: String,
        today: String,
        zone: String,
    ) -> Result<FitnessOverview, CoreError> {
        let zone = zone_of(&zone)?;
        let today = day_of(&today, "today")?;
        let (vault, entries) = self.area_records(&person, HealthArea::Fitness)?;
        let up_to_today = |at: i64| day_at(at, zone).is_some_and(|day| day <= today);
        let week_start = today
            .plus_days(-i64::from(today.weekday() - 1))
            .ok_or_else(|| invalid("today is too early"))?;

        let workouts: Vec<WorkoutInfo> = of_kind(&entries, WORKOUT)
            .filter_map(workout_of)
            .filter(|w| up_to_today(w.at))
            .collect();
        let mut per_day = Vec::new();
        let mut per_sport: BTreeMap<String, u32> = BTreeMap::new();
        for n in 0..7 {
            let day = week_start.plus_days(n).unwrap_or(week_start);
            let mut minutes = 0;
            for w in workouts.iter().filter(|w| day_at(w.at, zone) == Some(day)) {
                minutes += w.minutes;
                *per_sport.entry(w.sport.clone()).or_default() += w.minutes;
            }
            per_day.push(DayMinutes {
                day: day.to_string(),
                minutes,
            });
        }
        let mut minutes_per_sport: Vec<SportMinutes> = per_sport
            .into_iter()
            .map(|(sport, minutes)| SportMinutes { sport, minutes })
            .collect();
        minutes_per_sport.sort_by(|a, b| b.minutes.cmp(&a.minutes).then(a.sport.cmp(&b.sport)));

        let steps = steps_per_day(&entries);
        let steps_per_day = (-6..=0)
            .filter_map(|n| today.plus_days(n))
            .map(|day| DaySteps {
                day: day.to_string(),
                count: steps.get(&day.to_string()).map_or(0, |s| s.count),
            })
            .collect();

        let mut weights: Vec<WeightInfo> = of_kind(&entries, WEIGHT)
            .filter_map(weight_of)
            .filter(|w| up_to_today(w.at))
            .collect();
        weights.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        let weight = weights.last().cloned();
        let window = today.plus_days(-CHANGE_DAYS);
        let weight_change_grams = weight.as_ref().and_then(|latest| {
            let first = weights
                .iter()
                .find(|w| day_at(w.at, zone).is_some_and(|day| Some(day) >= window))?;
            (first.id != latest.id)
                .then(|| i32::try_from(i64::from(latest.grams) - i64::from(first.grams)).ok())
                .flatten()
        });
        let series_from = today.plus_days(-SERIES_DAYS);
        let mut weight_series: Vec<WeightInfo> = weights
            .iter()
            .filter(|w| day_at(w.at, zone).is_some_and(|day| Some(day) >= series_from))
            .cloned()
            .collect();
        let excess = weight_series.len().saturating_sub(SERIES_POINTS);
        weight_series.drain(..excess);

        let mut sleeps: Vec<SleepInfo> = of_kind(&entries, SLEEP)
            .filter_map(sleep_of)
            .filter(|s| up_to_today(s.to))
            .collect();
        sleeps.sort_by(|a, b| (a.to, &a.id).cmp(&(b.to, &b.id)));
        let week_ago = today.plus_days(-6);
        let recent: Vec<u32> = sleeps
            .iter()
            .filter(|s| day_at(s.to, zone).is_some_and(|day| Some(day) >= week_ago))
            .map(|s| s.minutes)
            .collect();
        let sleep_average_minutes = u32::try_from(recent.len())
            .ok()
            .filter(|count| *count > 0)
            .map(|count| recent.iter().sum::<u32>() / count);

        let weeks: BTreeSet<Day> = workouts
            .iter()
            .filter_map(|w| day_at(w.at, zone))
            .filter_map(|day| day.plus_days(-i64::from(day.weekday() - 1)))
            .collect();
        let mut week = if weeks.contains(&week_start) {
            Some(week_start)
        } else {
            week_start.plus_days(-7)
        };
        let mut streak_weeks = 0;
        while let Some(monday) = week.filter(|monday| weeks.contains(monday)) {
            streak_weeks += 1;
            week = monday.plus_days(-7);
        }

        Ok(FitnessOverview {
            week_start: week_start.to_string(),
            week_minutes: per_day.iter().map(|d| d.minutes).sum(),
            minutes_per_day: per_day,
            minutes_per_sport,
            steps_per_day,
            weight,
            weight_change_grams,
            weight_series,
            last_sleep: sleeps.last().cloned(),
            sleep_average_minutes,
            streak_weeks,
            can_write: vault.can_write,
        })
    }
}
