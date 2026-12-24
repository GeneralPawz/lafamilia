//! Tasks, routines and what doing them earns.
//!
//! Everything is records of the family's space, like the rest: a `task`
//! with its `step`s, a `done` for every completion (never changed once
//! written, so that two phones that do the same task while apart both
//! count), a `payout` when points are paid out, an `away` for somebody who
//! is not at home, and `routine`s with their `routine_step`s and the `tick`s
//! that tick them off for a day.
//!
//! The rules are `lafamilia-model`'s ([`lafamilia_model::status`], the
//! turn, the count of completions); this module reads the records into
//! them and writes a person's moves as edits. A move writes only the fields
//! it changes, so that what others edited meanwhile stands. Dates are
//! passed in as `today`, `YYYY-MM-DD`.

use std::collections::{BTreeMap, HashMap, HashSet};

use lafamilia_model::{
    Completion, Day, DoneRecord, MAX_POINTS, Repeat, Standing, Status, TaskDay, TaskRecord, Time,
    counted, last_doer, status, task_days, turn, upcoming, within,
};
use lafamilia_sync::Record;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::family::now_millis;
use crate::home::{KIND, named, number, text};
use crate::photos::photo_of;
use crate::repeat::RepeatRule;
use crate::{Core, CoreError};

const TASK: &str = "task";
const STEP: &str = "step";
const DONE: &str = "done";
const PAYOUT: &str = "payout";
const AWAY: &str = "away";
const ROUTINE: &str = "routine";
const ROUTINE_STEP: &str = "routine_step";
const TICK: &str = "tick";
const ROOM: &str = "room";

/// The icons a routine can have.
const ICONS: &[&str] = &[
    "morning", "noon", "evening", "school", "sport", "weekend", "star",
];

const MAX_STEPS: usize = 40;
const MAX_PEOPLE: usize = 20;
const MAX_PAYOUT: i32 = 100_000;
/// Reward entries shown per person.
const MAX_ENTRIES: usize = 50;
/// The most turns a forecast looks ahead.
const MAX_TURNS: u32 = 100;
/// Effort counts the last four weeks.
const EFFORT_DAYS: i64 = 28;
const WEEK_DAYS: i64 = 7;
/// Ticks of days older than this are cleaned away.
const TICK_DAYS: i64 = 14;
/// Sorts a task without a time after those with one.
const NO_TIME: &str = "99:99";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum TaskState {
    Overdue,
    Today,
    Upcoming,
    /// Open, with no day.
    Whenever,
    /// Done, and an adult has yet to confirm it.
    Waiting,
    /// Nothing is left to do.
    Done,
    Paused,
}

