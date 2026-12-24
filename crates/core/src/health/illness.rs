//! Illness and medication: episodes with symptoms and temperatures, the
//! medicines and their doses, vaccinations and doctor's visits, in the
//! person's illness vault.
//!
//! A dose is a medication, a day and a time. Whoever gives it writes an
//! `intake`; intakes are only added, so two people who both gave the dose
//! both show. Doses ring while the phone is locked: [`Core::reminders`]
//! opens the vault for a moment with a temporary session and drops it again.

use std::collections::BTreeSet;

use lafamilia_model::{Day, Repeat, Series, Time, local_ms, utc_day};
use serde_json::{Value, json};

use super::fields::{
    Fields, MAX_LIST, MAX_NOTE, day_at, day_of, day_or_none, ids, invalid, moment, name_of,
    no_such, of_kind, one_of, pairs, range, short, time_of, within,
};
use super::{HealthArea, HealthProblem, Session, Stored, VaultEntry, keys, problem, trust};
use crate::calendar::zone_of;
use crate::calendar::{AgendaKind, Reminder};
use crate::family::now_millis;
use crate::repeat::RepeatRule;
use crate::{Core, CoreError};

const EPISODE: &str = "episode";
const SYMPTOM: &str = "symptom";
const TEMPERATURE: &str = "temperature";
const MEDICATION: &str = "medication";
const INTAKE: &str = "intake";
const VACCINATION: &str = "vaccination";
const VISIT: &str = "visit";

const SYMPTOMS: [&str; 13] = [
    "fever",
    "cough",
    "sore_throat",
    "runny_nose",
    "headache",
    "stomach_ache",
    "nausea",
    "vomiting",
    "diarrhoea",
    "rash",
    "earache",
    "tired",
    "other",
];
const MAX_TIMES: usize = 12;
const MAX_UPCOMING_VISITS: usize = 20;
/// A vaccination is "soon" this many days before it is due.
const SOON_DAYS: i64 = 30;
/// Doses are found within this many days of a range asked for, so that a
/// zone's offset can not hide one.
const ZONE_DAYS: i64 = 2;
const STATE_TAKEN: &str = "taken";
const STATE_SKIPPED: &str = "skipped";

/// What an illness can show, in the order they are listed.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn illness_symptoms() -> Vec<String> {
    ids(&SYMPTOMS)
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EpisodeInfo {
    pub id: String,
    pub name: String,
    /// `YYYY-MM-DD`.
    pub from: String,
    /// The last day; empty while it goes on.
    pub to: String,
    pub note: String,
}

