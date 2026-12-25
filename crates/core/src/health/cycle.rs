//! The cycle diary, in the person's cycle vault, and the forecast that a
//! partner may be given in a vault of its own.
//!
//! What the diary says about the weeks to come is `lafamilia_model::cycle`'s
//! (counting, and a range: never contraception, and every forecast says so).
//! A partner who is shared "dates and forecast only" holds the key of the
//! forecast vault and nothing else: it has the last start and the rhythm,
//! no symptoms, mood, tests or fertile days, and none of those are ever
//! written there. The forecast is written while somebody is shared, and not
//! while nobody is.

use std::collections::BTreeMap;

use lafamilia_model::Day;
use lafamilia_model::cycle::{self, LENGTHS, Period, Rhythm};
use serde_json::{Value, json};

use super::fields::{
    Fields, MAX_LIST, MAX_NOTE, MS_PER_DAY, day_at, day_of, ids, invalid, no_such, of_kind, pairs,
    range, short, within,
};
use super::{HealthArea, HealthProblem, VaultEntry, VaultHandle};
use crate::family::now_millis;
use crate::{Core, CoreError};

const CYCLE_DAY: &str = "cycle_day";
const SETTINGS: &str = "cycle_settings";
const FORECAST: &str = "cycle_forecast";

const SYMPTOMS: [&str; 12] = [
    "cramps",
    "headache",
    "bloating",
    "back_pain",
    "breast_tenderness",
    "nausea",
    "tired",
    "acne",
    "cravings",
    "mood_swings",
    "sleepless",
    "other",
];
const TESTS: [&str; 3] = ["", "positive", "negative"];
const MAX_FLOW: u32 = 4;
const MAX_CENTI: u32 = 4500;
const MIN_CENTI: u32 = 3000;
/// How many past cycles an overview lists.
const PAST_CYCLES: usize = 12;
/// A rhythm outside these is not one a forecast is made from.
const MAX_LENGTH: u32 = 200;

/// What a day of the diary can name as a symptom, in the order they are
/// shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn cycle_symptoms() -> Vec<String> {
    ids(&SYMPTOMS)
}

/// What a day of the diary records: flow 0 none, 1 spotting, 2 light,
/// 3 medium, 4 heavy. What several records say of one day is merged, and for
/// each field the later one wins.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleDayInfo {
    /// `YYYY-MM-DD`.
    pub day: String,
    pub flow: u8,
    /// Ids from [`cycle_symptoms`].
    pub symptoms: Vec<String>,
    /// 1 to 5; 0: not said.
    pub mood: u8,
    /// Morning temperature in hundredths of a degree; 0: not taken.
    pub centi: u32,
    /// An ovulation test: `positive`, `negative` or empty.
    pub lh: String,
    /// A pregnancy test: `positive`, `negative` or empty.
    pub pregnancy: String,
    pub note: String,
}

/// What a person says of a day. A field left `None` is not touched, so two
/// phones that each say something of the same day lose nothing. To take a
/// value back: flow 0, an empty list or text, mood 0, temperature 0.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleDayDraft {
    pub day: String,
    /// 0 to 4.
    pub flow: Option<u8>,
    pub symptoms: Option<Vec<String>>,
    /// 0 to 5.
    pub mood: Option<u8>,
    /// 0, or 3000 to 4500.
    pub centi: Option<u32>,
    pub lh: Option<String>,
    pub pregnancy: Option<String>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleSettings {
    /// The diary is in use. Nothing is written to it before.
    pub enabled: bool,
}

/// What the caller may do with a person's cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum CycleAccess {
    /// The person, or a guardian: reads and writes.
    Owner,
    /// Shared "everything": reads.
    FullReader,
    /// Shared "dates and forecast only".
    ForecastReader,
}

/// Days of a period, both included.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CyclePeriod {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleRhythm {
    pub typical: u32,
    pub shortest: u32,
    pub longest: u32,
    /// How long a period usually lasts.
    pub period_days: u32,
}

/// When the next period is likely to start.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleForecastInfo {
    pub earliest: String,
    pub likely: String,
    pub latest: String,
    /// Roughly, the days around ovulation. `None` for somebody who is
    /// shared the forecast only.
    pub fertile: Option<CyclePeriod>,
    /// The cycles differ so much that the range says little.
    pub irregular: bool,
    /// Days since `latest`; 0 while it has not passed.
    pub late_days: u32,
    /// Always true: the screen shows the notice that this is no
    /// contraception (`health_cycle_notice`).
    pub contraception_notice: bool,
}