impl From<Standing> for TaskState {
    fn from(standing: Standing) -> Self {
        match standing {
            Standing::Overdue => Self::Overdue,
            Standing::Today => Self::Today,
            Standing::Upcoming => Self::Upcoming,
            Standing::Whenever => Self::Whenever,
            Standing::Waiting => Self::Waiting,
            Standing::Done => Self::Done,
            Standing::Paused => Self::Paused,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StepInfo {
    pub id: String,
    pub name: String,
    /// Ticked for the occurrence that is open (or next).
    pub done: bool,
}

/// One completion of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct DoneInfo {
    pub id: String,
    pub by: String,
    /// Milliseconds since 1970.
    pub at: i64,
    /// The due day it counts for.
    pub day: Option<String>,
    pub skipped: bool,
    /// An adult has yet to confirm it.
    pub waiting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskInfo {
    pub id: String,
    pub name: String,
    pub note: String,
    pub room: Option<String>,
    pub room_name: Option<String>,
    pub day: Option<String>,
    pub time: Option<String>,
    pub repeat: RepeatRule,
    /// Who may do it, in turn order; empty: anyone.
    pub who: Vec<String>,
    pub rotates: bool,
    /// Whose turn it is, for a task that rotates between several people.
    pub turn: Option<String>,
    pub points: u32,
    pub check: bool,
    /// While it is paused: the day it wakes.
    pub paused_until: Option<String>,
    pub steps: Vec<StepInfo>,
    /// The day the open or the next occurrence is due.
    pub due: Option<String>,
    /// Days from today to `due`; negative once it is overdue.
    pub days_left: Option<i32>,
    /// What is open next; a completion made today does not change it.
    pub state: TaskState,
    /// The latest completion.
    pub last: Option<DoneInfo>,
    /// The latest completion made today.
    pub done_today: Option<DoneInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoutineStepToday {
    pub id: String,
    pub name: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoutineToday {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub time: Option<String>,
    pub steps: Vec<RoutineStepToday>,
}

/// One person's day.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MyDay {
    /// Overdue first, then today's by time, then those without a day.
    pub tasks: Vec<TaskInfo>,
    /// Due, but somebody else's.
    pub others: Vec<TaskInfo>,
    /// Done today by this person.
    pub done: Vec<TaskInfo>,
    pub routines: Vec<RoutineToday>,
    /// How many completions wait for an adult.
    pub to_check: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct StepDraft {
    /// Empty: a new step.
    pub id: String,
    pub name: String,
}

/// A task as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TaskDraft {
    pub id: String,
    pub name: String,
    pub note: String,
    pub room: Option<String>,
    pub day: Option<String>,
    pub time: Option<String>,
    /// A repeat without a day starts today.
    pub repeat: RepeatRule,
    pub who: Vec<String>,
    pub rotates: bool,
    pub points: u32,
    pub check: bool,
    /// In order. Steps that are left out are deleted.
    pub steps: Vec<StepDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Turn {
    pub day: String,
    pub person: String,
}

/// Who is next at a task that rotates.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TurnInfo {
    pub task: String,
    pub name: String,
    pub points: u32,
    pub turns: Vec<Turn>,
}

/// What somebody did in the last four weeks.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Effort {
    pub person: String,
    pub points: u32,
    pub tasks: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AwayInfo {
    pub id: String,
    pub person: String,
    pub from: String,
    pub to: String,
}

/// A completion that waits for an adult.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CheckInfo {
    pub done: String,
    pub task: String,
    pub name: String,
    pub by: String,
    pub at: i64,
    pub points: u32,
    /// The name of the photo that shows it was done (see
    /// [`Core::photo_path`]); empty: none.
    pub photo: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RewardEntry {
    pub id: String,
    pub at: i64,
    /// Earned is positive, paid out negative, a bonus positive.
    pub points: i32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RewardInfo {
    pub person: String,
    /// What is earned and not yet paid out.
    pub balance: i32,
    /// Earned in the last seven days.
    pub week: u32,
    /// Newest first.
    pub entries: Vec<RewardEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoutineStepInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoutineInfo {
    pub id: String,
    pub name: String,
    /// One of [`routine_icons`].
    pub icon: String,
    /// Empty: everybody.
    pub who: Vec<String>,
    /// ISO weekdays, 1 Monday to 7 Sunday; empty: every day.
    pub weekdays: Vec<u8>,
    pub time: Option<String>,
    pub steps: Vec<RoutineStepInfo>,
}

/// A routine as the person entered it. An empty `id` makes a new one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoutineDraft {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub who: Vec<String>,
    pub weekdays: Vec<u8>,
    pub time: Option<String>,
    pub steps: Vec<StepDraft>,
}

/// When a room was last cleaned, and by whom: the latest completion of a
/// task of the room.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RoomCleaned {
    pub room: String,
    pub at: i64,
    /// Who did it.
    pub by: String,
}

/// The icons a routine can have.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn routine_icons() -> Vec<String> {
    ICONS.iter().map(|icon| (*icon).to_owned()).collect()
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Invalid {
        reason: reason.to_owned(),
    }
}

fn no_such(what: &str) -> CoreError {
    invalid(&format!("there is no such {what}"))
}

fn short(text: &str, most: usize, what: &str) -> Result<String, CoreError> {
    let text = text.trim();
    if text.chars().count() > most {
        return Err(invalid(&format!("{what} has at most {most} characters")));
    }
    Ok(text.to_owned())
}

fn day_of(text: &str, what: &str) -> Result<Day, CoreError> {
    text.parse()
        .map_err(|_| invalid(&format!("{what} is a date YYYY-MM-DD")))
}

/// A day that may be left out: nothing or blank is none.
fn opt_day(value: Option<&str>, what: &str) -> Result<Option<Day>, CoreError> {
    match value.map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) => day_of(text, what).map(Some),
    }
}

fn opt_time(value: Option<&str>) -> Result<Option<Time>, CoreError> {
    match value.map(str::trim) {
        None | Some("") => Ok(None),
        Some(text) => text
            .parse()
            .map(Some)
            .map_err(|_| invalid("a time is HH:MM")),
    }
}

fn person_of(person: &str) -> Result<String, CoreError> {
    let person = short(person, 80, "a person")?;
    if person.is_empty() {
        return Err(invalid("a person is needed"));
    }
    Ok(person)
}

fn people_of(list: &[String]) -> Result<Vec<String>, CoreError> {
    if list.len() > MAX_PEOPLE {
        return Err(invalid(&format!(
            "at most {MAX_PEOPLE} people can be listed"
        )));
    }
    let mut seen = HashSet::new();
    let mut people = Vec::new();
    for person in list {
        let person = person_of(person)?;
        if !seen.insert(person.clone()) {
            return Err(invalid("a person is listed twice"));
        }
        people.push(person);
    }
    Ok(people)
}

fn blank_to_none(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// The names of steps, in order, with the ids of those that exist.
fn steps_of(drafts: &[StepDraft]) -> Result<Vec<(String, String)>, CoreError> {
    if drafts.len() > MAX_STEPS {
        return Err(invalid(&format!("at most {MAX_STEPS} steps are possible")));
    }
    let mut ids = HashSet::new();
    drafts
        .iter()
        .map(|step| {
            if !step.id.is_empty() && !ids.insert(step.id.as_str()) {
                return Err(invalid("a step is listed twice"));
            }
            Ok((step.id.clone(), named(&step.name)?))
        })
        .collect()
}

fn flag(record: &Record, field: &str) -> bool {
    record.get(field).and_then(Value::as_bool).unwrap_or(false)
}

fn strings(record: &Record, field: &str) -> Vec<String> {
    record
        .get(field)
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|value| value.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn day_field(record: &Record, field: &str) -> Option<Day> {
    text(record, field)?.parse().ok()
}

fn time_field(record: &Record, field: &str) -> Option<String> {
    let time: Time = text(record, field)?.parse().ok()?;
    Some(time.to_string())
}

/// Only what differs from the record: others' edits to the rest stand.
fn differing<'a>(record: &Record, fields: Vec<(&'a str, Value)>) -> Vec<(&'a str, Value)> {
    fields
        .into_iter()
        .filter(|(field, value)| record.get(field).unwrap_or(&Value::Null) != value)
        .collect()
}

fn name_key(name: &str, id: &str) -> (String, String) {
    (name.to_lowercase(), id.to_owned())
}

/// The id of a tick: the same on every phone, so that ticking twice is
/// one record.
fn tick_id(step: &str, person: &str, day: Day) -> String {
    let mut hash = Sha256::new();
    hash.update(format!("tick\0{step}\0{person}\0{day}"));
    hash.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A completion as the list shows it.
fn done_info(done: &DoneRecord, check: bool) -> DoneInfo {
    DoneInfo {
        id: done.id.clone(),
        by: done.by.clone(),
        at: done.at,
        day: done.day.map(|day| day.to_string()),
        skipped: done.skipped,
        waiting: done.pending(check),
    }
}

struct StepRec {
    id: String,
    name: String,
    order: i64,
    done_for: String,
}

struct AwayRec {
    person: String,
    from: Day,
    to: Day,
}

/// The records of a space, by kind: read once.
#[derive(Default)]
struct Data {
    tasks: Vec<(String, Record)>,
    steps: Vec<(String, Record)>,
    dones: Vec<(String, Record)>,
    payouts: Vec<(String, Record)>,
    aways: Vec<(String, Record)>,
    routines: Vec<(String, Record)>,
    routine_steps: Vec<(String, Record)>,
    ticks: Vec<(String, Record)>,
    rooms: Vec<(String, Record)>,
}

impl Data {
    fn children<'a>(
        list: &'a [(String, Record)],
        field: &'a str,
        parent: &'a str,
    ) -> impl Iterator<Item = &'a (String, Record)> {
        list.iter()
            .filter(move |(_, record)| text(record, field).as_deref() == Some(parent))
    }
}