/// An illness as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EpisodeDraft {
    pub id: String,
    pub name: String,
    pub from: String,
    /// Empty while it goes on.
    pub to: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SymptomInfo {
    pub id: String,
    pub episode: String,
    pub at: i64,
    /// One of [`illness_symptoms`].
    pub name: String,
    /// 1 mild, 2 moderate, 3 severe.
    pub severity: u8,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SymptomDraft {
    pub id: String,
    pub episode: String,
    pub at: i64,
    pub name: String,
    pub severity: u8,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TemperatureInfo {
    pub id: String,
    pub episode: String,
    pub at: i64,
    /// Hundredths of a degree Celsius: 3850 is 38.5.
    pub centi: u32,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TemperatureDraft {
    pub id: String,
    pub episode: String,
    pub at: i64,
    /// 3000 to 4500.
    pub centi: u32,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MedicationInfo {
    pub id: String,
    pub name: String,
    pub dose: String,
    /// `HH:MM`, in the order of the day. None: taken as needed.
    pub times: Vec<String>,
    /// On which days of its course a dose is due, counted from `from`.
    /// `Never` is the first day only.
    pub repeat: RepeatRule,
    pub from: String,
    /// The last day of the course; empty: no end.
    pub to: String,
    pub paused: bool,
    /// The people whose phones remind of a dose.
    pub remind: Vec<String>,
    pub note: String,
}

/// A medicine as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MedicationDraft {
    pub id: String,
    pub name: String,
    pub dose: String,
    pub times: Vec<String>,
    /// Anything but `AfterDone`.
    pub repeat: RepeatRule,
    pub from: String,
    pub to: String,
    pub paused: bool,
    pub remind: Vec<String>,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum DoseState {
    Open,
    Taken,
    Skipped,
}

/// One dose of a day: due and open, or given or skipped by somebody. A dose
/// somebody gave twice is two entries with the same `key`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DoseInfo {
    /// `med|vault|medication|day|HH:MM`, what [`Core::answer_dose`] takes
    /// and what a reminder is keyed by. For a dose taken as needed the time
    /// is empty.
    pub key: String,
    pub medication: String,
    pub name: String,
    pub dose: String,
    /// `HH:MM`; empty: taken as needed.
    pub time: String,
    pub state: DoseState,
    /// Who answered; empty while open.
    pub by: String,
    pub at: i64,
    /// The intake's id; empty while open.
    pub intake: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum VaccinationState {
    /// Nothing more is due: no next date, or a later shot was given.
    Done,
    /// The next shot is more than 30 days off.
    Later,
    /// The next shot is due within 30 days, or today.
    Soon,
    Overdue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VaccinationInfo {
    pub id: String,
    pub name: String,
    /// The day it was given.
    pub day: String,
    pub batch: String,
    pub doctor: String,
    /// The day the next shot is due; empty: none.
    pub next: String,
    pub state: VaccinationState,
    /// Days from today to `next`; negative once it has passed.
    pub days_left: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VaccinationDraft {
    pub id: String,
    pub name: String,
    pub day: String,
    pub batch: String,
    pub doctor: String,
    pub next: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VisitInfo {
    pub id: String,
    /// The illness it belongs to; empty: none.
    pub episode: String,
    pub at: i64,
    pub doctor: String,
    pub reason: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VisitDraft {
    pub id: String,
    pub episode: String,
    pub at: i64,
    pub doctor: String,
    pub reason: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IntakeInfo {
    pub id: String,
    pub medication: String,
    pub name: String,
    pub dose: String,
    pub day: String,
    /// `HH:MM`; empty: taken as needed.
    pub time: String,
    pub at: i64,
    pub by: String,
    pub taken: bool,
}

/// One thing of an illness, as it is told in time order.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TimelineItem {
    Symptom { symptom: SymptomInfo },
    Temperature { temperature: TemperatureInfo },
    Visit { visit: VisitInfo },
    Intake { intake: IntakeInfo },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TimelineEntry {
    pub at: i64,
    pub item: TimelineItem,
}

/// An illness with everything that belongs to it in one timeline, the
/// oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EpisodeDetail {
    pub episode: EpisodeInfo,
    pub timeline: Vec<TimelineEntry>,
}

/// What the illness screen draws.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct IllnessOverview {
    /// The illness that goes on, the latest one if several.
    pub episode: Option<EpisodeInfo>,
    /// Its temperatures, the oldest first.
    pub temperatures: Vec<TemperatureInfo>,
    /// Its symptoms, the oldest first.
    pub symptoms: Vec<SymptomInfo>,
    /// Today's doses, as [`Core::medication_day`] says.
    pub doses: Vec<DoseInfo>,
    /// The medicines whose course has not ended, by name.
    pub medications: Vec<MedicationInfo>,
    /// The latest first.
    pub vaccinations: Vec<VaccinationInfo>,
    /// From today on, the next first.
    pub visits: Vec<VisitInfo>,
    pub can_write: bool,
}

// --- reading ---------------------------------------------------------------

fn episode_of(entry: &VaultEntry) -> Option<EpisodeInfo> {
    let f = Fields(entry);
    let name = f.str("name");
    (!name.is_empty()).then_some(())?;
    Some(EpisodeInfo {
        id: f.id(),
        name: name.to_owned(),
        from: f.day("from")?.to_string(),
        to: f.day("to").map(|day| day.to_string()).unwrap_or_default(),
        note: f.str("note").to_owned(),
    })
}

fn symptom_of(entry: &VaultEntry) -> Option<SymptomInfo> {
    let f = Fields(entry);
    let name = f.str("name");
    SYMPTOMS.contains(&name).then_some(())?;
    Some(SymptomInfo {
        id: f.id(),
        episode: f.str("episode").to_owned(),
        at: f.moment("at")?,
        name: name.to_owned(),
        severity: u8::try_from(f.small("severity", 3).filter(|s| *s >= 1)?).ok()?,
        note: f.str("note").to_owned(),
    })
}

fn temperature_of(entry: &VaultEntry) -> Option<TemperatureInfo> {
    let f = Fields(entry);
    Some(TemperatureInfo {
        id: f.id(),
        episode: f.str("episode").to_owned(),
        at: f.moment("at")?,
        centi: f.small("centi", 4500).filter(|c| *c >= 3000)?,
        note: f.str("note").to_owned(),
    })
}

fn medication_of(entry: &VaultEntry) -> Option<MedicationInfo> {
    let f = Fields(entry);
    let name = f.str("name");
    (!name.is_empty()).then_some(())?;
    let mut times: Vec<String> = f
        .list("times")
        .into_iter()
        .filter_map(|time| time.parse::<Time>().ok().map(|t| t.to_string()))
        .collect();
    times.sort_unstable();
    times.dedup();
    let repeat =
        f.0.fields
            .get("repeat")
            .and_then(Repeat::from_value)
            .unwrap_or_default();
    Some(MedicationInfo {
        id: f.id(),
        name: name.to_owned(),
        dose: f.str("dose").to_owned(),
        times,
        repeat: repeat.into(),
        from: f.day("from")?.to_string(),
        to: f.day("to").map(|day| day.to_string()).unwrap_or_default(),
        paused: f.flag("paused").unwrap_or(false),
        remind: f.list("remind"),
        note: f.str("note").to_owned(),
    })
}

fn intake_of(entry: &VaultEntry) -> Option<IntakeInfo> {
    let f = Fields(entry);
    let taken = match f.str("state") {
        STATE_TAKEN => true,
        STATE_SKIPPED => false,
        _ => return None,
    };
    let time = f.str("time");
    Some(IntakeInfo {
        id: f.id(),
        medication: f.str("medication").to_owned(),
        name: f.str("name").to_owned(),
        dose: f.str("dose").to_owned(),
        day: f.day("day")?.to_string(),
        time: time
            .parse::<Time>()
            .map(|t| t.to_string())
            .unwrap_or_default(),
        at: f.moment("at").unwrap_or(0),
        by: f.str("by").to_owned(),
        taken,
    })
}

fn vaccination_of(
    entry: &VaultEntry,
) -> Option<(String, Day, String, String, Option<Day>, String)> {
    let f = Fields(entry);
    let name = f.str("name");
    (!name.is_empty()).then_some(())?;
    Some((
        f.id(),
        f.day("day")?,
        f.str("batch").to_owned(),
        f.str("doctor").to_owned(),
        f.day("next"),
        name.to_owned(),
    ))
}

fn visit_of(entry: &VaultEntry) -> Option<VisitInfo> {
    let f = Fields(entry);
    Some(VisitInfo {
        id: f.id(),
        episode: f.str("episode").to_owned(),
        at: f.moment("at")?,
        doctor: f.str("doctor").to_owned(),
        reason: f.str("reason").to_owned(),
        note: f.str("note").to_owned(),
    })
}

/// Vaccinations with what is still to come: of each name only the latest
/// shot can be due.
fn vaccinations_of(entries: &[VaultEntry], today: Day) -> Vec<VaccinationInfo> {
    let mut found: Vec<_> = of_kind(entries, VACCINATION)
        .filter_map(vaccination_of)
        .collect();
    found.sort_by(|a, b| (b.1, &b.0).cmp(&(a.1, &a.0)));
    let mut named: BTreeSet<String> = BTreeSet::new();
    found
        .into_iter()
        .map(|(id, day, batch, doctor, next, name)| {
            let latest = named.insert(name.clone());
            let days_left = next
                .filter(|_| latest)
                .and_then(|next| i32::try_from(next.days_since(today)).ok());
            VaccinationInfo {
                id,
                day: day.to_string(),
                batch,
                doctor,
                next: next.map(|next| next.to_string()).unwrap_or_default(),
                state: match days_left {
                    None => VaccinationState::Done,
                    Some(left) if left < 0 => VaccinationState::Overdue,
                    Some(left) if i64::from(left) <= SOON_DAYS => VaccinationState::Soon,
                    Some(_) => VaccinationState::Later,
                },
                days_left,
                name,
            }
        })
        .collect()
}

/// Whether a dose of the medicine is due on `day`.
fn scheduled_on(med: &MedicationInfo, day: Day) -> bool {
    if med.paused || med.times.is_empty() {
        return false;
    }
    let (Ok(from), until) = (med.from.parse::<Day>(), med.to.parse::<Day>().ok()) else {
        return false;
    };
    if day < from || until.is_some_and(|until| day > until) {
        return false;
    }
    let mut series = Series::new(from, med.repeat.clone().into());
    series.until = until;
    !series.occurrences(day, day).is_empty()
}

fn dose_key(vault: &str, medication: &str, day: Day, time: &str) -> String {
    format!("med|{vault}|{medication}|{day}|{time}")
}

/// The doses of a day: each due dose once for every intake that answers it
/// (or once, open, with none), then what was taken that no schedule asks for.
fn doses_of(vault: &str, entries: &[VaultEntry], day: Day) -> Vec<DoseInfo> {
    let medications: Vec<MedicationInfo> = of_kind(entries, MEDICATION)
        .filter_map(medication_of)
        .collect();
    let today = day.to_string();
    let intakes: Vec<IntakeInfo> = of_kind(entries, INTAKE)
        .filter_map(intake_of)
        .filter(|intake| intake.day == today)
        .collect();
    let mut answered: BTreeSet<&str> = BTreeSet::new();
    let mut doses = Vec::new();
    for med in medications.iter().filter(|med| scheduled_on(med, day)) {
        for time in &med.times {
            let mut mine = intakes
                .iter()
                .filter(|intake| intake.medication == med.id && intake.time == *time)
                .peekable();
            let key = dose_key(vault, &med.id, day, time);
            if mine.peek().is_none() {
                doses.push(DoseInfo {
                    key,
                    medication: med.id.clone(),
                    name: med.name.clone(),
                    dose: med.dose.clone(),
                    time: time.clone(),
                    state: DoseState::Open,
                    by: String::new(),
                    at: 0,
                    intake: String::new(),
                });
            }
            for intake in mine {
                answered.insert(&intake.id);
                doses.push(given(vault, day, intake));
            }
        }
    }
    doses.extend(
        intakes
            .iter()
            .filter(|intake| !answered.contains(intake.id.as_str()))
            .map(|intake| given(vault, day, intake)),
    );
    doses.sort_by(|a, b| {
        (a.time.is_empty(), &a.time, &a.name, a.at).cmp(&(
            b.time.is_empty(),
            &b.time,
            &b.name,
            b.at,
        ))
    });
    doses
}

fn given(vault: &str, day: Day, intake: &IntakeInfo) -> DoseInfo {
    DoseInfo {
        key: dose_key(vault, &intake.medication, day, &intake.time),
        medication: intake.medication.clone(),
        name: intake.name.clone(),
        dose: intake.dose.clone(),
        time: intake.time.clone(),
        state: if intake.taken {
            DoseState::Taken
        } else {
            DoseState::Skipped
        },
        by: intake.by.clone(),
        at: intake.at,
        intake: intake.id.clone(),
    }
}

// --- checking --------------------------------------------------------------

/// The id of an illness of the vault.
fn episode_ref(entries: &[VaultEntry], id: &str, required: bool) -> Result<String, CoreError> {
    let id = id.trim();
    if id.is_empty() && !required {
        return Ok(String::new());
    }
    if of_kind(entries, EPISODE).any(|entry| entry.id == id) {
        Ok(id.to_owned())
    } else {
        Err(no_such("illness"))
    }
}

fn medication_fields(draft: &MedicationDraft) -> Result<Vec<(String, Value)>, CoreError> {
    let from = day_of(&draft.from, "the first day")?;
    let to = day_or_none(&draft.to, "the last day")?;
    if !to.is_empty() && to.as_str() < from.to_string().as_str() {
        return Err(invalid("the course ends on or after its first day"));
    }
    if draft.times.len() > MAX_TIMES {
        return Err(invalid(format!("a medicine has at most {MAX_TIMES} times")));
    }
    let mut times = draft
        .times
        .iter()
        .map(|time| time_of(time, "a dose time"))
        .collect::<Result<Vec<_>, _>>()?;
    times.sort_unstable();
    times.dedup();
    let repeat: Repeat = draft.repeat.clone().into();
    repeat.check().map_err(|error| invalid(error.to_string()))?;
    if matches!(repeat, Repeat::AfterDone { .. }) {
        return Err(invalid("a medicine cannot repeat after it was done"));
    }
    if draft.remind.len() > MAX_LIST {
        return Err(invalid(format!("at most {MAX_LIST} people are reminded")));
    }
    let mut remind = draft
        .remind
        .iter()
        .map(|person| name_of(person, "a person"))
        .collect::<Result<Vec<_>, _>>()?;
    remind.sort_unstable();
    remind.dedup();
    Ok(pairs([
        ("name", json!(name_of(&draft.name, "a name")?)),
        ("dose", json!(short(&draft.dose, 80, "a dose")?)),
        ("times", json!(times)),
        ("repeat", repeat.to_value()),
        ("from", json!(from.to_string())),
        ("to", json!(to)),
        ("paused", json!(draft.paused)),
        ("remind", json!(remind)),
        ("note", json!(short(&draft.note, MAX_NOTE, "a note")?)),
    ]))
}

fn intake_fields(
    med: &MedicationInfo,
    day: Day,
    time: &str,
    by: &str,
    taken: bool,
) -> Vec<(String, Value)> {
    pairs([
        ("kind", json!(INTAKE)),
        ("medication", json!(med.id)),
        ("name", json!(med.name)),
        ("dose", json!(med.dose)),
        ("day", json!(day.to_string())),
        ("time", json!(time)),
        ("at", json!(i64::try_from(now_millis()).unwrap_or(0))),
        ("by", json!(by)),
        (
            "state",
            json!(if taken { STATE_TAKEN } else { STATE_SKIPPED }),
        ),
    ])
}

/// The parts of a dose's key.
fn split_key(key: &str) -> Result<(&str, &str, Day, String), CoreError> {
    let bad = || invalid("a dose's key is med|vault|medication|day|HH:MM");
    let parts: Vec<&str> = key.split('|').collect();
    let [prefix, vault, medication, day, time] = parts[..] else {
        return Err(bad());
    };
    if prefix != "med" {
        return Err(bad());
    }
    Ok((
        vault,
        medication,
        day.parse().map_err(|_| bad())?,
        time_of(time, "a dose time").map_err(|_| bad())?,
    ))
}

impl Core {
    /// Runs `f` with the unlocked session if the phone is unlocked, and
    /// else with a temporary one made from the identity in the secure
    /// store, which is dropped when `f` is done: what it read is kept
    /// nowhere. `f` must not call anything that takes the session itself.
    fn with_keys<T>(
        &self,
        f: impl FnOnce(&mut Session, &mut Stored) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        if self.live().session.is_some() {
            return self.unlocked(f);
        }
        let mut stored = self.peek()?;
        let identity = keys::read_identity(self, &stored.person)?
            .ok_or_else(|| problem(HealthProblem::NoKeys))?;
        if stored.mine() != Some(identity.public().to_text().as_str()) {
            return Err(problem(HealthProblem::KeyChanged));
        }
        let mut session = Session::new(identity);
        session.load(&mut stored);
        f(&mut session, &mut stored)
    }

    /// The doses that come due in `from_ms..to_ms` for `person`, if they
    /// are the signed-in person: from the illness vaults, with a temporary
    /// session if the phone is locked. No keys, or none that open: none.
    pub(crate) fn medication_reminders(
        &self,
        person: &str,
        from_ms: i64,
        to_ms: i64,
        zone: &str,
    ) -> Result<Vec<Reminder>, CoreError> {
        if self.me().ok().as_deref() != Some(person) {
            return Ok(Vec::new());
        }
        let (Some(first), Some(last)) = (
            utc_day(from_ms).and_then(|day| day.plus_days(-ZONE_DAYS)),
            utc_day(to_ms).and_then(|day| day.plus_days(ZONE_DAYS)),
        ) else {
            return Ok(Vec::new());
        };
        let found = self.with_keys(|session, stored| {
            let mut found = Vec::new();
            for listed in stored.kept.clone() {
                let id = listed.vault.id.clone();
                match session.opened(&id) {
                    Ok(opened) if opened.area == HealthArea::Illness => {}
                    _ => continue,
                }
                // Only a vault this person accepted themself may ring: a
                // server's made-up one, taken at first contact, may not.
                if !listed.trusted || !trust::accepted_by_self(&stored.pins, &listed.vault) {
                    continue;
                }
                let read = self.read_all(session, &id)?;
                found.extend(
                    due_doses(&id, &read.records, person, first, last)
                        .into_iter()
                        .map(|(vault, med, day, time)| {
                            (vault, med, day, time, listed.vault.person_id.clone())
                        }),
                );
            }
            Ok(found)
        });
        let found = match found {
            Err(CoreError::Health { .. }) => return Ok(Vec::new()),
            other => other?,
        };
        let discreet = self.health_prefs()?.discreet;
        let mut reminders = Vec::new();
        for (vault, med, day, time, whose) in found {
            let Some(at_ms) = time
                .parse::<Time>()
                .ok()
                .and_then(|time| local_ms(day, time, zone))
            else {
                continue;
            };
            if at_ms < from_ms || at_ms >= to_ms {
                continue;
            }
            let key = dose_key(&vault, &med.id, day, &time);
            reminders.push(Reminder {
                id: key.clone(),
                key,
                at_ms,
                kind: AgendaKind::Medication,
                title: if discreet {
                    String::new()
                } else {
                    format!("{} {}", med.name, med.dose).trim().to_owned()
                },
                place: String::new(),
                start_ms: at_ms,
                all_day: false,
                person: whose,
            });
        }
        Ok(reminders)
    }
}

/// The doses of a vault for `person` between two days that nobody has
/// answered yet.
fn due_doses(
    vault: &str,
    entries: &[VaultEntry],
    person: &str,
    first: Day,
    last: Day,
) -> Vec<(String, MedicationInfo, Day, String)> {
    let intakes: Vec<IntakeInfo> = of_kind(entries, INTAKE).filter_map(intake_of).collect();
    let mut due = Vec::new();
    for med in of_kind(entries, MEDICATION)
        .filter_map(medication_of)
        .filter(|med| med.remind.iter().any(|who| who == person))
    {
        let mut day = first;
        while day <= last {
            if scheduled_on(&med, day) {
                for time in &med.times {
                    let answered = intakes.iter().any(|intake| {
                        intake.medication == med.id
                            && intake.day == day.to_string()
                            && intake.time == *time
                    });
                    if !answered {
                        due.push((vault.to_owned(), med.clone(), day, time.clone()));
                    }
                }
            }
            let Some(next) = day.plus_days(1) else { break };
            day = next;
        }
    }
    due
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Every illness, the latest first.
    pub fn episodes(&self, person: String) -> Result<Vec<EpisodeInfo>, CoreError> {
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        let mut found: Vec<EpisodeInfo> =
            of_kind(&entries, EPISODE).filter_map(episode_of).collect();
        found.sort_by(|a, b| (&b.from, &b.id).cmp(&(&a.from, &a.id)));
        Ok(found)
    }

    pub fn save_episode(&self, person: String, draft: EpisodeDraft) -> Result<String, CoreError> {
        let from = day_of(&draft.from, "the first day")?;
        let to = day_or_none(&draft.to, "the last day")?;
        if !to.is_empty() && to < from.to_string() {
            return Err(invalid("an illness ends on or after its first day"));
        }
        let fields = pairs([
            ("name", json!(name_of(&draft.name, "a name")?)),
            ("from", json!(from.to_string())),
            ("to", json!(to)),
            ("note", json!(short(&draft.note, MAX_NOTE, "a note")?)),
        ]);
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.put_kind(&vault, &entries, EPISODE, &draft.id, fields)
    }

    /// Deletes an illness with its symptoms and temperatures. Its doctor's
    /// visits stay, no longer tied to it.
    pub fn delete_episode(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        if !of_kind(&entries, EPISODE).any(|entry| entry.id == id) {
            return Err(no_such("illness"));
        }
        let of_it = |entry: &&VaultEntry| Fields(entry).str("episode") == id;
        for entry in of_kind(&entries, SYMPTOM)
            .chain(of_kind(&entries, TEMPERATURE))
            .filter(of_it)
        {
            self.vault_delete(&vault, &entry.id)?;
        }
        for entry in of_kind(&entries, VISIT).filter(of_it) {
            self.vault_put(&vault, &entry.id, pairs([("episode", json!(""))]))?;
        }
        self.vault_delete(&vault, &id)
    }

    /// An illness with its symptoms, temperatures, doctor's visits and the
    /// doses given during it, in one timeline.
    pub fn episode(&self, person: String, id: String) -> Result<EpisodeDetail, CoreError> {
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        let episode = of_kind(&entries, EPISODE)
            .find(|entry| entry.id == id)
            .and_then(episode_of)
            .ok_or_else(|| no_such("illness"))?;
        let mut timeline = Vec::new();
        let mine = |of: &str| of == id;
        for symptom in of_kind(&entries, SYMPTOM)
            .filter_map(symptom_of)
            .filter(|s| mine(&s.episode))
        {
            timeline.push((symptom.at, TimelineItem::Symptom { symptom }));
        }
        for temperature in of_kind(&entries, TEMPERATURE)
            .filter_map(temperature_of)
            .filter(|t| mine(&t.episode))
        {
            timeline.push((temperature.at, TimelineItem::Temperature { temperature }));
        }
        for visit in of_kind(&entries, VISIT)
            .filter_map(visit_of)
            .filter(|v| mine(&v.episode))
        {
            timeline.push((visit.at, TimelineItem::Visit { visit }));
        }
        for intake in of_kind(&entries, INTAKE)
            .filter_map(intake_of)
            .filter(|i| i.day >= episode.from && (episode.to.is_empty() || i.day <= episode.to))
        {
            timeline.push((intake.at, TimelineItem::Intake { intake }));
        }
        timeline.sort_by_key(|(at, _)| *at);
        Ok(EpisodeDetail {
            episode,
            timeline: timeline
                .into_iter()
                .map(|(at, item)| TimelineEntry { at, item })
                .collect(),
        })
    }

    /// The symptoms of an illness, the oldest first.
    pub fn symptoms(&self, person: String, episode: String) -> Result<Vec<SymptomInfo>, CoreError> {
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        let mut found: Vec<SymptomInfo> = of_kind(&entries, SYMPTOM)
            .filter_map(symptom_of)
            .filter(|s| s.episode == episode)
            .collect();
        found.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        Ok(found)
    }

    pub fn save_symptom(&self, person: String, draft: SymptomDraft) -> Result<String, CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        let fields = pairs([
            (
                "episode",
                json!(episode_ref(&entries, &draft.episode, true)?),
            ),
            ("at", json!(moment(draft.at, "the time")?)),
            ("name", json!(one_of(&draft.name, &SYMPTOMS, "a symptom")?)),
            (
                "severity",
                json!(within(draft.severity.into(), 1, 3, "the severity")?),
            ),
            ("note", json!(short(&draft.note, MAX_NOTE, "a note")?)),
        ]);
        self.put_kind(&vault, &entries, SYMPTOM, &draft.id, fields)
    }

    pub fn delete_symptom(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.delete_kind(&vault, &entries, SYMPTOM, &id)
    }

    /// The temperatures of an illness, the oldest first.
    pub fn temperatures(
        &self,
        person: String,
        episode: String,
    ) -> Result<Vec<TemperatureInfo>, CoreError> {
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        let mut found: Vec<TemperatureInfo> = of_kind(&entries, TEMPERATURE)
            .filter_map(temperature_of)
            .filter(|t| t.episode == episode)
            .collect();
        found.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        Ok(found)
    }

    pub fn save_temperature(
        &self,
        person: String,
        draft: TemperatureDraft,
    ) -> Result<String, CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        let fields = pairs([
            (
                "episode",
                json!(episode_ref(&entries, &draft.episode, true)?),
            ),
            ("at", json!(moment(draft.at, "the time")?)),
            (
                "centi",
                json!(within(draft.centi, 3000, 4500, "the temperature")?),
            ),
            ("note", json!(short(&draft.note, MAX_NOTE, "a note")?)),
        ]);
        self.put_kind(&vault, &entries, TEMPERATURE, &draft.id, fields)
    }

    pub fn delete_temperature(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.delete_kind(&vault, &entries, TEMPERATURE, &id)
    }

    /// Every medicine, by name.
    pub fn medications(&self, person: String) -> Result<Vec<MedicationInfo>, CoreError> {
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        let mut found: Vec<MedicationInfo> = of_kind(&entries, MEDICATION)
            .filter_map(medication_of)
            .collect();
        found.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        Ok(found)
    }

    pub fn save_medication(
        &self,
        person: String,
        draft: MedicationDraft,
    ) -> Result<String, CoreError> {
        let fields = medication_fields(&draft)?;
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.put_kind(&vault, &entries, MEDICATION, &draft.id, fields)
    }

    /// Deletes a medicine. What was taken of it stays in the doses of the
    /// days it was taken.
    pub fn delete_medication(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.delete_kind(&vault, &entries, MEDICATION, &id)
    }

    /// The doses of one day: each due one open or answered, and what was
    /// taken as needed. A dose given twice shows twice.
    pub fn medication_day(&self, person: String, day: String) -> Result<Vec<DoseInfo>, CoreError> {
        let day = day_of(&day, "the day")?;
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        Ok(doses_of(&vault.id, &entries, day))
    }

    /// Answers a dose from its `key`: given, or skipped. Works while the
    /// phone is locked, so that a notification can. The same person
    /// answering the same way twice adds nothing.
    pub fn answer_dose(&self, key: String, taken: bool) -> Result<(), CoreError> {
        let (vault, medication, day, time) = split_key(&key)?;
        self.with_keys(|session, stored| {
            match session.opened(vault) {
                Ok(opened) if opened.area == HealthArea::Illness => {}
                Ok(_) => return Err(problem(HealthProblem::NotAllowed)),
                Err(error) => return Err(problem(error)),
            }
            let read = self.read_all(session, vault)?;
            let med = of_kind(&read.records, MEDICATION)
                .find(|entry| entry.id == medication)
                .and_then(medication_of)
                .ok_or_else(|| no_such("medication"))?;
            if !med.times.contains(&time) {
                return Err(invalid("the medicine has no dose at that time"));
            }
            let me = stored.person.clone();
            let again = of_kind(&read.records, INTAKE)
                .filter_map(intake_of)
                .any(|i| {
                    i.medication == med.id
                        && i.day == day.to_string()
                        && i.time == time
                        && i.by == me
                        && i.taken == taken
                });
            if again {
                return Ok(());
            }
            let id = self.new_record_id()?;
            let fields = intake_fields(&med, day, &time, &me, taken);
            self.seal_put(session, stored, vault, &id, fields)
        })
    }

    /// Notes that a medicine was taken now, outside any schedule.
    pub fn take_as_needed(
        &self,
        person: String,
        medication: String,
        zone: String,
    ) -> Result<(), CoreError> {
        let zone = zone_of(&zone)?;
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        let med = of_kind(&entries, MEDICATION)
            .find(|entry| entry.id == medication)
            .and_then(medication_of)
            .ok_or_else(|| no_such("medication"))?;
        let now = i64::try_from(now_millis()).unwrap_or(0);
        let day = day_at(now, zone).ok_or_else(|| invalid("the clock is wrong"))?;
        let by = self.me()?;
        let id = self.new_record_id()?;
        self.vault_put(&vault, &id, intake_fields(&med, day, "", &by, true))
    }

    /// Takes back an intake that was entered by mistake.
    pub fn delete_intake(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.delete_kind(&vault, &entries, INTAKE, &id)
    }

    /// The vaccinations, the latest first, with what is due next as of
    /// `today`.
    pub fn vaccinations(
        &self,
        person: String,
        today: String,
    ) -> Result<Vec<VaccinationInfo>, CoreError> {
        let today = day_of(&today, "today")?;
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        Ok(vaccinations_of(&entries, today))
    }

    pub fn save_vaccination(
        &self,
        person: String,
        draft: VaccinationDraft,
    ) -> Result<String, CoreError> {
        let day = day_of(&draft.day, "the day")?;
        let next = day_or_none(&draft.next, "the next day")?;
        if !next.is_empty() && next <= day.to_string() {
            return Err(invalid("the next shot is due after this one"));
        }
        let fields = pairs([
            ("name", json!(name_of(&draft.name, "a name")?)),
            ("day", json!(day.to_string())),
            ("batch", json!(short(&draft.batch, 40, "a batch")?)),
            ("doctor", json!(short(&draft.doctor, 80, "a doctor")?)),
            ("next", json!(next)),
        ]);
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.put_kind(&vault, &entries, VACCINATION, &draft.id, fields)
    }

    pub fn delete_vaccination(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.delete_kind(&vault, &entries, VACCINATION, &id)
    }

    /// The doctor's visits on the days `from..=to` (at most 400), the next
    /// one first.
    pub fn visits(
        &self,
        person: String,
        from: String,
        to: String,
        zone: String,
    ) -> Result<Vec<VisitInfo>, CoreError> {
        let zone = zone_of(&zone)?;
        let (from, to) = range(&from, &to)?;
        let (_, entries) = self.area_records(&person, HealthArea::Illness)?;
        let mut found: Vec<VisitInfo> = of_kind(&entries, VISIT)
            .filter_map(visit_of)
            .filter(|v| day_at(v.at, zone).is_some_and(|day| (from..=to).contains(&day)))
            .collect();
        found.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        Ok(found)
    }

    pub fn save_visit(&self, person: String, draft: VisitDraft) -> Result<String, CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        let fields = pairs([
            (
                "episode",
                json!(episode_ref(&entries, &draft.episode, false)?),
            ),
            ("at", json!(moment(draft.at, "the time")?)),
            ("doctor", json!(short(&draft.doctor, 80, "a doctor")?)),
            ("reason", json!(short(&draft.reason, 200, "a reason")?)),
            ("note", json!(short(&draft.note, MAX_NOTE, "a note")?)),
        ]);
        self.put_kind(&vault, &entries, VISIT, &draft.id, fields)
    }

    pub fn delete_visit(&self, person: String, id: String) -> Result<(), CoreError> {
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        self.delete_kind(&vault, &entries, VISIT, &id)
    }

    /// What the illness screen draws, as of `today`.
    pub fn illness_overview(
        &self,
        person: String,
        today: String,
        zone: String,
    ) -> Result<IllnessOverview, CoreError> {
        let zone = zone_of(&zone)?;
        let today = day_of(&today, "today")?;
        let (vault, entries) = self.area_records(&person, HealthArea::Illness)?;
        let open = of_kind(&entries, EPISODE)
            .filter_map(episode_of)
            .filter(|e| e.to.is_empty() && e.from <= today.to_string())
            .max_by(|a, b| (&a.from, &a.id).cmp(&(&b.from, &b.id)));
        let (mut temperatures, mut symptoms) = (Vec::new(), Vec::new());
        if let Some(episode) = &open {
            temperatures = of_kind(&entries, TEMPERATURE)
                .filter_map(temperature_of)
                .filter(|t| t.episode == episode.id)
                .collect();
            symptoms = of_kind(&entries, SYMPTOM)
                .filter_map(symptom_of)
                .filter(|s| s.episode == episode.id)
                .collect();
            temperatures.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
            symptoms.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        }
        let mut medications: Vec<MedicationInfo> = of_kind(&entries, MEDICATION)
            .filter_map(medication_of)
            .filter(|m| m.to.is_empty() || m.to >= today.to_string())
            .collect();
        medications.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
        let from_ms = local_ms(
            today,
            Time::new(0, 0).map_err(|_| invalid("midnight"))?,
            zone,
        )
        .unwrap_or(i64::MAX);
        let mut visits: Vec<VisitInfo> = of_kind(&entries, VISIT)
            .filter_map(visit_of)
            .filter(|v| v.at >= from_ms)
            .collect();
        visits.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        visits.truncate(MAX_UPCOMING_VISITS);
        Ok(IllnessOverview {
            episode: open,
            temperatures,
            symptoms,
            doses: doses_of(&vault.id, &entries, today),
            medications,
            vaccinations: vaccinations_of(&entries, today),
            visits,
            can_write: vault.can_write,
        })
    }
}