/// A cycle that began on `start`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct PastCycle {
    pub start: String,
    /// Days to the next start; `None` for the latest, which is not over.
    pub days: Option<u32>,
    /// How many days its period lasted.
    pub period_days: u32,
    /// Whether the length counts for the rhythm: lengths outside 15 to 60
    /// days are a period nobody wrote down.
    pub counted: bool,
}

/// What the cycle screen draws.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleOverview {
    pub access: CycleAccess,
    /// The diary is in use. For somebody who is shared the forecast only:
    /// a forecast exists.
    pub enabled: bool,
    /// Counted from the first day of the latest period, which is day 1.
    pub day_of_cycle: Option<u32>,
    /// A period that goes on: its last day is today or yesterday.
    pub current_period: Option<CyclePeriod>,
    /// The latest period that is over.
    pub last_period: Option<CyclePeriod>,
    /// `None` while there are fewer than two cycles to compare.
    pub rhythm: Option<CycleRhythm>,
    pub forecast: Option<CycleForecastInfo>,
    /// The newest first, at most twelve. Empty for somebody who is shared
    /// the forecast only.
    pub cycles: Vec<PastCycle>,
    /// What today's entry says. Never for somebody who is shared the
    /// forecast only.
    pub today: Option<CycleDayInfo>,
}

fn period_of(period: Period) -> CyclePeriod {
    CyclePeriod {
        start: period.start.to_string(),
        end: period.end.to_string(),
    }
}

fn rhythm_of(rhythm: Rhythm) -> Option<CycleRhythm> {
    let length = |days: i64| u32::try_from(days).ok();
    Some(CycleRhythm {
        typical: length(rhythm.typical)?,
        shortest: length(rhythm.shortest)?,
        longest: length(rhythm.longest)?,
        period_days: length(rhythm.period_days)?,
    })
}

fn forecast_of(
    last_start: Day,
    rhythm: Rhythm,
    today: Day,
    fertile: bool,
) -> Option<CycleForecastInfo> {
    let next = cycle::forecast(last_start, rhythm, today)?;
    Some(CycleForecastInfo {
        earliest: next.earliest.to_string(),
        likely: next.likely.to_string(),
        latest: next.latest.to_string(),
        fertile: fertile.then(|| period_of(next.fertile)),
        irregular: next.irregular,
        late_days: u32::try_from(next.late_days).unwrap_or(0),
        contraception_notice: next.contraception_notice,
    })
}

/// The order records are told in: the later one wins.
fn saved_at(entry: &VaultEntry) -> (i64, &str) {
    (Fields(entry).int("saved").unwrap_or(0), &entry.id)
}

/// The records of a kind, the one that was saved last at the end.
fn by_saved<'a>(entries: &'a [VaultEntry], kind: &'a str) -> Vec<&'a VaultEntry> {
    let mut found: Vec<&VaultEntry> = of_kind(entries, kind).collect();
    found.sort_by_key(|entry| saved_at(entry));
    found
}