struct Entry {
    task: TaskRecord,
    dones: Vec<DoneRecord>,
    completions: Vec<Completion>,
    status: Status,
    turn: Option<String>,
    steps: Vec<StepRec>,
}

impl Entry {
    fn newest(&self, keep: impl Fn(&DoneRecord) -> bool) -> Option<&DoneRecord> {
        self.dones
            .iter()
            .filter(|done| !done.refused && keep(done))
            .max_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)))
    }
}

/// How the lists order tasks: what is due first, then by time and name.
fn rank(state: Standing) -> u8 {
    match state {
        Standing::Overdue => 0,
        Standing::Today => 1,
        Standing::Whenever => 2,
        Standing::Waiting => 3,
        Standing::Upcoming => 4,
        Standing::Paused => 5,
        Standing::Done => 6,
    }
}

fn order_key(entry: &Entry) -> (u8, Day, String, String, String) {
    let (name, id) = name_key(&entry.task.name, &entry.task.id);
    (
        rank(entry.status.state),
        entry.status.due.unwrap_or(Day::MAX),
        entry
            .task
            .time
            .map_or_else(|| NO_TIME.to_owned(), |time| time.to_string()),
        name,
        id,
    )
}

/// The tasks as they stand on one day.
struct Board {
    today: Day,
    rooms: HashMap<String, String>,
    aways: Vec<AwayRec>,
    /// In list order.
    entries: Vec<Entry>,
    /// The completions of tasks that are deleted, by task.
    gone: Vec<Gone>,
}

/// What is left of a deleted task: the completions that earned something.
struct Gone {
    dones: Vec<DoneRecord>,
    completions: Vec<Completion>,
}

impl Board {
    fn new(data: &Data, today: Day) -> Self {
        let rooms = data
            .rooms
            .iter()
            .map(|(id, record)| (id.clone(), text(record, "name").unwrap_or_default()))
            .collect();
        let aways = Self::read_aways(data);
        let mut dones = Self::read_dones(data);
        let mut steps: HashMap<String, Vec<StepRec>> = HashMap::new();
        for (id, record) in &data.steps {
            let Some(task) = text(record, "task") else {
                continue;
            };
            steps.entry(task).or_default().push(StepRec {
                id: id.clone(),
                name: text(record, "name").unwrap_or_default(),
                order: number(record, "order").map_or(0, |order| order as i64),
                done_for: text(record, "done_for").unwrap_or_default(),
            });
        }
        let mut entries: Vec<Entry> = data
            .tasks
            .iter()
            .filter_map(|(id, record)| {
                let task = TaskRecord::read(id, record)?;
                let dones = dones.remove(id).unwrap_or_default();
                let completions: Vec<Completion> = dones
                    .iter()
                    .map(|done| done.completion(task.check))
                    .collect();
                let status = status(&task.schedule, &completions, today);
                let mut steps = steps.remove(id).unwrap_or_default();
                steps.sort_by(|a, b| (a.order, &a.id).cmp(&(b.order, &b.id)));
                let mut entry = Entry {
                    task,
                    dones,
                    completions,
                    status,
                    turn: None,
                    steps,
                };
                if entry.task.rotating() && entry.status.state != Standing::Done {
                    let due = entry.status.due.unwrap_or(today);
                    let last = last_doer(&entry.completions, &entry.task.who);
                    entry.turn = turn(&entry.task.who, last, |person| {
                        Self::away_in(&aways, person, due)
                    })
                    .map(str::to_owned);
                }
                Some(entry)
            })
            .collect();
        entries.sort_by_cached_key(order_key);
        // What no task claims any more is of a deleted task; whether it is
        // confirmed is not known, so it counts as it was made.
        let gone = dones
            .into_values()
            .map(|dones| Gone {
                completions: dones.iter().map(|done| done.completion(false)).collect(),
                dones,
            })
            .collect();
        Self {
            today,
            rooms,
            aways,
            entries,
            gone,
        }
    }

    fn read_aways(data: &Data) -> Vec<AwayRec> {
        data.aways
            .iter()
            .filter_map(|(_, record)| {
                Some(AwayRec {
                    person: text(record, "person")?,
                    from: day_field(record, "from")?,
                    to: day_field(record, "to")?,
                })
            })
            .collect()
    }

    /// The completions, by task.
    fn read_dones(data: &Data) -> HashMap<String, Vec<DoneRecord>> {
        let mut dones: HashMap<String, Vec<DoneRecord>> = HashMap::new();
        for done in data
            .dones
            .iter()
            .filter_map(|(id, record)| DoneRecord::read(id, record))
        {
            dones.entry(done.task.clone()).or_default().push(done);
        }
        dones
    }

    fn away_in(aways: &[AwayRec], person: &str, day: Day) -> bool {
        aways
            .iter()
            .any(|away| away.person == person && away.from <= day && day <= away.to)
    }

    fn away_on(&self, person: &str, day: Day) -> bool {
        Self::away_in(&self.aways, person, day)
    }

    fn entry(&self, id: &str) -> Result<&Entry, CoreError> {
        self.entries
            .iter()
            .find(|entry| entry.task.id == id)
            .ok_or_else(|| no_such(TASK))
    }

    fn info(&self, entry: &Entry) -> TaskInfo {
        let task = &entry.task;
        let key = occurrence_key(&entry.status);
        TaskInfo {
            id: task.id.clone(),
            name: task.name.clone(),
            note: task.note.clone(),
            room: task.room.clone(),
            room_name: task
                .room
                .as_ref()
                .and_then(|room| self.rooms.get(room).cloned()),
            day: task.schedule.day.map(|day| day.to_string()),
            time: task.time.map(|time| time.to_string()),
            repeat: task.schedule.repeat.clone().into(),
            who: task.who.clone(),
            rotates: task.rotates,
            turn: entry.turn.clone(),
            points: task.points,
            check: task.check,
            paused_until: task
                .schedule
                .paused_until
                .filter(|until| self.today < *until)
                .map(|until| until.to_string()),
            steps: entry
                .steps
                .iter()
                .map(|step| StepInfo {
                    id: step.id.clone(),
                    name: step.name.clone(),
                    done: step.done_for == key,
                })
                .collect(),
            due: entry.status.due.map(|day| day.to_string()),
            days_left: entry
                .status
                .days_left
                .map(|days| days.clamp(-99_999, 99_999) as i32),
            state: entry.status.state.into(),
            last: entry
                .newest(|_| true)
                .map(|done| done_info(done, task.check)),
            done_today: entry
                .newest(|done| done.on == self.today)
                .map(|done| done_info(done, task.check)),
        }
    }

    /// Whether a task is this person's to do: by name, by turn or anyone's.
    fn mine(entry: &Entry, person: &str) -> bool {
        match &entry.turn {
            Some(turn) => turn == person,
            None => entry.task.who.is_empty() || entry.task.who.iter().any(|who| who == person),
        }
    }

    /// The completions that count for points, with what they are worth.
    fn earned(&self) -> Vec<Earned> {
        let mut earned = Vec::new();
        for entry in &self.entries {
            let counting = counted(&entry.completions);
            for done in &entry.dones {
                if counting.contains(done.id.as_str()) && !done.pending(entry.task.check) {
                    earned.push(Earned {
                        done: done.id.clone(),
                        by: done.by.clone(),
                        at: done.at,
                        on: done.on,
                        points: done.points,
                        task: entry.task.name.clone(),
                    });
                }
            }
        }
        for gone in &self.gone {
            let counting = counted(&gone.completions);
            for done in &gone.dones {
                if counting.contains(done.id.as_str()) {
                    earned.push(Earned {
                        done: done.id.clone(),
                        by: done.by.clone(),
                        at: done.at,
                        on: done.on,
                        points: done.points,
                        task: done.name.clone(),
                    });
                }
            }
        }
        earned
    }

    fn awaiting(&self) -> Vec<CheckInfo> {
        let mut waiting = Vec::new();
        for entry in &self.entries {
            let counting = counted(&entry.completions);
            for done in &entry.dones {
                if counting.contains(done.id.as_str()) && done.pending(entry.task.check) {
                    waiting.push(CheckInfo {
                        done: done.id.clone(),
                        task: entry.task.id.clone(),
                        name: entry.task.name.clone(),
                        by: done.by.clone(),
                        at: done.at,
                        points: done.points,
                        photo: photo_of(&done.photo).unwrap_or_default(),
                    });
                }
            }
        }
        waiting.sort_by(|a, b| (a.at, &a.done).cmp(&(b.at, &b.done)));
        waiting
    }
}

struct Earned {
    done: String,
    by: String,
    at: i64,
    on: Day,
    points: u32,
    task: String,
}

/// What steps are ticked for: the occurrence's day, `-` for no day.
fn occurrence_key(status: &Status) -> String {
    status
        .occurrence
        .map_or_else(|| "-".to_owned(), |day| day.to_string())
}

impl Core {
    fn load(&self, space: &str) -> Result<Data, CoreError> {
        let mut data = Data::default();
        for (id, record) in self.local.records(space)? {
            let bucket = match text(&record, KIND).as_deref() {
                Some(TASK) => &mut data.tasks,
                Some(STEP) => &mut data.steps,
                Some(DONE) => &mut data.dones,
                Some(PAYOUT) => &mut data.payouts,
                Some(AWAY) => &mut data.aways,
                Some(ROUTINE) => &mut data.routines,
                Some(ROUTINE_STEP) => &mut data.routine_steps,
                Some(TICK) => &mut data.ticks,
                Some(ROOM) => &mut data.rooms,
                _ => continue,
            };
            bucket.push((id, record));
        }
        Ok(data)
    }

    /// The occurrences of the tasks that show in a calendar on the days
    /// `from..=to`, see [`task_days`]; the turns pass over those who are
    /// away.
    pub(crate) fn task_occurrences(
        &self,
        space: &str,
        today: Day,
        from: Day,
        to: Day,
    ) -> Result<Vec<TaskDay>, CoreError> {
        let data = self.load(space)?;
        let aways = Board::read_aways(&data);
        let mut dones = Board::read_dones(&data);
        let mut found = Vec::new();
        for (id, record) in &data.tasks {
            let Some(task) = TaskRecord::read(id, record) else {
                continue;
            };
            let dones = dones.remove(id).unwrap_or_default();
            found.extend(task_days(&task, &dones, today, from, to, |person, day| {
                Board::away_in(&aways, person, day)
            }));
        }
        Ok(found)
    }

    fn board(&self, space: &str, today: &str) -> Result<Board, CoreError> {
        let today = day_of(today, "today")?;
        Ok(Board::new(&self.load(space)?, today))
    }

    /// Writes steps in the order given: new ones are made, those that are
    /// not listed any more go, and a name or place is written only if it
    /// changed.
    fn write_steps(
        &self,
        space: &str,
        kind: &str,
        parent_field: &str,
        parent: &str,
        drafts: &[(String, String)],
        existing: &[&(String, Record)],
    ) -> Result<(), CoreError> {
        let keep: HashSet<&str> = drafts
            .iter()
            .filter(|(id, _)| !id.is_empty())
            .map(|(id, _)| id.as_str())
            .collect();
        for (id, _) in existing {
            if !keep.contains(id.as_str()) {
                self.remove(space, id)?;
            }
        }
        for (order, (id, name)) in drafts.iter().enumerate() {
            if id.is_empty() {
                let mut fields = vec![
                    (parent_field, json!(parent)),
                    ("name", json!(name)),
                    ("order", json!(order)),
                ];
                if kind == STEP {
                    fields.push(("done_for", json!("")));
                }
                self.create(space, kind, fields)?;
            } else if let Some((_, record)) = existing.iter().find(|(found, _)| found == id) {
                let fields =
                    differing(record, vec![("name", json!(name)), ("order", json!(order))]);
                self.put(space, id, fields)?;
            }
        }
        Ok(())
    }

    /// Whether every step the draft names is one of `existing`.
    fn known_steps(
        drafts: &[(String, String)],
        existing: &[&(String, Record)],
    ) -> Result<(), CoreError> {
        for (id, _) in drafts.iter().filter(|(id, _)| !id.is_empty()) {
            if !existing.iter().any(|(found, _)| found == id) {
                return Err(no_such("step"));
            }
        }
        Ok(())
    }