/// What several records say of one field: the answer that was given last.
/// Each answer carries when it was given (`said_<field>`), since the `saved`
/// of a whole record would lift its old answers above newer ones of another
/// record. Where that is not there, it is as old as its record.
fn last_said<T>(
    entries: &[&VaultEntry],
    field: &str,
    read: impl Fn(&Fields<'_>) -> Option<T>,
) -> Option<T> {
    let said = format!("said_{field}");
    entries
        .iter()
        .filter_map(|entry| {
            let f = Fields(entry);
            let at = f.int(&said).or_else(|| f.int("saved")).unwrap_or(0);
            read(&f).map(|value| ((at, entry.id.as_str()), value))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .map(|(_, value)| value)
}

/// What each day of the diary says, the records of a day merged field by
/// field. A day that says nothing is left out.
fn merged_days(entries: &[VaultEntry]) -> BTreeMap<Day, CycleDayInfo> {
    let mut days: BTreeMap<Day, CycleDayInfo> = BTreeMap::new();
    let mut of_day: BTreeMap<Day, Vec<&VaultEntry>> = BTreeMap::new();
    for entry in of_kind(entries, CYCLE_DAY) {
        if let Some(day) = Fields(entry).day("day") {
            of_day.entry(day).or_default().push(entry);
        }
    }
    for (day, entries) in of_day {
        let mut info = CycleDayInfo {
            day: day.to_string(),
            flow: 0,
            symptoms: Vec::new(),
            mood: 0,
            centi: 0,
            lh: String::new(),
            pregnancy: String::new(),
            note: String::new(),
        };
        // For each field what was said last, of what can be read.
        if let Some(flow) = last_said(&entries, "flow", |f| f.small("flow", MAX_FLOW)) {
            info.flow = u8::try_from(flow).unwrap_or(0);
        }
        if let Some(symptoms) = last_said(&entries, "symptoms", |f| {
            f.has("symptoms").then(|| f.list("symptoms"))
        }) {
            info.symptoms = symptoms
                .into_iter()
                .filter(|id| SYMPTOMS.contains(&id.as_str()))
                .collect();
        }
        if let Some(mood) = last_said(&entries, "mood", |f| f.small("mood", 5)) {
            info.mood = u8::try_from(mood).unwrap_or(0);
        }
        if let Some(centi) = last_said(&entries, "centi", |f| {
            f.small("centi", MAX_CENTI)
                .filter(|c| *c == 0 || *c >= MIN_CENTI)
        }) {
            info.centi = centi;
        }
        for (field, slot) in [("lh", &mut info.lh), ("pregnancy", &mut info.pregnancy)] {
            if let Some(test) = last_said(&entries, field, |f| {
                (f.has(field) && TESTS.contains(&f.str(field))).then(|| f.str(field).to_owned())
            }) {
                *slot = test;
            }
        }
        if let Some(note) = last_said(&entries, "note", |f| {
            f.has("note").then(|| f.str("note").to_owned())
        }) {
            info.note = note;
        }
        days.insert(day, info);
    }
    days.retain(|_, info| {
        info.flow > 0
            || !info.symptoms.is_empty()
            || info.mood > 0
            || info.centi > 0
            || !info.lh.is_empty()
            || !info.pregnancy.is_empty()
            || !info.note.is_empty()
    });
    days
}

/// The periods and the rhythm of the days up to `until`.
fn periods_up_to(days: &BTreeMap<Day, CycleDayInfo>, until: Day) -> (Vec<Period>, Option<Rhythm>) {
    let diary: Vec<(Day, u8)> = days
        .iter()
        .filter(|(day, _)| **day <= until)
        .map(|(day, info)| (*day, info.flow))
        .collect();
    let periods = cycle::periods(&diary);
    let rhythm = cycle::rhythm(&periods);
    (periods, rhythm)
}

fn enabled_in(entries: &[VaultEntry]) -> bool {
    by_saved(entries, SETTINGS)
        .into_iter()
        .rev()
        .find_map(|entry| Fields(entry).flag("enabled"))
        .unwrap_or(false)
}

/// What the forecast vault holds: the last start and the rhythm.
fn forecast_record(entries: &[VaultEntry]) -> Option<(Day, Rhythm)> {
    let record = |entry: &VaultEntry| {
        let f = Fields(entry);
        let length = |field| f.small(field, MAX_LENGTH).map(i64::from).filter(|n| *n > 0);
        Some((
            f.day("last_start")?,
            Rhythm {
                typical: length("typical")?,
                shortest: length("shortest")?,
                longest: length("longest")?,
                period_days: length("period_days")?,
            },
        ))
    };
    of_kind(entries, FORECAST)
        .filter_map(record)
        .max_by_key(|(last_start, _)| *last_start)
}

/// What the migraine diary may show beside an attack: the number of each day
/// of `from..=to` in its cycle, counted from the start of the period before
/// it ("day 27"). A day with no period start before it, or more than the
/// longest cycle there can be after it, has none. `None` while the diary is
/// turned off. Nothing is written, and no window, forecast or label is made.
pub(super) fn cycle_numbers(
    entries: &[VaultEntry],
    from: Day,
    to: Day,
) -> Option<BTreeMap<Day, u32>> {
    if !enabled_in(entries) {
        return None;
    }
    let (periods, _) = periods_up_to(&merged_days(entries), to);
    let longest = *cycle::LENGTHS.end();
    let mut numbers = BTreeMap::new();
    let mut day = from;
    while day <= to {
        if let Some(period) = periods.iter().rev().find(|period| period.start <= day) {
            let number = day.days_since(period.start) + 1;
            if number <= longest {
                numbers.insert(day, u32::try_from(number).unwrap_or(0));
            }
        }
        let Some(next) = day.plus_days(1) else { break };
        day = next;
    }
    Some(numbers)
}

impl Core {
    /// The cycle vault, or why it cannot be had.
    fn cycle_records(&self, person: &str) -> Result<(VaultHandle, Vec<VaultEntry>), CoreError> {
        self.area_records(person, HealthArea::Cycle)
    }

    /// Writes the forecast vault's record to say what the diary says now, if
    /// somebody is shared the forecast; while nobody is, nothing is written.
    /// A record that has gone stale (the diary no longer allows a forecast,
    /// or is turned off) is deleted.
    pub(crate) fn publish_forecast(&self, person: &str) -> Result<(), CoreError> {
        let vault = match self.area(person, HealthArea::CycleForecast) {
            Ok(vault) if vault.can_write => vault,
            Ok(_)
            | Err(CoreError::Health {
                problem: HealthProblem::NotAllowed,
            }) => return Ok(()),
            Err(other) => return Err(other),
        };
        if !self.vault_has_readers(&vault.id)? {
            return Ok(());
        }
        let held = self.vault_records(&vault)?.records;
        let (_, entries) = self.cycle_records(person)?;
        // A day or so ahead of UTC covers every zone.
        let until = day_at(i64::try_from(now_millis()).unwrap_or(0) + MS_PER_DAY, "UTC")
            .ok_or_else(|| invalid("the clock is wrong"))?;
        let (periods, rhythm) = periods_up_to(&merged_days(&entries), until);
        let wanted = match (enabled_in(&entries), periods.last(), rhythm) {
            (true, Some(last), Some(rhythm)) => Some((last.start, rhythm)),
            _ => None,
        };
        let current = forecast_slot(&held);
        match (wanted, current) {
            (Some((last_start, rhythm)), current) => {
                if current.is_some_and(|(_, held)| {
                    forecast_record(std::slice::from_ref(held)) == Some((last_start, rhythm))
                }) {
                    return Ok(());
                }
                let id = match current {
                    Some((id, _)) => id.to_owned(),
                    None => self.new_record_id()?,
                };
                self.vault_put(
                    &vault,
                    &id,
                    pairs([
                        ("kind", json!(FORECAST)),
                        ("last_start", json!(last_start.to_string())),
                        ("typical", json!(rhythm.typical)),
                        ("shortest", json!(rhythm.shortest)),
                        ("longest", json!(rhythm.longest)),
                        ("period_days", json!(rhythm.period_days)),
                    ]),
                )
            }
            (None, Some((id, _))) => self.vault_delete(&vault, id),
            (None, None) => Ok(()),
        }
    }
}

/// The record of the forecast vault to keep up to date: the one with the
/// smallest id.
fn forecast_slot(entries: &[VaultEntry]) -> Option<(&str, &VaultEntry)> {
    of_kind(entries, FORECAST)
        .min_by_key(|entry| entry.id.as_str())
        .map(|entry| (entry.id.as_str(), entry))
}

fn day_fields(draft: &CycleDayDraft) -> Result<Vec<(String, Value)>, CoreError> {
    let mut fields = Vec::new();
    if let Some(flow) = draft.flow {
        fields.push(("flow", json!(within(flow.into(), 0, MAX_FLOW, "the flow")?)));
    }
    if let Some(symptoms) = &draft.symptoms {
        if symptoms.len() > MAX_LIST {
            return Err(invalid(format!("a day has at most {MAX_LIST} symptoms")));
        }
        let mut chosen: Vec<&str> = Vec::new();
        for id in symptoms {
            let id = super::fields::one_of(id, &SYMPTOMS, "a symptom")?;
            let id = SYMPTOMS
                .iter()
                .find(|known| **known == id)
                .copied()
                .unwrap_or("other");
            if !chosen.contains(&id) {
                chosen.push(id);
            }
        }
        fields.push(("symptoms", json!(chosen)));
    }
    if let Some(mood) = draft.mood {
        fields.push(("mood", json!(within(mood.into(), 0, 5, "the mood")?)));
    }
    if let Some(centi) = draft.centi {
        if centi != 0 {
            within(centi, MIN_CENTI, MAX_CENTI, "the temperature")?;
        }
        fields.push(("centi", json!(centi)));
    }
    for (name, test) in [("lh", &draft.lh), ("pregnancy", &draft.pregnancy)] {
        if let Some(test) = test {
            fields.push((
                name,
                json!(super::fields::one_of(test, &TESTS, "a test result")?),
            ));
        }
    }
    if let Some(note) = &draft.note {
        fields.push(("note", json!(short(note, MAX_NOTE, "a note")?)));
    }
    if fields.is_empty() {
        return Err(invalid("a day says something"));
    }
    Ok(pairs_of(fields))
}

fn pairs_of(fields: Vec<(&str, Value)>) -> Vec<(String, Value)> {
    fields
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value))
        .collect()
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Whether the diary is in use.
    pub fn cycle_settings(&self, person: String) -> Result<CycleSettings, CoreError> {
        let (_, entries) = self.cycle_records(&person)?;
        Ok(CycleSettings {
            enabled: enabled_in(&entries),
        })
    }

    /// Turns the diary on or off. Turning it off keeps what is in it and
    /// takes the forecast from anybody it was shared with.
    pub fn save_cycle_settings(
        &self,
        person: String,
        settings: CycleSettings,
    ) -> Result<(), CoreError> {
        let (vault, entries) = self.cycle_records(&person)?;
        let id = of_kind(&entries, SETTINGS)
            .min_by_key(|entry| entry.id.as_str())
            .map_or(String::new(), |entry| entry.id.clone());
        self.put_kind(
            &vault,
            &entries,
            SETTINGS,
            &id,
            pairs([
                ("enabled", json!(settings.enabled)),
                ("saved", json!(i64::try_from(now_millis()).unwrap_or(0))),
            ]),
        )?;
        self.publish_forecast(&person)
    }

    /// The days `from..=to` (at most 400) that say something, the oldest
    /// first. Only for somebody who holds the cycle vault.
    pub fn cycle_days(
        &self,
        person: String,
        from: String,
        to: String,
    ) -> Result<Vec<CycleDayInfo>, CoreError> {
        let (from, to) = range(&from, &to)?;
        let (_, entries) = self.cycle_records(&person)?;
        Ok(merged_days(&entries)
            .into_iter()
            .filter(|(day, _)| (from..=to).contains(day))
            .map(|(_, info)| info)
            .collect())
    }

    /// Says something of a day. The fields the draft leaves out stay as they
    /// are. Refused while the diary is turned off.
    pub fn save_cycle_day(&self, person: String, draft: CycleDayDraft) -> Result<(), CoreError> {
        let day = day_of(&draft.day, "the day")?;
        let mut fields = day_fields(&draft)?;
        let (vault, entries) = self.cycle_records(&person)?;
        if !enabled_in(&entries) {
            return Err(invalid("the cycle diary is turned off"));
        }
        let now = json!(i64::try_from(now_millis()).unwrap_or(0));
        for said in fields
            .iter()
            .map(|(name, _)| format!("said_{name}"))
            .collect::<Vec<_>>()
        {
            fields.push((said, now.clone()));
        }
        // The first record of the day is the one to add to, so that phones
        // that have synced share it; phones that were apart each made one,
        // and a read merges them.
        let id = of_kind(&entries, CYCLE_DAY)
            .filter(|entry| Fields(entry).day("day") == Some(day))
            .map(|entry| entry.id.as_str())
            .min()
            .unwrap_or_default()
            .to_owned();
        // Only what was said now is written: nothing else gets a new date,
        // neither here nor by the merge between two phones. `saved` dates
        // the answers of a record that carry none, so it is never raised.
        if id.is_empty() {
            fields.push(("day".to_owned(), json!(day.to_string())));
            fields.push(("saved".to_owned(), now));
        }
        self.put_kind(&vault, &entries, CYCLE_DAY, &id, fields)?;
        self.publish_forecast(&person)
    }

    /// Takes everything back that was said of a day.
    pub fn delete_cycle_day(&self, person: String, day: String) -> Result<(), CoreError> {
        let day = day_of(&day, "the day")?;
        let (vault, entries) = self.cycle_records(&person)?;
        let of_day: Vec<&VaultEntry> = of_kind(&entries, CYCLE_DAY)
            .filter(|entry| Fields(entry).day("day") == Some(day))
            .collect();
        if of_day.is_empty() {
            return Err(no_such("day"));
        }
        for entry in of_day {
            self.vault_delete(&vault, &entry.id)?;
        }
        self.publish_forecast(&person)
    }

    /// What the cycle screen draws, as of `today`. For the person, a
    /// guardian, somebody who is shared everything, or somebody who is
    /// shared the forecast only: the last gets no day's entry, no past
    /// cycles and no fertile days.
    pub fn cycle_overview(
        &self,
        person: String,
        today: String,
    ) -> Result<CycleOverview, CoreError> {
        let today = day_of(&today, "today")?;
        match self.area_records(&person, HealthArea::Cycle) {
            Ok((vault, entries)) => Ok(full_overview(
                if vault.can_write {
                    CycleAccess::Owner
                } else {
                    CycleAccess::FullReader
                },
                &entries,
                today,
            )),
            Err(CoreError::Health {
                problem: HealthProblem::NotAllowed,
            }) => {
                let (_, entries) = self.area_records(&person, HealthArea::CycleForecast)?;
                Ok(forecast_overview(&entries, today))
            }
            Err(other) => Err(other),
        }
    }
}

fn full_overview(access: CycleAccess, entries: &[VaultEntry], today: Day) -> CycleOverview {
    let days = merged_days(entries);
    let (periods, rhythm) = periods_up_to(&days, today);
    let latest = periods.last().copied();
    let running = latest.filter(|period| today.days_since(period.end) <= 1);
    let last_over = periods
        .iter()
        .rev()
        .find(|period| Some(**period) != running)
        .copied();
    let forecast = latest
        .zip(rhythm)
        .and_then(|(latest, rhythm)| forecast_of(latest.start, rhythm, today, true));
    let cycles = periods
        .iter()
        .enumerate()
        .map(|(n, period)| {
            let length = periods
                .get(n + 1)
                .map(|next| next.start.days_since(period.start));
            PastCycle {
                start: period.start.to_string(),
                days: length.and_then(|days| u32::try_from(days).ok()),
                period_days: u32::try_from(period.days()).unwrap_or(0),
                counted: length.is_some_and(|days| LENGTHS.contains(&days)),
            }
        })
        .rev()
        .take(PAST_CYCLES)
        .collect();
    CycleOverview {
        access,
        enabled: enabled_in(entries),
        day_of_cycle: latest
            .and_then(|period| u32::try_from(today.days_since(period.start) + 1).ok())
            .filter(|n| *n >= 1),
        current_period: running.map(period_of),
        last_period: last_over.map(period_of),
        rhythm: rhythm.and_then(rhythm_of),
        forecast,
        cycles,
        today: days.get(&today).cloned(),
    }
}

/// What a partner sees from the forecast vault alone: a last start and a
/// rhythm. A period is taken to last as long as it usually does.
fn forecast_overview(entries: &[VaultEntry], today: Day) -> CycleOverview {
    let record = forecast_record(entries);
    let period = record.and_then(|(start, rhythm)| {
        Some(Period {
            start,
            end: start.plus_days(rhythm.period_days - 1)?,
        })
    });
    let running =
        period.filter(|period| period.start <= today && today.days_since(period.end) <= 1);
    CycleOverview {
        access: CycleAccess::ForecastReader,
        enabled: record.is_some(),
        day_of_cycle: record
            .and_then(|(start, _)| u32::try_from(today.days_since(start) + 1).ok())
            .filter(|n| *n >= 1),
        current_period: running.map(period_of),
        last_period: period
            .filter(|period| Some(*period) != running && period.start <= today)
            .map(period_of),
        rhythm: record.and_then(|(_, rhythm)| rhythm_of(rhythm)),
        forecast: record.and_then(|(start, rhythm)| forecast_of(start, rhythm, today, false)),
        cycles: Vec::new(),
        today: None,
    }
}