    fn finish(
        &self,
        space: &str,
        task: &str,
        person: &str,
        today: &str,
        skipped: bool,
        photo: &str,
    ) -> Result<String, CoreError> {
        let person = person_of(person)?;
        let photo = photo_of(photo)?;
        let board = self.board(space, today)?;
        let entry = board.entry(task)?;
        // What is upcoming may be done early; it counts for its next day.
        let early = entry.status.state == Standing::Upcoming && entry.status.counts_for.is_some();
        if !entry.status.open && !early {
            return Err(invalid("nothing is open for this task"));
        }
        let mut fields = vec![
            ("task", json!(task)),
            ("name", json!(entry.task.name)),
            ("by", json!(person)),
            ("at", json!(now_millis())),
            (
                "day",
                json!(
                    entry
                        .status
                        .counts_for
                        .map(|day| day.to_string())
                        .unwrap_or_default()
                ),
            ),
            ("points", json!(entry.task.points)),
            ("skipped", json!(skipped)),
            ("checked_by", json!("")),
            ("refused", json!(false)),
            ("on", json!(board.today.to_string())),
        ];
        if !photo.is_empty() {
            fields.push(("photo", json!(photo)));
        }
        self.create(space, DONE, fields)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Every task, what is due first. `today` is the phone's date,
    /// `YYYY-MM-DD`.
    pub fn tasks(&self, space: String, today: String) -> Result<Vec<TaskInfo>, CoreError> {
        let board = self.board(&space, &today)?;
        Ok(board
            .entries
            .iter()
            .map(|entry| board.info(entry))
            .collect())
    }

    pub fn task(&self, space: String, id: String, today: String) -> Result<TaskInfo, CoreError> {
        let board = self.board(&space, &today)?;
        Ok(board.info(board.entry(&id)?))
    }

    /// One person's day: what is theirs to do, what is due for others,
    /// what they did today and their routines.
    pub fn my_day(&self, space: String, person: String, today: String) -> Result<MyDay, CoreError> {
        let person = person_of(&person)?;
        let data = self.load(&space)?;
        let board = Board::new(&data, day_of(&today, "today")?);
        let mut tasks = Vec::new();
        let mut others = Vec::new();
        let mut done = Vec::new();
        for entry in &board.entries {
            match entry.status.state {
                Standing::Overdue | Standing::Today | Standing::Whenever => {
                    if Board::mine(entry, &person) {
                        tasks.push(board.info(entry));
                    } else if entry.status.state != Standing::Whenever {
                        others.push(board.info(entry));
                    }
                }
                _ => {}
            }
            if let Some(made) = entry.newest(|made| made.on == board.today)
                && made.by == person
            {
                done.push((made.at, made.id.clone(), board.info(entry)));
            }
        }
        done.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        Ok(MyDay {
            tasks,
            others,
            done: done.into_iter().map(|(_, _, info)| info).collect(),
            routines: routines_today(&data, &person, board.today),
            to_check: board.awaiting().len() as u32,
        })
    }

    /// Makes or changes a task and returns its id.
    pub fn save_task(
        &self,
        space: String,
        draft: TaskDraft,
        today: String,
    ) -> Result<String, CoreError> {
        let today = day_of(&today, "today")?;
        let name = named(&draft.name)?;
        let note = short(&draft.note, 500, "a note")?;
        let repeat = Repeat::from(draft.repeat.clone());
        repeat
            .check()
            .map_err(|error| invalid(&error.to_string()))?;
        let mut day = opt_day(draft.day.as_deref(), "the day")?;
        if repeat != Repeat::Never && day.is_none() {
            day = Some(today);
        }
        let time = opt_time(draft.time.as_deref())?;
        if time.is_some() && day.is_none() {
            return Err(invalid("a time needs a day"));
        }
        let room = blank_to_none(draft.room.as_deref());
        let who = people_of(&draft.who)?;
        if draft.points > MAX_POINTS {
            return Err(invalid(&format!("points are 0 to {MAX_POINTS}")));
        }
        let steps = steps_of(&draft.steps)?;

        let data = self.load(&space)?;
        if let Some(room) = &room
            && !data.rooms.iter().any(|(id, _)| id == room)
        {
            return Err(no_such("room"));
        }
        let existing = if draft.id.is_empty() {
            None
        } else {
            Some(
                data.tasks
                    .iter()
                    .find(|(id, _)| *id == draft.id)
                    .ok_or_else(|| no_such(TASK))?,
            )
        };
        let own_steps: Vec<&(String, Record)> =
            Data::children(&data.steps, "task", &draft.id).collect();
        Self::known_steps(&steps, &own_steps)?;

        let fields = vec![
            ("name", json!(name)),
            ("note", json!(note)),
            ("room", json!(room.unwrap_or_default())),
            (
                "day",
                json!(day.map(|day| day.to_string()).unwrap_or_default()),
            ),
            (
                "time",
                json!(time.map(|time| time.to_string()).unwrap_or_default()),
            ),
            ("repeat", repeat.to_value()),
            ("who", json!(who)),
            ("rotates", json!(draft.rotates)),
            ("points", json!(draft.points)),
            ("check", json!(draft.check)),
        ];
        let id = match existing {
            None => {
                let mut fields = fields;
                fields.push(("paused_until", json!("")));
                self.create(&space, TASK, fields)?
            }
            Some((id, record)) => {
                self.put(&space, id, differing(record, fields))?;
                id.clone()
            }
        };
        self.write_steps(&space, STEP, "task", &id, &steps, &own_steps)?;
        Ok(id)
    }

    /// Deletes a task with its steps, and its completions that are worth
    /// nothing: skipped or refused ones, those of 0 points and those that
    /// still wait for an adult. What earned points stays, so that deleting
    /// a task does not take away what was earned.
    pub fn delete_task(&self, space: String, id: String) -> Result<(), CoreError> {
        let data = self.load(&space)?;
        let (_, record) = data
            .tasks
            .iter()
            .find(|(found, _)| *found == id)
            .ok_or_else(|| no_such(TASK))?;
        let check = TaskRecord::read(&id, record).is_some_and(|task| task.check);
        for (child, _) in Data::children(&data.steps, "task", &id) {
            self.remove(&space, child)?;
        }
        for (child, record) in Data::children(&data.dones, "task", &id) {
            let worthless = DoneRecord::read(child, record).is_none_or(|done| {
                done.skipped || done.refused || done.points == 0 || done.pending(check)
            });
            if worthless {
                self.remove(&space, child)?;
            }
        }
        self.remove(&space, &id)
    }

    /// Does the task for the occurrence that is open and returns the id of
    /// the completion. Anybody may do anybody's task; `person` is who did
    /// it. An upcoming task may be done early: it counts for its next due
    /// day, and one that repeats after it was done starts counting from
    /// today. Refused for a task that is done, waits for a check or is
    /// paused.
    pub fn complete_task(
        &self,
        space: String,
        id: String,
        person: String,
        today: String,
    ) -> Result<String, CoreError> {
        self.finish(&space, &id, &person, &today, false, "")
    }

    /// Like [`Core::complete_task`], with a photo as proof: a name from
    /// [`Core::add_photo`], or empty for none. The adult who checks the
    /// completion sees it.
    pub fn complete_task_with(
        &self,
        space: String,
        id: String,
        person: String,
        today: String,
        photo: String,
    ) -> Result<String, CoreError> {
        self.finish(&space, &id, &person, &today, false, &photo)
    }

    /// Takes the open (or, early, the upcoming) occurrence off the list
    /// without doing it: it counts as done for that day, and earns nothing.
    pub fn skip_task(
        &self,
        space: String,
        id: String,
        person: String,
        today: String,
    ) -> Result<String, CoreError> {
        self.finish(&space, &id, &person, &today, true, "")
    }

    /// Takes a completion back: the task is open again.
    pub fn reopen_task(&self, space: String, done: String) -> Result<(), CoreError> {
        self.one(&space, DONE, &done)?;
        self.remove(&space, &done)
    }

    /// Ticks a step for the occurrence that is open, or takes the tick back.
    pub fn set_step(
        &self,
        space: String,
        step: String,
        done: bool,
        today: String,
    ) -> Result<(), CoreError> {
        let record = self.one(&space, STEP, &step)?;
        let task = text(&record, "task").unwrap_or_default();
        let board = self.board(&space, &today)?;
        let key = if done {
            occurrence_key(&board.entry(&task)?.status)
        } else {
            String::new()
        };
        self.put(
            &space,
            &step,
            differing(&record, vec![("done_for", json!(key))]),
        )
    }

    /// Pauses a task until a day, or ends the pause.
    pub fn pause_task(
        &self,
        space: String,
        id: String,
        until: Option<String>,
    ) -> Result<(), CoreError> {
        let until = opt_day(until.as_deref(), "the day")?;
        let record = self.one(&space, TASK, &id)?;
        let until = until.map(|day| day.to_string()).unwrap_or_default();
        self.put(
            &space,
            &id,
            differing(&record, vec![("paused_until", json!(until))]),
        )
    }

    /// For the coming occurrences of every task that rotates: whose turn
    /// it is, from the current turn on, passing over those who are away.
    pub fn turns(
        &self,
        space: String,
        today: String,
        count: u32,
    ) -> Result<Vec<TurnInfo>, CoreError> {
        let board = self.board(&space, &today)?;
        let count = count.min(MAX_TURNS) as usize;
        let mut list = Vec::new();
        for entry in board.entries.iter().filter(|entry| entry.task.rotating()) {
            let days = upcoming(&entry.task.schedule, &entry.completions, board.today, count);
            let mut last = last_doer(&entry.completions, &entry.task.who);
            let mut turns = Vec::new();
            for day in days {
                let Some(person) = turn(&entry.task.who, last, |person| board.away_on(person, day))
                else {
                    break;
                };
                turns.push(Turn {
                    day: day.to_string(),
                    person: person.to_owned(),
                });
                last = Some(person);
            }
            if !turns.is_empty() {
                list.push(TurnInfo {
                    task: entry.task.id.clone(),
                    name: entry.task.name.clone(),
                    points: entry.task.points,
                    turns,
                });
            }
        }
        Ok(list)
    }

    /// What the people did in the last 28 days, in the order given.
    pub fn effort(
        &self,
        space: String,
        people: Vec<String>,
        today: String,
    ) -> Result<Vec<Effort>, CoreError> {
        let board = self.board(&space, &today)?;
        let mut sums: HashMap<String, (u32, u32)> = HashMap::new();
        for earned in board
            .earned()
            .into_iter()
            .filter(|earned| within(board.today, earned.on, EFFORT_DAYS))
        {
            let sum = sums.entry(earned.by).or_default();
            sum.0 = sum.0.saturating_add(earned.points);
            sum.1 += 1;
        }
        Ok(people
            .into_iter()
            .map(|person| {
                let (points, tasks) = sums.get(&person).copied().unwrap_or_default();
                Effort {
                    person,
                    points,
                    tasks,
                }
            })
            .collect())
    }

    /// Days people are away; those that are over are left out.
    pub fn aways(&self, space: String, today: String) -> Result<Vec<AwayInfo>, CoreError> {
        let today = day_of(&today, "today")?;
        let mut list: Vec<(Day, AwayInfo)> = self
            .load(&space)?
            .aways
            .iter()
            .filter_map(|(id, record)| {
                let (from, to) = (day_field(record, "from")?, day_field(record, "to")?);
                (today <= to).then(|| {
                    (
                        from,
                        AwayInfo {
                            id: id.clone(),
                            person: text(record, "person").unwrap_or_default(),
                            from: from.to_string(),
                            to: to.to_string(),
                        },
                    )
                })
            })
            .collect();
        list.sort_by(|a, b| (a.0, &a.1.person, &a.1.id).cmp(&(b.0, &b.1.person, &b.1.id)));
        Ok(list.into_iter().map(|(_, away)| away).collect())
    }

    /// Notes that somebody is away from one day to another, both included.
    pub fn save_away(
        &self,
        space: String,
        person: String,
        from: String,
        to: String,
    ) -> Result<String, CoreError> {
        let person = person_of(&person)?;
        let (from, to) = (
            day_of(&from, "the first day")?,
            day_of(&to, "the last day")?,
        );
        if to < from {
            return Err(invalid("the last day is not before the first"));
        }
        self.create(
            &space,
            AWAY,
            vec![
                ("person", json!(person)),
                ("from", json!(from.to_string())),
                ("to", json!(to.to_string())),
            ],
        )
    }

    pub fn delete_away(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, AWAY, &id)?;
        self.remove(&space, &id)
    }

    /// The completions that wait for an adult, oldest first.
    pub fn to_check(&self, space: String) -> Result<Vec<CheckInfo>, CoreError> {
        Ok(Board::new(&self.load(&space)?, Day::MIN).awaiting())
    }

    /// An adult confirms a completion, or refuses it: then the task is
    /// open again and nothing is earned. `by` is who decided.
    pub fn check_task(
        &self,
        space: String,
        done: String,
        by: String,
        ok: bool,
    ) -> Result<(), CoreError> {
        let by = person_of(&by)?;
        let data = self.load(&space)?;
        let (_, record) = data
            .dones
            .iter()
            .find(|(id, _)| *id == done)
            .ok_or_else(|| no_such(DONE))?;
        let made = DoneRecord::read(&done, record).ok_or_else(|| no_such(DONE))?;
        let task = data
            .tasks
            .iter()
            .find(|(id, _)| *id == made.task)
            .and_then(|(id, record)| TaskRecord::read(id, record))
            .ok_or_else(|| no_such(TASK))?;
        if !made.pending(task.check) {
            return Err(invalid("this completion does not wait for a check"));
        }
        let mut fields = vec![("checked_by", json!(by))];
        if !ok {
            fields.push(("refused", json!(true)));
        }
        self.put(&space, &done, fields)
    }

    /// Points earned, paid out and left, for each person given.
    pub fn rewards(
        &self,
        space: String,
        people: Vec<String>,
        today: String,
    ) -> Result<Vec<RewardInfo>, CoreError> {
        let data = self.load(&space)?;
        let board = Board::new(&data, day_of(&today, "today")?);
        let mut earned: HashMap<String, Vec<Earned>> = HashMap::new();
        for item in board.earned() {
            earned.entry(item.by.clone()).or_default().push(item);
        }
        let mut payouts: HashMap<String, Vec<(i64, String, i32, String)>> = HashMap::new();
        for (id, record) in &data.payouts {
            let (Some(person), Some(points)) = (text(record, "person"), number(record, "points"))
            else {
                continue;
            };
            payouts.entry(person).or_default().push((
                number(record, "at").map_or(0, |at| at as i64),
                id.clone(),
                points as i32,
                text(record, "note").unwrap_or_default(),
            ));
        }
        Ok(people
            .into_iter()
            .map(|person| {
                let earned = earned.remove(&person).unwrap_or_default();
                let paid = payouts.remove(&person).unwrap_or_default();
                let total: i64 = earned
                    .iter()
                    .map(|item| i64::from(item.points))
                    .sum::<i64>()
                    - paid
                        .iter()
                        .map(|(_, _, points, _)| i64::from(*points))
                        .sum::<i64>();
                let week: u64 = earned
                    .iter()
                    .filter(|item| within(board.today, item.on, WEEK_DAYS))
                    .map(|item| u64::from(item.points))
                    .sum();
                let mut entries: Vec<RewardEntry> = earned
                    .iter()
                    .filter(|item| item.points > 0)
                    .map(|item| RewardEntry {
                        id: item.done.clone(),
                        at: item.at,
                        points: i32::try_from(item.points).unwrap_or(i32::MAX),
                        text: item.task.clone(),
                    })
                    .chain(paid.into_iter().map(|(at, id, points, note)| RewardEntry {
                        id,
                        at,
                        points: points.saturating_neg(),
                        text: note,
                    }))
                    .collect();
                entries.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
                entries.truncate(MAX_ENTRIES);
                RewardInfo {
                    person,
                    balance: total.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
                    week: week.min(u64::from(u32::MAX)) as u32,
                    entries,
                }
            })
            .collect())
    }

    /// Pays points out (positive) or gives a bonus (negative) and returns
    /// the id of the entry.
    pub fn pay_out(
        &self,
        space: String,
        person: String,
        points: i32,
        note: String,
    ) -> Result<String, CoreError> {
        let person = person_of(&person)?;
        if points == 0 || points.abs() > MAX_PAYOUT {
            return Err(invalid(&format!(
                "a payout is 1 to {MAX_PAYOUT} points, a bonus the same below zero"
            )));
        }
        let note = short(&note, 200, "a note")?;
        self.create(
            &space,
            PAYOUT,
            vec![
                ("person", json!(person)),
                ("points", json!(points)),
                ("note", json!(note)),
                ("at", json!(now_millis())),
            ],
        )
    }

    /// When each room was last cleaned, and by whom: the latest completion of
    /// a task of the room, a skipped or refused one apart.
    pub fn cleaned(&self, space: String) -> Result<Vec<RoomCleaned>, CoreError> {
        let board = Board::new(&self.load(&space)?, Day::MIN);
        let mut latest: BTreeMap<&str, (i64, &str, &str)> = BTreeMap::new();
        for entry in &board.entries {
            let Some(room) = entry
                .task
                .room
                .as_deref()
                .filter(|room| board.rooms.contains_key(*room))
            else {
                continue;
            };
            if let Some(done) = entry.newest(|done| !done.skipped) {
                let newest = (done.at, done.id.as_str(), done.by.as_str());
                let held = latest.entry(room).or_insert(newest);
                *held = (*held).max(newest);
            }
        }
        Ok(latest
            .into_iter()
            .map(|(room, (at, _, by))| RoomCleaned {
                room: room.to_owned(),
                at,
                by: by.to_owned(),
            })
            .collect())
    }

    /// Every routine, by time and name.
    pub fn routines(&self, space: String) -> Result<Vec<RoutineInfo>, CoreError> {
        let data = self.load(&space)?;
        let mut list: Vec<RoutineInfo> = data
            .routines
            .iter()
            .map(|(id, record)| routine_info(&data, id, record))
            .collect();
        list.sort_by_cached_key(|routine| {
            let (name, id) = name_key(&routine.name, &routine.id);
            (
                routine.time.clone().unwrap_or_else(|| NO_TIME.to_owned()),
                name,
                id,
            )
        });
        Ok(list)
    }

    /// Makes or changes a routine and returns its id.
    pub fn save_routine(&self, space: String, draft: RoutineDraft) -> Result<String, CoreError> {
        let name = named(&draft.name)?;
        if !ICONS.contains(&draft.icon.as_str()) {
            return Err(invalid("this icon does not exist"));
        }
        if draft.weekdays.iter().any(|day| !(1..=7).contains(day)) {
            return Err(invalid("a weekday is 1 (Monday) to 7 (Sunday)"));
        }
        let mut weekdays = draft.weekdays.clone();
        weekdays.sort_unstable();
        weekdays.dedup();
        let time = opt_time(draft.time.as_deref())?;
        let who = people_of(&draft.who)?;
        let steps = steps_of(&draft.steps)?;

        let data = self.load(&space)?;
        let existing = if draft.id.is_empty() {
            None
        } else {
            Some(
                data.routines
                    .iter()
                    .find(|(id, _)| *id == draft.id)
                    .ok_or_else(|| no_such(ROUTINE))?,
            )
        };
        let own_steps: Vec<&(String, Record)> =
            Data::children(&data.routine_steps, "routine", &draft.id).collect();
        Self::known_steps(&steps, &own_steps)?;

        let fields = vec![
            ("name", json!(name)),
            ("icon", json!(draft.icon)),
            ("who", json!(who)),
            ("weekdays", json!(weekdays)),
            (
                "time",
                json!(time.map(|time| time.to_string()).unwrap_or_default()),
            ),
        ];
        let id = match existing {
            None => self.create(&space, ROUTINE, fields)?,
            Some((id, record)) => {
                self.put(&space, id, differing(record, fields))?;
                id.clone()
            }
        };
        self.write_steps(&space, ROUTINE_STEP, "routine", &id, &steps, &own_steps)?;
        Ok(id)
    }

    /// Deletes a routine with its steps and ticks.
    pub fn delete_routine(&self, space: String, id: String) -> Result<(), CoreError> {
        let data = self.load(&space)?;
        if !data.routines.iter().any(|(found, _)| *found == id) {
            return Err(no_such(ROUTINE));
        }
        for (step, _) in Data::children(&data.routine_steps, "routine", &id) {
            for (tick, _) in Data::children(&data.ticks, "routine_step", step) {
                self.remove(&space, tick)?;
            }
            self.remove(&space, step)?;
        }
        self.remove(&space, &id)
    }

    /// Ticks a step of a routine off for a person and a day, or takes the
    /// tick back. Ticking twice, also on two phones, is one tick.
    pub fn tick_routine(
        &self,
        space: String,
        step: String,
        person: String,
        today: String,
        on: bool,
    ) -> Result<(), CoreError> {
        let person = person_of(&person)?;
        let day = day_of(&today, "today")?;
        let data = self.load(&space)?;
        if !data.routine_steps.iter().any(|(found, _)| *found == step) {
            return Err(no_such("routine step"));
        }
        for (id, record) in &data.ticks {
            if day_field(record, "day").is_some_and(|old| day.days_since(old) > TICK_DAYS) {
                self.remove(&space, id)?;
            }
        }
        let id = tick_id(&step, &person, day);
        match data.ticks.iter().find(|(found, _)| *found == id) {
            Some((_, record)) => self.put(&space, &id, differing(record, vec![("on", json!(on))])),
            None => self.put(
                &space,
                &id,
                vec![
                    (KIND, json!(TICK)),
                    ("routine_step", json!(step)),
                    ("person", json!(person)),
                    ("day", json!(day.to_string())),
                    ("on", json!(on)),
                ],
            ),
        }
    }
}

fn routine_info(data: &Data, id: &str, record: &Record) -> RoutineInfo {
    let mut steps: Vec<(i64, RoutineStepInfo)> = Data::children(&data.routine_steps, "routine", id)
        .map(|(step, record)| {
            (
                number(record, "order").map_or(0, |order| order as i64),
                RoutineStepInfo {
                    id: step.clone(),
                    name: text(record, "name").unwrap_or_default(),
                },
            )
        })
        .collect();
    steps.sort_by(|a, b| (a.0, &a.1.id).cmp(&(b.0, &b.1.id)));
    let icon = text(record, "icon")
        .filter(|icon| ICONS.contains(&icon.as_str()))
        .unwrap_or_else(|| "star".to_owned());
    let mut weekdays: Vec<u8> = record
        .get("weekdays")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|day| u8::try_from(day.as_u64()?).ok())
                .filter(|day| (1..=7).contains(day))
                .collect()
        })
        .unwrap_or_default();
    weekdays.sort_unstable();
    weekdays.dedup();
    RoutineInfo {
        id: id.to_owned(),
        name: text(record, "name").unwrap_or_default(),
        icon,
        who: strings(record, "who"),
        weekdays,
        time: time_field(record, "time"),
        steps: steps.into_iter().map(|(_, step)| step).collect(),
    }
}

/// The routines that a person has on a day, with their steps ticked.
fn routines_today(data: &Data, person: &str, today: Day) -> Vec<RoutineToday> {
    let day = today.to_string();
    let ticked: HashSet<&str> = data
        .ticks
        .iter()
        .filter(|(_, record)| {
            text(record, "person").as_deref() == Some(person)
                && text(record, "day").as_deref() == Some(day.as_str())
                && flag(record, "on")
        })
        .filter_map(|(_, record)| record.get("routine_step")?.as_str())
        .collect();
    let mut list: Vec<RoutineInfo> = data
        .routines
        .iter()
        .map(|(id, record)| routine_info(data, id, record))
        .filter(|routine| routine.who.is_empty() || routine.who.iter().any(|who| who == person))
        .filter(|routine| {
            routine.weekdays.is_empty() || routine.weekdays.contains(&today.weekday())
        })
        .collect();
    list.sort_by_cached_key(|routine| {
        let (name, id) = name_key(&routine.name, &routine.id);
        (
            routine.time.clone().unwrap_or_else(|| NO_TIME.to_owned()),
            name,
            id,
        )
    });
    list.into_iter()
        .map(|routine| RoutineToday {
            steps: routine
                .steps
                .into_iter()
                .map(|step| RoutineStepToday {
                    done: ticked.contains(step.id.as_str()),
                    id: step.id,
                    name: step.name,
                })
                .collect(),
            id: routine.id,
            name: routine.name,
            icon: routine.icon,
            time: routine.time,
        })
        .collect()
}
