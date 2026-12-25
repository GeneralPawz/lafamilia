//! The migraine diary, in the person's migraine vault: attacks, medicines
//! and doses, and what works while the phone is locked.
//!
//! What counts as one attack, how long it lasted and which dose belongs to
//! it is `lafamilia_model::migraine`'s, from the records read here. This
//! module keeps the records and the rules about writing them.
//!
//! - Two phones may write two records of one attack, also while locked and
//!   offline. A read joins them by time alone. The next write puts the
//!   merged fields, with the change, into the record with the smallest id,
//!   and then deletes the others; that record lists the ids it replaced in
//!   `joined`, and every function that takes an attack accepts those too, so
//!   an open quiet screen keeps working when another phone tidies up.
//! - Only fields that differ from what the kept record holds are written,
//!   and the kept record's `saved` is raised above every record it replaces.
//!   Doing it by hand per field would bring back the old answer of one phone
//!   over the newer one of another (see the cycle diary's day).
//! - Doses are never joined: two from two phones both show.
//! - The functions of a running attack take a key `mig|vault|attack` and
//!   work with the identity from the secure store, as a reminder does
//!   ([`Core::with_keys`]): a widget or a notification must be able to
//!   note something while the phone is locked and offline.
//! - Nothing here knows a cycle day, a period date or the name of a
//!   medicine taken in the illness diary: the figures are of this diary
//!   alone, so that whoever reads it sees what the person sees.

use std::collections::BTreeMap;

use lafamilia_model::Day;
use lafamilia_model::migraine as mm;
use serde_json::{Value, json};

use super::fields::{
    Fields, Held, MAX_NAME, MAX_NOTE, day_at, day_of, invalid, moment, name_of, no_such, of_kind,
    one_of, pairs, range, short,
};
use super::vault::{find_vault, stranded};
use super::{HealthArea, HealthProblem, Session, Stored, VaultEntry, problem, trust};
use crate::calendar::zone_of;
use crate::family::now_millis;
use crate::{Core, CoreError, MemberRole};

const SETTINGS: &str = "migraine_settings";
const ATTACK: &str = "migraine_attack";
const MEDICINE: &str = "migraine_medicine";
const DOSE: &str = "migraine_dose";

const MINUTE_MS: i64 = 60_000;
/// How long the app may be away before names stay hidden for a person who asks for the screen lock (the app locks the records after the same time).
const AWAY_MS: i64 = 2 * MINUTE_MS;
/// How far ahead of the clock a time may be: a phone's clock is not exact.
const AHEAD_MS: i64 = 5 * MINUTE_MS;
/// A resumed attack must have ended less than this long ago.
const RESUME_MS: i64 = 24 * 60 * MINUTE_MS;
/// The same medicine by the same person within this is one tap.
const TWICE_MS: i64 = 2 * MINUTE_MS;
/// For a dose whose medicine is not named, which the core cannot tell from
/// another: only a double tap, not two medicines taken together.
const TWICE_UNNAMED_MS: i64 = 5_000;
/// How many medicines a running attack offers.
const OFFERED: usize = 5;

// --- what the app sees --------------------------------------------------------

/// Where an attack stands. Nothing is ended by the app: `Unended` means
/// nobody said when it was over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum AttackState {
    /// No end, and a sign within the last twelve hours.
    Running,
    /// No end, the last sign is older: the screen asks whether it is on.
    Unsure,
    Unended,
    /// The end is said.
    Over,
}

/// An answer that may be missing: "not said" is not "no".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Said {
    NotSaid,
    Yes,
    No,
}

/// How strong the pain was, in the words of the International Headache
/// Society's trial guideline. There is no conversion to 0 to 10.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Pain {
    NotSaid,
    None,
    Mild,
    Moderate,
    Severe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Side {
    NotSaid,
    Left,
    Right,
    Both,
}

/// How a dose worked, asked two hours after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Effect {
    NotSaid,
    /// The pain was gone.
    Free,
    Better,
    /// Not better.
    None,
}

macro_rules! mirror {
    ($mine:ident, $model:ty { $($variant:ident),+ }) => {
        impl From<$model> for $mine {
            fn from(value: $model) -> Self {
                match value {
                    $(<$model>::$variant => Self::$variant),+
                }
            }
        }
        impl From<$mine> for $model {
            fn from(value: $mine) -> Self {
                match value {
                    $($mine::$variant => <$model>::$variant),+
                }
            }
        }
    };
}

mirror!(
    AttackState,
    mm::State {
        Running,
        Unsure,
        Unended,
        Over
    }
);
mirror!(Said, mm::Said { NotSaid, Yes, No });
mirror!(
    Pain,
    mm::Pain {
        NotSaid,
        None,
        Mild,
        Moderate,
        Severe
    }
);
mirror!(
    Side,
    mm::Side {
        NotSaid,
        Left,
        Right,
        Both
    }
);
mirror!(
    Effect,
    mm::Effect {
        NotSaid,
        Free,
        Better,
        None
    }
);

/// The words the records hold, so that nothing depends on the order of an
/// enum. What is not a word is "not said".
macro_rules! words {
    ($to:ident, $from:ident, $ty:ty { $($variant:ident => $word:literal),+ $(,)? }) => {
        fn $to(value: $ty) -> &'static str {
            match value {
                $(<$ty>::$variant => $word),+
            }
        }
        fn $from(word: &str) -> $ty {
            match word {
                $($word => <$ty>::$variant,)+
                _ => <$ty>::default(),
            }
        }
    };
}

words!(pain_word, pain_of, mm::Pain {
    NotSaid => "", None => "none", Mild => "mild", Moderate => "moderate", Severe => "severe",
});
words!(side_word, side_of, mm::Side {
    NotSaid => "", Left => "left", Right => "right", Both => "both",
});
words!(said_word, said_of, mm::Said { NotSaid => "", Yes => "yes", No => "no" });
words!(effect_word, effect_of, mm::Effect {
    NotSaid => "", Free => "free", Better => "better", None => "none",
});
fn kind_word(kind: mm::Kind) -> &'static str {
    match kind {
        mm::Kind::Migraine => "migraine",
        mm::Kind::Headache => "headache",
    }
}

/// A medicine of the diary.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineMedicineInfo {
    pub id: String,
    pub name: String,
    pub dose: String,
    /// Whether its days count towards the days with painkillers or
    /// migraine medicine. A change applies to old doses too.
    pub counts: bool,
}

/// A dose, taken in an attack or without one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineDoseInfo {
    pub id: String,
    /// The medicine's id, or empty for a dose noted without one.
    pub medicine: String,
    /// Empty while the phone hides names (see [`RunningAttack`]).
    pub name: String,
    pub dose: String,
    pub counts: bool,
    pub at: i64,
    /// The zone it was noted in; its day is the day there.
    pub zone: String,
    /// The person who noted it.
    pub by: String,
    pub effect: Effect,
}

/// An attack as a screen shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AttackInfo {
    /// The id to give back. Another phone may tidy up, so an id that was
    /// replaced is accepted too, but this is the one to keep.
    pub id: String,
    pub start: i64,
    /// When it was over, if somebody said.
    pub end: Option<i64>,
    /// Somebody said that the end is not known.
    pub end_unknown: bool,
    pub state: AttackState,
    /// The zone it was noted in; the days below are those there.
    pub zone: String,
    /// `YYYY-MM-DD`: the day it began.
    pub first_day: String,
    /// The last day it covers: with no end, the day of its last sign.
    pub last_day: String,
    /// Elapsed minutes, once the end is said.
    pub minutes: Option<u32>,
    /// Marked as another headache, not as migraine.
    pub headache_only: bool,
    pub pain: Pain,
    pub side: Side,
    pub aura: Said,
    pub nausea: Said,
    pub light: Said,
    pub sound: Said,
    /// Ids of `migraine_triggers`.
    pub triggers: Vec<String>,
    /// Empty in `migraine_now` while names are hidden: a note may name a
    /// medicine.
    pub note: String,
    /// By time.
    pub doses: Vec<MigraineDoseInfo>,
}

/// What a draft says of an attack; `None` is not touched.
///
/// An answer is taken back with "not said"; that is stored with its time and
/// wins over the older answer on other phones too. `end` of `Some(0)` says
/// that it is not over.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct AttackDraft {
    /// Empty for a new attack (`save_migraine_attack` only).
    pub id: String,
    pub start: Option<i64>,
    pub end: Option<i64>,
    pub end_unknown: Option<bool>,
    pub zone: Option<String>,
    pub headache_only: Option<bool>,
    pub pain: Option<Pain>,
    pub side: Option<Side>,
    pub aura: Option<Said>,
    pub nausea: Option<Said>,
    pub light: Option<Said>,
    pub sound: Option<Said>,
    pub triggers: Option<Vec<String>>,
    pub note: Option<String>,
}

/// A running attack, with what the quiet screen, the notification and the
/// widget need to draw it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct RunningAttack {
    /// `mig|vault|attack`: what every function of a running attack takes.
    pub key: String,
    pub person: String,
    pub attack: AttackInfo,
    /// At most five, the one used last first. Empty while the phone hides
    /// names.
    pub medicines: Vec<MigraineMedicineInfo>,
    /// A dose waits for the answer whether it helped.
    pub asks_effect: bool,
    /// No sign for four hours: the end needs a time, "now" would be wrong.
    pub end_needs_time: bool,
    /// It began more than 72 hours ago.
    pub long: bool,
    /// It began less than ten minutes ago: a tap by mistake can be taken
    /// back.
    pub can_cancel: bool,
}

/// What the notification and the widget draw, from one call.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineNow {
    /// Some diary of the person, or of a child they look after, is on and is
    /// read here. One that the person took on the server's word, without its
    /// keeper's key checked, is left out (see `trust::accepted_by_self`), also
    /// though it is on.
    pub enabled: bool,
    /// The person's own diary is on (not only a child's): only then can an
    /// attack be begun for them from the widget.
    pub own_enabled: bool,
    /// Notifications name nothing of health (the phone's setting).
    pub discreet: bool,
    /// The phone is locked and asks for the screen lock before it shows
    /// health: no medicine has a name in this answer and no attack a note,
    /// which may name one, and the dose button says only that a medicine was
    /// taken. The core decides, not the app.
    pub names_hidden: bool,
    pub running: Vec<RunningAttack>,
    /// The first moment after now at which something about a running
    /// attack changes by itself, so that the screen is drawn again.
    pub next_change_ms: Option<i64>,
}

/// Somebody whose migraine diary the page can be opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigrainePerson {
    pub person_id: String,
    pub name: String,
    /// The migraine vault is there and opens on this phone.
    pub usable: bool,
    /// The caller may turn the diary on: it is theirs, or a child's they
    /// look after, and it is off or the vault is still to be made. Never for
    /// a reader, never while something is wrong with the vault.
    pub can_turn_on: bool,
    /// For a vault that is still to be made for a child: the names of the
    /// other guardians who will keep it with the caller. The others can be
    /// added later. Empty otherwise.
    pub keepers: Vec<String>,
    /// What stops the diary being used or turned on, if it is known.
    pub problem: Option<HealthProblem>,
}

/// The ticks an attack may carry, in a fixed order.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn migraine_triggers() -> Vec<String> {
    mm::TRIGGERS.iter().map(|id| (*id).to_owned()).collect()
}

// --- reading records ------------------------------------------------------------

/// A medicine as the vault holds it.
#[derive(Debug, Clone)]
struct Medicine {
    id: String,
    name: String,
    dose: String,
    counts: bool,
}

fn medicine_of(entry: &VaultEntry) -> Option<Medicine> {
    let f = Fields(entry);
    let name = f.str("name");
    (!name.is_empty()).then_some(())?;
    Some(Medicine {
        id: f.id(),
        name: name.to_owned(),
        dose: f.str("dose").to_owned(),
        counts: f.flag("counts").unwrap_or(true),
    })
}

/// A record of an attack as the model reads it. A record that is not an
/// attack the model can count is left out there, not here.
fn attack_of(entry: &VaultEntry) -> Option<mm::Attack> {
    let f = Fields(entry);
    let mut attack = mm::Attack::new(&entry.id, f.moment("start")?, f.str("zone"));
    attack.joined = f.list("joined");
    attack.saved = f.int("saved").unwrap_or(0);
    attack.end = f.moment("end").filter(|end| *end > 0);
    attack.end_unknown = f.flag("end_unknown").unwrap_or(false);
    attack.sign = f.moment("sign").unwrap_or(0);
    attack.kind = match f.str("type") {
        "migraine" => Some(mm::Kind::Migraine),
        "headache" => Some(mm::Kind::Headache),
        _ => None,
    };
    attack.said = said_stamps(entry);
    attack.pain = pain_of(f.str("pain"));
    attack.side = side_of(f.str("side"));
    attack.aura = said_of(f.str("aura"));
    attack.nausea = said_of(f.str("nausea"));
    attack.light = said_of(f.str("light"));
    attack.sound = said_of(f.str("sound"));
    attack.triggers = f.has("triggers").then(|| {
        let ticked = f.list("triggers");
        mm::TRIGGERS
            .iter()
            .filter(|id| ticked.iter().any(|t| t == **id))
            .map(|id| (*id).to_owned())
            .collect()
    });
    attack.note = f.has("note").then(|| f.str("note").to_owned());
    Some(attack)
}

/// When each answer of an attack record was said, as the record keeps it:
/// one field of its own for each (`said_pain`), so that two phones that edit
/// one record keep each other's stamps.
fn said_stamps(entry: &VaultEntry) -> BTreeMap<String, i64> {
    let f = Fields(entry);
    mm::SAID
        .iter()
        .filter_map(|field| Some(((*field).to_owned(), f.moment(&format!("said_{field}"))?)))
        .collect()
}

fn dose_of(entry: &VaultEntry, medicines: &[Medicine]) -> Option<mm::Dose> {
    let f = Fields(entry);
    let medicine = f.str("medicine");
    // What a medicine says about counting wins, so that a later change
    // applies to the old doses too.
    let counts = medicines
        .iter()
        .find(|m| !medicine.is_empty() && m.id == medicine)
        .map_or_else(|| f.flag("counts").unwrap_or(true), |m| m.counts);
    Some(mm::Dose {
        id: f.id(),
        medicine: medicine.to_owned(),
        name: f.str("name").to_owned(),
        dose: f.str("dose").to_owned(),
        counts,
        at: f.moment("at")?,
        zone: f.str("zone").to_owned(),
        by: f.str("by").to_owned(),
        effect: effect_of(f.str("effect")),
    })
}

/// What the settings records say: on or off by the latest write that says
/// it, and the earliest day any of them says the diary was turned on.
fn settings_of(entries: &[VaultEntry]) -> (bool, Option<lafamilia_model::Day>) {
    let mut written: Vec<&VaultEntry> = of_kind(entries, SETTINGS).collect();
    written.sort_by_key(|entry| (Fields(entry).int("saved").unwrap_or(0), entry.id.clone()));
    let enabled = written
        .iter()
        .rev()
        .find_map(|entry| Fields(entry).flag("enabled"))
        .unwrap_or(false);
    let since = written.iter().filter_map(|e| Fields(e).day("since")).min();
    (enabled, since)
}

fn dose_info(dose: &mm::Dose, hide: bool) -> MigraineDoseInfo {
    MigraineDoseInfo {
        id: dose.id.clone(),
        medicine: dose.medicine.clone(),
        name: if hide {
            String::new()
        } else {
            dose.name.clone()
        },
        dose: if hide {
            String::new()
        } else {
            dose.dose.clone()
        },
        counts: dose.counts,
        at: dose.at,
        zone: dose.zone.clone(),
        by: dose.by.clone(),
        effect: dose.effect.into(),
    }
}

fn attack_info(info: &mm::AttackInfo, hide: bool) -> AttackInfo {
    AttackInfo {
        id: info.id.clone(),
        start: info.start,
        end: info.end,
        end_unknown: info.end_unknown,
        state: info.state.into(),
        zone: info.zone.clone(),
        first_day: info.first_day.to_string(),
        last_day: info.last_day.to_string(),
        minutes: info.minutes,
        headache_only: info.headache_only,
        pain: info.pain.into(),
        side: info.side.into(),
        aura: info.aura.into(),
        nausea: info.nausea.into(),
        light: info.light.into(),
        sound: info.sound.into(),
        triggers: info.triggers.clone(),
        // A note may name a medicine as well as a dose does.
        note: if hide {
            String::new()
        } else {
            info.note.clone()
        },
        doses: info.doses.iter().map(|d| dose_info(d, hide)).collect(),
    }
}

/// A running attack with what a screen needs to draw it.
fn running_of(
    diary: &Diary,
    info: &mm::AttackInfo,
    offered: &[MigraineMedicineInfo],
    now: i64,
    hide: bool,
) -> RunningAttack {
    RunningAttack {
        key: key_of(&diary.vault, &info.id),
        person: diary.person.clone(),
        attack: attack_info(info, hide),
        medicines: offered.to_vec(),
        asks_effect: info.doses.iter().any(|d| mm::effect_due(d, now)),
        end_needs_time: mm::end_needs_time(info, now),
        long: mm::is_long(info, now),
        can_cancel: mm::can_cancel(info, now),
    }
}

fn medicine_info(medicine: &Medicine) -> MigraineMedicineInfo {
    MigraineMedicineInfo {
        id: medicine.id.clone(),
        name: medicine.name.clone(),
        dose: medicine.dose.clone(),
        counts: medicine.counts,
    }
}

// --- the diary open in a session ----------------------------------------------------

/// A migraine vault, open, and what it holds.
struct Diary {
    vault: String,
    person: String,
    can_write: bool,
    entries: Vec<VaultEntry>,
}

impl Diary {
    fn held(&self) -> Held<'_> {
        Held {
            vault: &self.vault,
            entries: &self.entries,
        }
    }

    fn enabled(&self) -> bool {
        settings_of(&self.entries).0
    }

    fn records(&self) -> Vec<mm::Attack> {
        of_kind(&self.entries, ATTACK)
            .filter_map(attack_of)
            .collect()
    }

    fn medicines(&self) -> Vec<Medicine> {
        of_kind(&self.entries, MEDICINE)
            .filter_map(medicine_of)
            .collect()
    }

    fn doses(&self) -> Vec<mm::Dose> {
        let medicines = self.medicines();
        of_kind(&self.entries, DOSE)
            .filter_map(|entry| dose_of(entry, &medicines))
            .collect()
    }

    fn attacks(&self, now: i64) -> Vec<mm::AttackInfo> {
        mm::attacks(&self.records(), &self.doses(), now)
    }

    /// Medicines for a running attack: the one used last first, then the
    /// others by name.
    fn offered(&self) -> Vec<Medicine> {
        let doses = self.doses();
        let last = |medicine: &Medicine| {
            doses
                .iter()
                .filter(|dose| dose.medicine == medicine.id)
                .map(|dose| dose.at)
                .max()
        };
        let mut all = self.medicines();
        all.sort_by(|a, b| {
            last(b)
                .cmp(&last(a))
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        all.truncate(OFFERED);
        all
    }
}

/// An attack as the records say it, with what it takes to change it.
struct Found {
    /// The joined records, merged.
    attack: mm::Attack,
    info: mm::AttackInfo,
    /// The ids of the records that are in the vault and make this attack,
    /// the kept one included.
    members: Vec<String>,
    /// Where the next attack begins, if there is one.
    next_start: Option<i64>,
    /// Every joined attack, this one included.
    all: Vec<mm::Attack>,
}

fn key_of(vault: &str, attack: &str) -> String {
    format!("mig|{vault}|{attack}")
}

fn split_key(key: &str) -> Result<(&str, &str), CoreError> {
    let bad = || invalid("an attack's key is mig|vault|attack");
    let parts: Vec<&str> = key.split('|').collect();
    let [prefix, vault, attack] = parts[..] else {
        return Err(bad());
    };
    if prefix != "mig" || vault.is_empty() || attack.is_empty() {
        return Err(bad());
    }
    Ok((vault, attack))
}

fn clock() -> i64 {
    i64::try_from(now_millis()).unwrap_or(0)
}

/// A moment after 1970 that is not more than a few minutes ahead of `now`.
fn not_ahead(ms: i64, now: i64, what: &str) -> Result<i64, CoreError> {
    let ms = moment(ms, what)?;
    if ms <= 0 {
        return Err(invalid(format!("{what} is after 1970")));
    }
    if ms > now.saturating_add(AHEAD_MS) {
        return Err(invalid(format!(
            "{what} lies ahead of the clock; set an earlier one, or take the attack back"
        )));
    }
    Ok(ms)
}

fn off() -> CoreError {
    invalid("the migraine diary is turned off")
}

/// The fields of an attack as its record holds them. What is not said is not
/// there, except what a record must be able to take back: an end that is
/// not said is `0`.
fn attack_pairs(attack: &mm::Attack) -> Vec<(String, Value)> {
    let mut fields = pairs([
        ("start", json!(attack.start)),
        ("end", json!(attack.end.unwrap_or(0))),
        ("end_unknown", json!(attack.end_unknown)),
        ("sign", json!(attack.sign)),
        ("zone", json!(attack.zone)),
        ("joined", json!(attack.joined)),
    ]);
    for (field, at) in &attack.said {
        fields.push((format!("said_{field}"), json!(at)));
    }
    if let Some(kind) = attack.kind {
        fields.push(("type".to_owned(), json!(kind_word(kind))));
    }
    let said = [
        ("pain", pain_word(attack.pain)),
        ("side", side_word(attack.side)),
        ("aura", said_word(attack.aura)),
        ("nausea", said_word(attack.nausea)),
        ("light", said_word(attack.light)),
        ("sound", said_word(attack.sound)),
    ];
    for (name, word) in said {
        // An answer that was taken back is there, empty, with its moment.
        if !word.is_empty() || attack.said.contains_key(name) {
            fields.push((name.to_owned(), json!(word)));
        }
    }
    if let Some(triggers) = &attack.triggers {
        fields.push(("triggers".to_owned(), json!(triggers)));
    }
    if let Some(note) = &attack.note {
        fields.push(("note".to_owned(), json!(note)));
    }
    fields
}

/// Whether a field that is not in a record says the same as `value`.
fn is_default(name: &str, value: &Value) -> bool {
    match name {
        "end" | "sign" => value.as_i64() == Some(0),
        "end_unknown" => value.as_bool() == Some(false),
        "joined" => value.as_array().is_some_and(Vec::is_empty),
        _ => false,
    }
}

/// Applies a draft to an attack. `page` allows what only the page of
/// attacks sets: the end, the zone and an id.
fn apply_draft(
    attack: &mut mm::Attack,
    draft: &AttackDraft,
    page: bool,
    now: i64,
) -> Result<(), CoreError> {
    if !page
        && (!draft.id.is_empty()
            || draft.end.is_some()
            || draft.end_unknown.is_some()
            || draft.zone.is_some())
    {
        return Err(invalid(
            "a running attack takes its start, its kind and what was felt, not its end or zone",
        ));
    }
    if let Some(start) = draft.start {
        attack.start = not_ahead(start, now, "the start")?;
    }
    if let Some(zone) = &draft.zone {
        zone_of(zone)?.clone_into(&mut attack.zone);
    }
    if let Some(end) = draft.end {
        if end == 0 {
            attack.end = None;
        } else {
            attack.end = Some(not_ahead(end, now, "the end")?);
            attack.end_unknown = false;
        }
    }
    if let Some(unknown) = draft.end_unknown {
        if unknown && attack.end.is_some() {
            return Err(invalid("an attack with an end has no unknown end"));
        }
        attack.end_unknown = unknown;
    }
    if let Some(headache) = draft.headache_only {
        attack.kind = Some(if headache {
            mm::Kind::Headache
        } else {
            mm::Kind::Migraine
        });
    }
    // "Not said" takes an answer back: the change is stamped like any other,
    // so that it wins over the older answer on every phone.
    if let Some(pain) = draft.pain {
        attack.pain = pain.into();
    }
    if let Some(side) = draft.side {
        attack.side = side.into();
    }
    for (new, old) in [
        (draft.aura, &mut attack.aura),
        (draft.nausea, &mut attack.nausea),
        (draft.light, &mut attack.light),
        (draft.sound, &mut attack.sound),
    ] {
        if let Some(answer) = new {
            *old = answer.into();
        }
    }
    if let Some(ticked) = &draft.triggers {
        for id in ticked {
            one_of(id, &mm::TRIGGERS, "a trigger")?;
        }
        attack.triggers = Some(
            mm::TRIGGERS
                .iter()
                .filter(|id| ticked.iter().any(|t| t.trim() == **id))
                .map(|id| (*id).to_owned())
                .collect(),
        );
    }
    if let Some(note) = &draft.note {
        attack.note = Some(short(note, MAX_NOTE, "a note")?);
    }
    Ok(())
}

/// Checks what an attack has become: its end is after its start, nothing
/// lies ahead, and the zone is known.
fn check(attack: &mm::Attack, now: i64) -> Result<(), CoreError> {
    if !attack.valid() {
        return Err(invalid(
            "an attack begins after 1970, ends after it began and has a known time zone",
        ));
    }
    not_ahead(attack.start, now, "the start")?;
    if let Some(end) = attack.end {
        not_ahead(end, now, "the end")?;
    }
    Ok(())
}

/// A sign that the attack is still on, for one that has no end and that no
/// later attack follows. A tap on an older attack, from a screen that was
/// left open, answers it and nothing more: a sign past the start of the later
/// attack would join the two into one that nobody can split again.
fn sign(attack: &mut mm::Attack, found: &Found, at: i64) {
    if attack.end.is_none() && found.next_start.is_none() {
        attack.sign = attack.sign.max(at);
        // Used, so it is not one whose end nobody knows: it is on.
        attack.end_unknown = false;
    }
}

impl Core {
    /// The migraine vault with `id`, open, if it is one.
    fn diary(
        &self,
        session: &mut Session,
        stored: &Stored,
        vault: &str,
        writable: bool,
    ) -> Result<Diary, CoreError> {
        let opened = session.opened(vault).map_err(problem)?;
        if opened.area != HealthArea::Migraine || (writable && !opened.can_write) {
            return Err(problem(HealthProblem::NotAllowed));
        }
        let can_write = opened.can_write;
        let person = stored
            .entry(vault)
            .ok_or_else(|| problem(HealthProblem::NotAllowed))?
            .vault
            .person_id
            .clone();
        let entries = self.records_in(session, vault)?;
        Ok(Diary {
            vault: vault.to_owned(),
            person,
            can_write,
            entries,
        })
    }

    /// The diary of a person, on or off.
    fn diary_for(
        &self,
        session: &mut Session,
        stored: &Stored,
        person: &str,
        writable: bool,
    ) -> Result<Diary, CoreError> {
        let handle = find_vault(session, stored, person, HealthArea::Migraine)?;
        self.diary(session, stored, &handle.id, writable)
    }

    /// The diary of a person, which must be on when it is written.
    fn diary_of(
        &self,
        session: &mut Session,
        stored: &Stored,
        person: &str,
        writable: bool,
    ) -> Result<Diary, CoreError> {
        let diary = self.diary_for(session, stored, person, writable)?;
        if writable && !diary.enabled() {
            return Err(off());
        }
        Ok(diary)
    }

    /// The diary and the attack a key names. The attack's id may be one the
    /// attack replaced.
    fn attack_in(
        &self,
        session: &mut Session,
        stored: &Stored,
        key: &str,
        now: i64,
    ) -> Result<(Diary, Found), CoreError> {
        let (vault, attack) = split_key(key)?;
        let diary = self.diary(session, stored, vault, true)?;
        if !diary.enabled() {
            return Err(off());
        }
        let found = found_in(&diary, attack, now)?;
        Ok((diary, found))
    }

    /// Puts the merged attack with its change into the kept record, and
    /// then deletes the records it replaces. Only what differs from the kept
    /// record is written.
    fn write_attack(
        &self,
        session: &mut Session,
        stored: &Stored,
        diary: &Diary,
        found: &Found,
        next: &mm::Attack,
    ) -> Result<(), CoreError> {
        let kept = &found.attack.id;
        // What would join another attack could not be told apart again, and
        // the next write would delete its record.
        if runs_into_another(&found.all, Some(kept), next) {
            return Err(invalid("the attack would run into another one"));
        }
        let held = diary
            .entries
            .iter()
            .find(|entry| entry.id == *kept)
            .ok_or_else(|| no_such("attack"))?;
        let before = attack_of(held).map_or(0, |a| a.last_sign());
        // Above every record it replaces, so that this one's fields win if a
        // replaced record comes back from a phone that was offline.
        let saved = clock().max(found.attack.saved.saturating_add(1));
        // What was changed is said now; every other answer keeps the moment
        // it was said, also when it is written into the kept record.
        let mut next = next.clone();
        next.stamp_changes(&found.attack, saved);
        let next = &next;
        let mut fields: Vec<(String, Value)> = attack_pairs(next)
            .into_iter()
            .filter(|(name, value)| match held.fields.get(name) {
                Some(have) => have != value,
                // The last sign of a record that has none is its start.
                None if name == "sign" => next.sign != before,
                None => !is_default(name, value),
            })
            .collect();
        fields.push(("saved".to_owned(), json!(saved)));
        self.put_in(session, stored, &diary.held(), ATTACK, kept, fields)?;
        for id in found.members.iter().filter(|id| *id != kept) {
            self.delete_in(session, stored, &diary.held(), ATTACK, id)?;
        }
        Ok(())
    }

    /// Writes an attack that has no record yet.
    fn create_attack(
        &self,
        session: &mut Session,
        stored: &Stored,
        diary: &Diary,
        attack: &mm::Attack,
        extra: Vec<(String, Value)>,
    ) -> Result<String, CoreError> {
        let mut fields = attack_pairs(attack);
        fields.retain(|(name, value)| !is_default(name, value));
        fields.extend(extra);
        fields.push(("saved".to_owned(), json!(clock())));
        self.put_in(session, stored, &diary.held(), ATTACK, "", fields)
    }
}

/// The attack with `id`, or one that replaced it, among the joined records.
fn found_in(diary: &Diary, id: &str, now: i64) -> Result<Found, CoreError> {
    let clusters = mm::clusters(&diary.records());
    let all: Vec<mm::Attack> = clusters.iter().map(|(a, _)| a.clone()).collect();
    let infos = diary.attacks(now);
    // A record that is in the vault names its attack. Only if it is not,
    // what an attack lists as joined does: that may hold an id that is an
    // attack of its own now, which is not touched.
    let index = clusters
        .iter()
        .position(|(_, ids)| ids.iter().any(|record| record == id))
        .or_else(|| all.iter().position(|a| a.joined.iter().any(|j| j == id)))
        .ok_or_else(|| no_such("attack"))?;
    let (attack, members) = clusters[index].clone();
    let info = infos
        .into_iter()
        .find(|info| info.id == attack.id)
        .ok_or_else(|| no_such("attack"))?;
    Ok(Found {
        next_start: all.get(index + 1).map(|a| a.start),
        attack,
        info,
        members,
        all,
    })
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// What the notification and the widget draw: the attacks that run, for
    /// the person and the children they look after, from one read. Works
    /// while the phone is locked. Only diaries this person accepted
    /// themself, and only those they may write, count: somebody who is
    /// shared the diary gets none.
    ///
    /// With `ask_to_unlock` on and no open session, no medicine has a name
    /// here: the screen then offers "a medicine was taken" and the dose is
    /// named later.
    pub fn migraine_now(&self, now_ms: i64) -> Result<MigraineNow, CoreError> {
        let now = moment(now_ms, "now")?;
        let prefs = self.health_prefs()?;
        let hide = prefs.ask_to_unlock && {
            let live = self.live();
            // A clock set back counts as time up: the phone fails closed.
            live.session.is_none()
                || live
                    .left_ms
                    .is_some_and(|left| now_ms < left || now_ms - left >= AWAY_MS)
        };
        let (enabled, own_enabled, running, infos) = self.with_keys(|session, stored| {
            let mine: Vec<String> = stored
                .kept
                .iter()
                .filter(|kept| kept.trusted && trust::accepted_by_self(&stored.pins, &kept.vault))
                .map(|kept| kept.vault.id.clone())
                .collect();
            let (mut enabled, mut own_enabled, mut running, mut infos) =
                (false, false, Vec::new(), Vec::new());
            for vault in mine {
                let Ok(opened) = session.opened(&vault) else {
                    continue;
                };
                if opened.area != HealthArea::Migraine || !opened.can_write {
                    continue;
                }
                // A vault that does not open is not this person's to show; any
                // other failure is not to be passed over in silence.
                let diary = match self.diary(session, stored, &vault, true) {
                    Ok(diary) => diary,
                    Err(CoreError::Health { .. }) => continue,
                    Err(other) => return Err(other),
                };
                if !diary.enabled() {
                    continue;
                }
                enabled = true;
                own_enabled |= diary.person == stored.person;
                let offered: Vec<MigraineMedicineInfo> = if hide {
                    Vec::new()
                } else {
                    diary.offered().iter().map(medicine_info).collect()
                };
                for info in diary.attacks(now) {
                    if !matches!(info.state, mm::State::Running | mm::State::Unsure) {
                        continue;
                    }
                    running.push(running_of(&diary, &info, &offered, now, hide));
                    infos.push(info);
                }
            }
            Ok((enabled, own_enabled, running, infos))
        })?;
        Ok(MigraineNow {
            enabled,
            own_enabled,
            discreet: prefs.discreet,
            names_hidden: hide,
            running,
            next_change_ms: mm::next_change(&infos, now),
        })
    }

    /// An attack begins at `at_ms`, noted in `zone`: the key to give to the
    /// functions below. Works while the phone is locked.
    ///
    /// An attack of the person that is running, or unsure, is returned
    /// instead of a second one, which is what two quick taps and two phones
    /// both mean. With `new_one` it is another one: the old one is marked as
    /// one whose end is not known, and must have been last signed before
    /// this one begins.
    pub fn migraine_start(
        &self,
        person: String,
        at_ms: i64,
        zone: String,
        new_one: bool,
    ) -> Result<String, CoreError> {
        let now = clock();
        let at = not_ahead(at_ms, now, "the start")?;
        let zone = zone_of(&zone)?.to_owned();
        self.with_keys(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            let new = mm::Attack::new("", at, &zone);
            let open = diary
                .attacks(now)
                .into_iter()
                .rev()
                .find(|a| matches!(a.state, mm::State::Running | mm::State::Unsure));
            let mut all = mm::join(&diary.records());
            if let Some(open) = &open {
                if !new_one {
                    return Ok(key_of(&diary.vault, &open.id));
                }
                if at <= open.sign {
                    return Err(invalid(
                        "a new attack begins after the last sign of the one that was open",
                    ));
                }
                for a in all.iter_mut().filter(|a| a.id == open.id) {
                    a.end_unknown = true;
                }
            }
            if runs_into_another(&all, None, &new) {
                // The end somebody said lies after this start: another phone's
                // clock ran ahead. If that was the last attack and its end is
                // still to come, it is the one that goes on.
                let last = all.last().filter(|a| a.end.is_some_and(|end| end > now));
                let (Some(last), None) = (last, &open) else {
                    return Err(invalid(
                        "this start lies inside an attack that is already over or open",
                    ));
                };
                let found = found_in(&diary, &last.id, now)?;
                let mut next = found.attack.clone();
                next.end = None;
                sign(&mut next, &found, now);
                self.write_attack(session, stored, &diary, &found, &next)?;
                return Ok(key_of(&diary.vault, &found.attack.id));
            }
            let mut after = Vec::new();
            if let Some(open) = open {
                let found = found_in(&diary, &open.id, now)?;
                let mut next = found.attack.clone();
                next.end_unknown = true;
                self.write_attack(session, stored, &diary, &found, &next)?;
                // So that taking the new attack back can take this back.
                after.push(("after".to_owned(), json!(found.attack.id)));
            }
            let id = self.create_attack(session, stored, &diary, &new, after)?;
            Ok(key_of(&diary.vault, &id))
        })
    }

    /// Says something of a running attack: strength, side, aura, nausea,
    /// light, sound, triggers, a note, an earlier start or its kind. Works
    /// while locked, and counts as a sign that the attack is on.
    pub fn migraine_note(&self, key: String, draft: AttackDraft) -> Result<(), CoreError> {
        let now = clock();
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            let mut next = found.attack.clone();
            apply_draft(&mut next, &draft, false, now)?;
            check(&next, now)?;
            sign(&mut next, &found, now);
            self.write_attack(session, stored, &diary, &found, &next)
        })
    }

    /// A medicine was taken at `at_ms`: its id, or empty for one whose name
    /// is told later. Returns the dose's id; the same medicine by the same
    /// person within two minutes returns the first dose, so that a double tap
    /// is one dose. Works while locked.
    pub fn migraine_take(
        &self,
        key: String,
        medicine: String,
        at_ms: i64,
        zone: String,
    ) -> Result<String, CoreError> {
        let now = clock();
        let at = not_ahead(at_ms, now, "the time of the dose")?;
        let zone = zone_of(&zone)?.to_owned();
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            let me = stored.person.clone();
            let known = diary.medicines();
            let chosen = match medicine.as_str() {
                "" => None,
                id => Some(
                    known
                        .iter()
                        .find(|m| m.id == id)
                        .ok_or_else(|| no_such("medicine"))?,
                ),
            };
            let mut next = found.attack.clone();
            sign(&mut next, &found, now);
            let window = if medicine.is_empty() {
                TWICE_UNNAMED_MS
            } else {
                TWICE_MS
            };
            let twice = diary
                .doses()
                .into_iter()
                .find(|d| d.medicine == medicine && d.by == me && (d.at - at).abs() <= window);
            let id = match twice {
                Some(first) => first.id,
                None => {
                    let dose = mm::Dose {
                        id: String::new(),
                        medicine: medicine.clone(),
                        name: chosen.map(|m| m.name.clone()).unwrap_or_default(),
                        dose: chosen.map(|m| m.dose.clone()).unwrap_or_default(),
                        counts: chosen.is_none_or(|m| m.counts),
                        at,
                        zone,
                        by: me,
                        effect: mm::Effect::NotSaid,
                    };
                    // A dose that this attack would not hold would show up
                    // nowhere near it.
                    let mut others: Vec<mm::Attack> = found
                        .all
                        .iter()
                        .filter(|a| a.id != next.id)
                        .cloned()
                        .collect();
                    others.push(next.clone());
                    if mm::owner(&others, &dose) != Some(next.id.as_str()) {
                        return Err(invalid("the dose is not within the attack"));
                    }
                    self.put_in(session, stored, &diary.held(), DOSE, "", dose_fields(&dose))?
                }
            };
            self.write_attack(session, stored, &diary, &found, &next)?;
            Ok(id)
        })
    }

    /// Takes back a dose that was noted by mistake. Works while locked.
    pub fn migraine_untake(&self, key: String, dose: String) -> Result<(), CoreError> {
        let now = clock();
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            if !found.info.doses.iter().any(|d| d.id == dose) {
                return Err(no_such("dose"));
            }
            self.delete_in(session, stored, &diary.held(), DOSE, &dose)
        })
    }

    /// How the doses that are due worked: one answer for all of them, two to
    /// 24 hours after each. With `NotSaid` the answers given in that time are
    /// taken back, stored as "not said" with their time, so that the question
    /// is due again and a wrong tap is undone on other phones too. Works while
    /// locked. When nothing waits, because another phone answered, nothing is
    /// written.
    pub fn migraine_effect(
        &self,
        key: String,
        effect: Effect,
        now_ms: i64,
    ) -> Result<(), CoreError> {
        let now = not_ahead(now_ms, clock(), "now")?;
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            let back = effect == Effect::NotSaid;
            let due: Vec<&mm::Dose> = found
                .info
                .doses
                .iter()
                .filter(|d| {
                    if back {
                        mm::effect_given(d, now)
                    } else {
                        mm::effect_due(d, now)
                    }
                })
                .collect();
            if due.is_empty() {
                return Ok(());
            }
            let word = effect_word(mm::Effect::from(effect));
            for dose in due {
                self.put_in(
                    session,
                    stored,
                    &diary.held(),
                    DOSE,
                    &dose.id,
                    pairs([("effect", json!(word))]),
                )?;
            }
            let mut next = found.attack.clone();
            sign(&mut next, &found, now);
            self.write_attack(session, stored, &diary, &found, &next)
        })
    }

    /// The attack is still on: a sign at `now_ms`. Works while locked. Refused
    /// for one that is over (see `migraine_resume`) or that a later attack
    /// follows.
    pub fn migraine_still(&self, key: String, now_ms: i64) -> Result<(), CoreError> {
        let now = not_ahead(now_ms, clock(), "now")?;
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            if found.attack.end.is_some() {
                return Err(invalid("the attack is over; it can be resumed"));
            }
            if found.next_start.is_some() {
                return Err(invalid("a later attack has begun"));
            }
            let mut next = found.attack.clone();
            next.end_unknown = false;
            sign(&mut next, &found, now);
            self.write_attack(session, stored, &diary, &found, &next)
        })
    }

    /// The attack was over at `end_ms`, which is after its start and not
    /// after a later attack began. Works while locked.
    pub fn migraine_end(&self, key: String, end_ms: i64) -> Result<(), CoreError> {
        let now = clock();
        let end = not_ahead(end_ms, now, "the end")?;
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            let mut next = found.attack.clone();
            next.end = Some(end);
            next.end_unknown = false;
            check(&next, now)?;
            if found.next_start.is_some_and(|later| end > later) {
                return Err(invalid("the attack ends before the next one begins"));
            }
            self.write_attack(session, stored, &diary, &found, &next)
        })
    }

    /// "It goes on after all": takes the end back. Refused later than 24
    /// hours after the end, or once a later attack exists. Works while
    /// locked.
    pub fn migraine_resume(&self, key: String) -> Result<(), CoreError> {
        let now = clock();
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            let Some(end) = found.attack.end else {
                return Err(invalid("the attack is not over"));
            };
            if now.saturating_sub(end) > RESUME_MS {
                return Err(invalid("the attack ended more than a day ago"));
            }
            if found.next_start.is_some() {
                return Err(invalid("a later attack has begun"));
            }
            let mut next = found.attack.clone();
            next.end = None;
            sign(&mut next, &found, now);
            self.write_attack(session, stored, &diary, &found, &next)
        })
    }

    /// Takes back an attack that was started by mistake, in its first ten
    /// minutes. Doses stay. Works while locked.
    pub fn migraine_cancel(&self, key: String) -> Result<(), CoreError> {
        let now = clock();
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            if !mm::can_cancel(&found.info, now) {
                return Err(invalid(
                    "an attack can be taken back in its first ten minutes",
                ));
            }
            // The attack this one marked as without a known end, if it did.
            let after: Option<String> = of_kind(&diary.entries, ATTACK)
                .filter(|entry| found.members.contains(&entry.id))
                .find_map(|entry| {
                    let f = Fields(entry);
                    f.has("after").then(|| f.str("after").to_owned())
                });
            for id in &found.members {
                self.delete_in(session, stored, &diary.held(), ATTACK, id)?;
            }
            if let Some(after) = after {
                let diary = self.diary(session, stored, &diary.vault, true)?;
                if let Ok(back) = found_in(&diary, &after, now)
                    && back.attack.end.is_none()
                    && back.attack.end_unknown
                {
                    let mut next = back.attack.clone();
                    next.end_unknown = false;
                    self.write_attack(session, stored, &diary, &back, &next)?;
                }
            }
            Ok(())
        })
    }
}

fn dose_fields(dose: &mm::Dose) -> Vec<(String, Value)> {
    pairs([
        ("medicine", json!(dose.medicine)),
        ("name", json!(dose.name)),
        ("dose", json!(dose.dose)),
        ("counts", json!(dose.counts)),
        ("at", json!(dose.at)),
        ("zone", json!(dose.zone)),
        ("by", json!(dose.by)),
        ("effect", json!(effect_word(dose.effect))),
    ])
}

// --- what needs the health screens open ---------------------------------------------

/// A medicine to add or change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineMedicineDraft {
    /// Empty for a new one.
    pub id: String,
    pub name: String,
    pub dose: String,
    pub counts: bool,
}

/// A dose to add or change, taken in an attack or without one. Which attack
/// it belongs to is decided by its time.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineDoseDraft {
    /// Empty for a new one.
    pub id: String,
    /// A medicine of the diary, or empty. With one, its name, dose and
    /// counting are used and the fields below are not.
    pub medicine: String,
    pub name: String,
    pub dose: String,
    pub counts: bool,
    pub at: i64,
    pub zone: String,
    pub effect: Effect,
}

/// A medicine the person noted as needed in the illness diary. Taking it
/// over copies its name into this diary, which everybody who reads this
/// diary then sees.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MedicineIdea {
    pub name: String,
    pub dose: String,
}

/// One calendar month of the overview.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineMonth {
    pub year: i32,
    pub month: u8,
    /// The day of the month the diary was turned on, when that is this
    /// month and not its first: the days before it were not kept.
    pub since_day: Option<u8>,
    /// Attacks that began in this month, however far they went on.
    pub attacks: u32,
    pub headache_days: u32,
    pub migraine_days: u32,
    /// Days with a dose that counts. Days are counted, not tablets.
    pub painkiller_days: u32,
    /// From ten painkiller days: the text about frequent use is shown.
    pub painkiller_note: bool,
    /// From fifteen headache days: the text to take the summary to the
    /// practice is shown.
    pub headache_note: bool,
}

/// How often a trigger was ticked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct TriggerCount {
    pub id: String,
    pub attacks: u32,
}

/// How the doses that stand alone worked. Shown with the number answered,
/// never as a percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct EffectSummary {
    /// Doses with no other dose within two hours.
    pub alone: u32,
    pub answered: u32,
    pub free: u32,
    pub better: u32,
    pub none: u32,
}

impl From<mm::EffectCounts> for EffectSummary {
    fn from(counts: mm::EffectCounts) -> Self {
        Self {
            alone: counts.alone,
            answered: counts.answered,
            free: counts.free,
            better: counts.better,
            none: counts.none,
        }
    }
}

/// What one medicine adds up to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineMedicineFigures {
    pub name: String,
    /// Days it was taken, whether they count or not.
    pub days: u32,
    pub doses: u32,
    pub effects: EffectSummary,
}

/// What the Migraine page draws, as of `now` and the viewer's zone. The same
/// for whoever reads the diary: nothing of the illness diary or the cycle
/// goes into it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineOverview {
    /// Off: everything below is empty.
    pub enabled: bool,
    /// `YYYY-MM-DD`: the day the diary was turned on, the earliest of
    /// several phones.
    pub since: String,
    /// The person, or a guardian: may change it.
    pub can_write: bool,
    /// Attacks that run or may still run, for the page's first line.
    pub running: Vec<RunningAttack>,
    /// Attacks nobody said the end of, and that are no longer asked about:
    /// "when was it over?".
    pub unended: Vec<AttackInfo>,
    /// The latest attacks, the newest first, at most thirty.
    pub attacks: Vec<AttackInfo>,
    /// The last twelve months, the oldest first. Months before `since` are in
    /// only when they hold entries.
    pub months: Vec<MigraineMonth>,
    /// Days with painkillers or migraine medicine in the last 30 days,
    /// today included.
    pub painkiller_days_lately: u32,
    /// From ten of them: the text about frequent use is shown.
    pub painkiller_note: bool,
    /// The usual length of the attacks of these months with an end, from
    /// three of them.
    pub median_minutes: Option<u32>,
    /// All attacks of these months, ticked or not.
    pub trigger_attacks: u32,
    /// Counts only: ticks on attacks alone allow no comparison.
    pub triggers: Vec<TriggerCount>,
    pub effects: EffectSummary,
    pub medicines: Vec<MigraineMedicineInfo>,
}

/// What a day of the calendar shows. Days with nothing are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineDay {
    pub day: String,
    /// An attack of either kind was on.
    pub headache: bool,
    /// An attack not marked as another headache was on.
    pub migraine: bool,
    /// A dose that counts was taken.
    pub painkiller: bool,
    pub attacks: u32,
    pub doses: u32,
}

/// The number of a day in the cycle, from the cycle diary.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CycleDayNumber {
    pub day: String,
    /// 1 on the first day of a period.
    pub number: u32,
}

/// A dose on the printed summary.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ReportDose {
    pub at: i64,
    pub zone: String,
    pub name: String,
    pub dose: String,
    pub effect: Effect,
}

/// One attack on the printed summary.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ReportAttack {
    pub start: i64,
    pub end: Option<i64>,
    /// No end, on purpose: somebody said it is not known. Without it, an
    /// attack with no end was never said to be over.
    pub end_unknown: bool,
    pub zone: String,
    pub first_day: String,
    pub last_day: String,
    pub minutes: Option<u32>,
    pub headache_only: bool,
    pub pain: Pain,
    pub side: Side,
    pub aura: Said,
    pub nausea: Said,
    pub light: Said,
    pub sound: Said,
    pub triggers: Vec<String>,
    /// Empty unless the notes were asked for.
    pub note: String,
    /// Only when asked for and only for somebody who holds the cycle diary.
    pub cycle_day: Option<u32>,
    pub doses: Vec<ReportDose>,
}

/// What the printed summary is made of, from the diary alone.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct MigraineReport {
    pub from: String,
    pub to: String,
    /// The day of `now_ms` in the viewer's zone.
    pub made_on: String,
    /// Attacks that began in the range.
    pub attacks: u32,
    pub headache_days: u32,
    pub migraine_days: u32,
    pub painkiller_days: u32,
    pub median_minutes: Option<u32>,
    /// Only months the range touches.
    pub months: Vec<MigraineMonth>,
    /// Per medicine, the most days first.
    pub medicines: Vec<MigraineMedicineFigures>,
    /// Attacks of the range whose end nobody said and nobody said was not
    /// known: it was never asked, or never answered.
    pub without_end: u32,
    /// Attacks of the range whose end somebody said they do not know: that
    /// is an answer, not a gap.
    pub end_unknown: u32,
    /// The oldest first.
    pub lines: Vec<ReportAttack>,
}

/// The most attacks the overview lists.
const LATEST: usize = 30;
/// How many months the overview covers.
const MONTHS: i64 = 12;

fn month_of(row: &mm::MonthRow) -> MigraineMonth {
    MigraineMonth {
        year: row.month.year,
        month: row.month.month,
        since_day: row.since_day,
        attacks: row.attacks,
        headache_days: row.days.headache,
        migraine_days: row.days.migraine,
        painkiller_days: row.painkiller_days,
        painkiller_note: row.painkiller_days >= mm::PAINKILLER_NOTE_DAYS,
        headache_note: row.days.headache >= mm::HEADACHE_NOTE_DAYS,
    }
}

/// The first day of the month `count - 1` months before `day`'s.
fn months_back(day: Day, count: i64) -> Result<Day, CoreError> {
    let total = i64::from(day.year()) * 12 + i64::from(day.month()) - count;
    i32::try_from(total.div_euclid(12))
        .ok()
        .and_then(|year| {
            let month = u8::try_from(total.rem_euclid(12) + 1).ok()?;
            Day::new(year, month, 1).ok()
        })
        .ok_or_else(|| invalid("the clock is wrong"))
}

fn local(ms: i64, zone: &str) -> Result<Day, CoreError> {
    day_at(ms, zone).ok_or_else(|| invalid("the clock is wrong"))
}

/// The ids of the settings record to write to (the smallest, so that phones
/// that have synced share it) and the `saved` that beats every one of them.
fn settings_slot(entries: &[VaultEntry]) -> (String, i64) {
    let id = of_kind(entries, SETTINGS)
        .map(|entry| entry.id.clone())
        .min()
        .unwrap_or_default();
    let newest = of_kind(entries, SETTINGS)
        .filter_map(|entry| Fields(entry).int("saved"))
        .max()
        .unwrap_or(0);
    (id, clock().max(newest.saturating_add(1)))
}

fn overview_of(diary: &Diary, now: i64, zone: &str) -> Result<MigraineOverview, CoreError> {
    let (enabled, since) = settings_of(&diary.entries);
    let off = MigraineOverview {
        enabled: false,
        since: String::new(),
        can_write: diary.can_write,
        running: Vec::new(),
        unended: Vec::new(),
        attacks: Vec::new(),
        months: Vec::new(),
        painkiller_days_lately: 0,
        painkiller_note: false,
        median_minutes: None,
        trigger_attacks: 0,
        triggers: Vec::new(),
        effects: EffectSummary::from(mm::EffectCounts::default()),
        medicines: Vec::new(),
    };
    if !enabled {
        return Ok(off);
    }
    let today = local(now, zone)?;
    let since = since.unwrap_or(today);
    let attacks = diary.attacks(now);
    let doses = diary.doses();
    let window_start = months_back(today, MONTHS)?;
    let window_month = mm::Month::of(window_start);
    let months: Vec<MigraineMonth> = mm::months(since, today, &attacks, &doses)
        .iter()
        .filter(|row| row.month >= window_month)
        .map(month_of)
        .collect();
    let in_window: Vec<mm::AttackInfo> = attacks
        .iter()
        .filter(|a| a.first_day >= window_start)
        .cloned()
        .collect();
    let offered: Vec<MigraineMedicineInfo> = diary.offered().iter().map(medicine_info).collect();
    let lately = mm::painkiller_days_lately(&doses, now, zone)
        .ok_or_else(|| invalid("the time zone is not known"))?;
    let counts = mm::trigger_counts(&in_window);
    let mut medicines: Vec<MigraineMedicineInfo> =
        diary.medicines().iter().map(medicine_info).collect();
    medicines.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    let mut latest: Vec<AttackInfo> = attacks
        .iter()
        .rev()
        .map(|a| attack_info(a, false))
        .collect();
    latest.truncate(LATEST);
    Ok(MigraineOverview {
        enabled: true,
        since: since.to_string(),
        can_write: diary.can_write,
        running: attacks
            .iter()
            .filter(|a| matches!(a.state, mm::State::Running | mm::State::Unsure))
            .map(|a| running_of(diary, a, &offered, now, false))
            .collect(),
        unended: attacks
            .iter()
            .rev()
            .filter(|a| a.state == mm::State::Unended && !a.end_unknown)
            .map(|a| attack_info(a, false))
            .collect(),
        attacks: latest,
        months,
        painkiller_days_lately: lately,
        painkiller_note: lately >= mm::PAINKILLER_NOTE_DAYS,
        median_minutes: mm::median_minutes(&in_window),
        trigger_attacks: counts.attacks,
        triggers: counts
            .ticked
            .iter()
            .map(|(id, attacks)| TriggerCount {
                id: (*id).to_owned(),
                attacks: *attacks,
            })
            .collect(),
        effects: mm::effect_counts(&doses, window_start, today).into(),
        medicines,
    })
}

fn local_day_of(dose: &mm::Dose) -> Option<Day> {
    lafamilia_model::local_day(dose.at, &dose.zone)
}

fn report_of(
    diary: &Diary,
    cycle: Option<&BTreeMap<Day, u32>>,
    range: (Day, Day),
    now: i64,
    zone: &str,
    notes: bool,
) -> Result<MigraineReport, CoreError> {
    let (from, to) = range;
    let (_, since) = settings_of(&diary.entries);
    let today = local(now, zone)?;
    let attacks = diary.attacks(now);
    let doses = diary.doses();
    let began: Vec<&mm::AttackInfo> = attacks
        .iter()
        .filter(|a| (from..=to).contains(&a.first_day))
        .collect();
    let counts = mm::day_counts(&attacks, from, to);
    let months = mm::months(since.unwrap_or(today), today, &attacks, &doses)
        .iter()
        .filter(|row| row.month >= mm::Month::of(from) && row.month <= mm::Month::of(to))
        .map(month_of)
        .collect();
    let infos: Vec<mm::AttackInfo> = began.iter().map(|a| (*a).clone()).collect();
    Ok(MigraineReport {
        from: from.to_string(),
        to: to.to_string(),
        made_on: today.to_string(),
        attacks: u32::try_from(began.len()).unwrap_or(u32::MAX),
        headache_days: counts.headache,
        migraine_days: counts.migraine,
        painkiller_days: mm::painkiller_days(&doses, from, to),
        median_minutes: mm::median_minutes(&infos),
        months,
        medicines: mm::per_medicine(&doses, from, to)
            .into_iter()
            .map(|m| MigraineMedicineFigures {
                name: m.name,
                days: m.days,
                doses: m.doses,
                effects: m.effects.into(),
            })
            .collect(),
        without_end: u32::try_from(
            began
                .iter()
                .filter(|a| a.end.is_none() && !a.end_unknown)
                .count(),
        )
        .unwrap_or(u32::MAX),
        end_unknown: u32::try_from(began.iter().filter(|a| a.end_unknown).count())
            .unwrap_or(u32::MAX),
        lines: began
            .iter()
            .map(|a| ReportAttack {
                start: a.start,
                end: a.end,
                end_unknown: a.end_unknown,
                zone: a.zone.clone(),
                first_day: a.first_day.to_string(),
                last_day: a.last_day.to_string(),
                minutes: a.minutes,
                headache_only: a.headache_only,
                pain: a.pain.into(),
                side: a.side.into(),
                aura: a.aura.into(),
                nausea: a.nausea.into(),
                light: a.light.into(),
                sound: a.sound.into(),
                triggers: a.triggers.clone(),
                note: if notes { a.note.clone() } else { String::new() },
                cycle_day: cycle.and_then(|numbers| numbers.get(&a.first_day).copied()),
                doses: a
                    .doses
                    .iter()
                    .map(|d| ReportDose {
                        at: d.at,
                        zone: d.zone.clone(),
                        name: d.name.clone(),
                        dose: d.dose.clone(),
                        effect: d.effect.into(),
                    })
                    .collect(),
            })
            .collect(),
    })
}

/// Whether an attack, with the change that is meant, would run into another
/// one: the model joins what overlaps or follows an open attack closely, and
/// an attack entered afterwards must not vanish into one.
fn runs_into_another(all: &[mm::Attack], replacing: Option<&str>, next: &mm::Attack) -> bool {
    let others: Vec<mm::Attack> = all
        .iter()
        .filter(|a| Some(a.id.as_str()) != replacing)
        .cloned()
        .collect();
    let mut with = others.clone();
    let mut next = next.clone();
    if next.id.is_empty() {
        // After any id a record can have.
        next.id = "~".to_owned();
    }
    with.push(next);
    mm::join(&with).len() != others.len() + 1
}

impl Core {
    /// What is wrong with a vault of this phone, if anything.
    fn vault_problem(&self, vault: &str) -> Result<Option<HealthProblem>, CoreError> {
        self.unlocked(|_, stored| Ok(stored.entry(vault).and_then(|kept| kept.problem)))
    }

    /// Why a person has no migraine vault that opens: what is wrong with one
    /// of theirs, else that it is not there.
    fn why_missing(&self, person: &str) -> CoreError {
        self.unlocked(|session, stored| {
            for kept in stored.kept.iter().filter(|k| k.vault.person_id == person) {
                if let Some(wrong) = kept.problem {
                    return Ok(wrong);
                }
                if let Err(wrong) = session.opened(&kept.vault.id) {
                    return Ok(wrong);
                }
            }
            Ok(HealthProblem::NotAllowed)
        })
        .map_or_else(|error| error, problem)
    }

    /// What the page can do for one person, from the vaults this phone has.
    fn person_in(
        &self,
        session: &mut Session,
        stored: &mut Stored,
        me: &str,
        person: &str,
    ) -> Result<MigrainePerson, CoreError> {
        let mut out = MigrainePerson {
            person_id: person.to_owned(),
            name: stored.pins.display_name(person),
            usable: false,
            can_turn_on: false,
            keepers: Vec::new(),
            problem: None,
        };
        match find_vault(session, stored, person, HealthArea::Migraine) {
            Ok(handle) => match self.diary(session, stored, &handle.id, false) {
                Ok(diary) => {
                    out.usable = true;
                    out.can_turn_on = diary.can_write && !diary.enabled();
                }
                Err(CoreError::Health { problem }) => out.problem = Some(problem),
                Err(other) => return Err(other),
            },
            Err(CoreError::Health {
                problem: HealthProblem::NotAllowed,
            }) => {
                // No vault that opens. Is there one that does not?
                let wrong = stored
                    .kept
                    .iter()
                    .filter(|kept| kept.vault.person_id == person)
                    .find_map(|kept| {
                        let area = session
                            .opened_raw(&kept.vault.id)
                            .map(|opened| opened.area)
                            .ok()
                            .or(kept.area);
                        let error = kept
                            .problem
                            .or_else(|| session.opened_raw(&kept.vault.id).err());
                        (area == Some(HealthArea::Migraine))
                            .then_some(error)
                            .flatten()
                    });
                if wrong.is_some() {
                    out.problem = wrong;
                } else if person == me {
                    // Turning on makes it, as the next refresh would.
                    out.can_turn_on = true;
                } else {
                    match self.child_keepers(session, stored, person) {
                        Ok(keepers) => {
                            out.can_turn_on = true;
                            out.keepers = keepers
                                .iter()
                                .map(|keeper| stored.pins.display_name(keeper))
                                .collect();
                        }
                        Err(CoreError::Health { problem }) => out.problem = Some(problem),
                        Err(other) => return Err(other),
                    }
                }
            }
            Err(CoreError::Health { problem }) => out.problem = Some(problem),
            Err(other) => return Err(other),
        }
        Ok(out)
    }

    /// Writes whether the diary is on into the settings record that phones
    /// share. A day it was turned on from goes into a record of its own, so
    /// that two phones that turn it on apart each keep theirs and the
    /// earliest is the one read.
    fn write_settings(
        &self,
        session: &mut Session,
        stored: &Stored,
        diary: &Diary,
        enabled: bool,
        since: Option<Day>,
    ) -> Result<(), CoreError> {
        let (id, saved) = settings_slot(&diary.entries);
        let mut fields = pairs([("enabled", json!(enabled)), ("saved", json!(saved))]);
        let id = match since {
            Some(since) => {
                fields.push(("since".to_owned(), json!(since.to_string())));
                String::new()
            }
            None => id,
        };
        self.put_in(session, stored, &diary.held(), SETTINGS, &id, fields)?;
        Ok(())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Turns the diary on for the person, or for a child they look after,
    /// from `today` (the earliest of several is kept). Does all the button
    /// needs: reads the server again, makes the vault if it is missing, then
    /// writes the settings.
    ///
    /// For the person it is the vault they lack of their own. For a child it
    /// is made with the keepers of the child's illness vault whose key this
    /// phone believes, and without the others; a guardian left out can be
    /// added later. If the other guardian was quicker, what they made is
    /// used. If the vault is still not there, the problem of the vault that
    /// stops it is returned, never success.
    pub async fn migraine_turn_on(&self, person: String, today: String) -> Result<(), CoreError> {
        let today = day_of(&today, "today")?;
        let me = self.me()?;
        if person != me && !self.is_guardian_of(&person, &me)? {
            return Err(problem(HealthProblem::NotAllowed));
        }
        match self.area(&person, HealthArea::Migraine) {
            Ok(handle) => {
                // A vault the server no longer has, or that does not open as
                // it should, takes entries that go nowhere: look again once,
                // which may find the one another phone made, and else say why.
                if self.vault_problem(&handle.id)?.is_some() {
                    let listing = self.hold_listing().await;
                    self.fetch_health(&listing).await?;
                    drop(listing);
                    let handle = self.area(&person, HealthArea::Migraine)?;
                    if let Some(wrong) = self.vault_problem(&handle.id)? {
                        return Err(problem(wrong));
                    }
                }
            }
            Err(CoreError::Health {
                problem: HealthProblem::NotAllowed,
            }) => {
                let listing = self.hold_listing().await;
                self.fetch_health(&listing).await?;
                if person == me {
                    self.repair_and_make(&listing).await?;
                } else {
                    self.make_child_vaults(&listing, &person).await?;
                }
                drop(listing);
                if self.area(&person, HealthArea::Migraine).is_err() {
                    return Err(self.why_missing(&person));
                }
            }
            Err(other) => return Err(other),
        }
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, true)?;
            let (enabled, since) = settings_of(&diary.entries);
            // Only an earlier day than the diary knows is written down.
            let earlier = since.is_none_or(|since| today < since);
            if enabled && !earlier {
                return Ok(());
            }
            self.write_settings(session, stored, &diary, true, earlier.then_some(today))
        })
    }

    /// For whom the page can be opened, in order: oneself, then the others by
    /// name. Others are those whose migraine vault this phone knows, and the
    /// children the caller looks after who have health vaults but no
    /// migraine vault yet. Needs the phone unlocked.
    pub fn migraine_people(&self) -> Result<Vec<MigrainePerson>, CoreError> {
        self.unlocked(|session, stored| {
            let me = stored.person.clone();
            let mut others: Vec<String> = Vec::new();
            let mut children: Vec<String> = Vec::new();
            for household in self.households()? {
                for member in household.members {
                    if member.role == MemberRole::Child
                        && self.is_guardian_of(&member.person_id, &me)?
                        && !children.contains(&member.person_id)
                    {
                        children.push(member.person_id);
                    }
                }
            }
            for kept in &stored.kept {
                let person = &kept.vault.person_id;
                let area = session
                    .opened_raw(&kept.vault.id)
                    .map(|opened| opened.area)
                    .ok()
                    .or(kept.area);
                if *person != me
                    && area == Some(HealthArea::Migraine)
                    && !others.contains(person)
                    && !stranded(self, &kept.vault)
                {
                    others.push(person.clone());
                }
            }
            for child in children {
                let has_vaults = stored
                    .kept
                    .iter()
                    .any(|kept| kept.vault.person_id == child && !stranded(self, &kept.vault));
                if has_vaults && !others.contains(&child) {
                    others.push(child);
                }
            }
            let mut named: Vec<(String, String)> = others
                .into_iter()
                .map(|person| (stored.pins.display_name(&person), person))
                .collect();
            named.sort();
            let mut people = Vec::new();
            for person in std::iter::once(me.clone()).chain(named.into_iter().map(|(_, id)| id)) {
                people.push(self.person_in(session, stored, &me, &person)?);
            }
            Ok(people)
        })
    }

    /// Turns the diary off. What is in it stays, and is shown again when it
    /// is turned on.
    pub fn migraine_turn_off(&self, person: String) -> Result<(), CoreError> {
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, true)?;
            if !diary.enabled() {
                return Ok(());
            }
            self.write_settings(session, stored, &diary, false, None)
        })
    }

    /// What the Migraine page draws. Works for whoever holds the migraine
    /// vault, the same figures for all of them. An error of `NotAllowed` says
    /// that there is no vault yet: `migraine_turn_on` makes it.
    pub fn migraine_overview(
        &self,
        person: String,
        now_ms: i64,
        zone: String,
    ) -> Result<MigraineOverview, CoreError> {
        let now = moment(now_ms, "now")?;
        let zone = zone_of(&zone)?.to_owned();
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, false)?;
            overview_of(&diary, now, &zone)
        })
    }

    /// The days `from..=to` (at most 400) that have an attack or a dose, the
    /// oldest first, for the month calendar.
    pub fn migraine_days(
        &self,
        person: String,
        from: String,
        to: String,
    ) -> Result<Vec<MigraineDay>, CoreError> {
        let (from, to) = range(&from, &to)?;
        let now = clock();
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, false)?;
            if !diary.enabled() {
                return Ok(Vec::new());
            }
            let attacks = diary.attacks(now);
            let doses = diary.doses();
            let mut found = Vec::new();
            let mut day = from;
            while day <= to {
                let on: Vec<&mm::AttackInfo> = attacks
                    .iter()
                    .filter(|a| (a.first_day..=a.last_day).contains(&day))
                    .collect();
                let taken: Vec<&mm::Dose> = doses
                    .iter()
                    .filter(|d| local_day_of(d) == Some(day))
                    .collect();
                if !on.is_empty() || !taken.is_empty() {
                    found.push(MigraineDay {
                        day: day.to_string(),
                        headache: !on.is_empty(),
                        migraine: on.iter().any(|a| !a.headache_only),
                        painkiller: taken.iter().any(|d| d.counts),
                        attacks: u32::try_from(on.len()).unwrap_or(u32::MAX),
                        doses: u32::try_from(taken.len()).unwrap_or(u32::MAX),
                    });
                }
                let Some(next) = day.plus_days(1) else { break };
                day = next;
            }
            Ok(found)
        })
    }

    /// Every dose of the days `from..=to` (at most 400), by the day in the
    /// zone it was noted in, the oldest first: also those that belong to no
    /// attack, so that a wrong one can be found, changed and deleted. Empty
    /// while the diary is off.
    pub fn migraine_doses(
        &self,
        person: String,
        from: String,
        to: String,
    ) -> Result<Vec<MigraineDoseInfo>, CoreError> {
        let (from, to) = range(&from, &to)?;
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, false)?;
            if !diary.enabled() {
                return Ok(Vec::new());
            }
            let mut doses: Vec<mm::Dose> = diary
                .doses()
                .into_iter()
                .filter(|d| local_day_of(d).is_some_and(|day| (from..=to).contains(&day)))
                .collect();
            doses.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
            Ok(doses.iter().map(|d| dose_info(d, false)).collect())
        })
    }

    /// Says something of an attack on the page, or enters one afterwards
    /// (`draft.id` empty: it needs a start and a zone). Returns its id. The
    /// end of an attack entered afterwards may be left out, or said not to
    /// be known. It is refused when it would run into another attack, and a
    /// start or an end more than five minutes ahead of the clock. Editing an
    /// old attack does not move its last sign.
    pub fn save_migraine_attack(
        &self,
        person: String,
        draft: AttackDraft,
    ) -> Result<String, CoreError> {
        let now = clock();
        self.unlocked(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            let all = mm::join(&diary.records());
            if draft.id.is_empty() {
                if draft.start.is_none() || draft.zone.is_none() {
                    return Err(invalid("an attack has a start and a time zone"));
                }
                let mut next = mm::Attack::new("", 0, "");
                apply_draft(&mut next, &draft, true, now)?;
                check(&next, now)?;
                if runs_into_another(&all, None, &next) {
                    return Err(invalid(
                        "the attack runs into another one; say when that one ended first",
                    ));
                }
                return self.create_attack(session, stored, &diary, &next, Vec::new());
            }
            let found = found_in(&diary, &draft.id, now)?;
            let mut next = found.attack.clone();
            apply_draft(&mut next, &draft, true, now)?;
            // Nothing was used after the start: the last sign goes with it,
            // else a corrected date would still span the old one.
            if draft.start.is_some() && found.attack.sign <= found.attack.start {
                next.sign = next.start;
            }
            check(&next, now)?;
            if runs_into_another(&all, Some(&found.attack.id), &next) {
                return Err(invalid("the attack would run into another one"));
            }
            self.write_attack(session, stored, &diary, &found, &next)?;
            Ok(found.attack.id)
        })
    }

    /// Takes an attack back, with all the records it was made of. Its doses
    /// stay, as doses of their own.
    pub fn delete_migraine_attack(&self, person: String, id: String) -> Result<(), CoreError> {
        let now = clock();
        self.unlocked(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            let found = found_in(&diary, &id, now)?;
            for member in &found.members {
                self.delete_in(session, stored, &diary.held(), ATTACK, member)?;
            }
            Ok(())
        })
    }

    /// The medicines of the diary, by name.
    pub fn migraine_medicines(
        &self,
        person: String,
    ) -> Result<Vec<MigraineMedicineInfo>, CoreError> {
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, false)?;
            // Everything is refused or empty while the diary is off.
            if !diary.enabled() {
                return Ok(Vec::new());
            }
            let mut all: Vec<MigraineMedicineInfo> =
                diary.medicines().iter().map(medicine_info).collect();
            all.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
            Ok(all)
        })
    }

    /// Adds or changes a medicine; returns its id. Whether it counts changes
    /// the days of old doses too.
    pub fn save_migraine_medicine(
        &self,
        person: String,
        draft: MigraineMedicineDraft,
    ) -> Result<String, CoreError> {
        let fields = pairs([
            ("name", json!(name_of(&draft.name, "a name")?)),
            ("dose", json!(short(&draft.dose, MAX_NAME, "a dose")?)),
            ("counts", json!(draft.counts)),
        ]);
        self.unlocked(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            self.put_in(session, stored, &diary.held(), MEDICINE, &draft.id, fields)
        })
    }

    /// Takes a medicine away. Its old doses keep their name, and whether they
    /// count as the medicine said when it went: the days of a figure that a
    /// doctor reads do not change by tidying up the list.
    pub fn delete_migraine_medicine(&self, person: String, id: String) -> Result<(), CoreError> {
        self.unlocked(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            if let Some(medicine) = diary.medicines().into_iter().find(|m| m.id == id) {
                for dose in of_kind(&diary.entries, DOSE) {
                    let f = Fields(dose);
                    if f.str("medicine") == id && f.flag("counts") != Some(medicine.counts) {
                        self.put_in(
                            session,
                            stored,
                            &diary.held(),
                            DOSE,
                            &dose.id,
                            pairs([("counts", json!(medicine.counts))]),
                        )?;
                    }
                }
            }
            self.delete_in(session, stored, &diary.held(), MEDICINE, &id)
        })
    }

    /// Adds or changes a dose, also one without an attack; returns its id.
    pub fn save_migraine_dose(
        &self,
        person: String,
        draft: MigraineDoseDraft,
    ) -> Result<String, CoreError> {
        let now = clock();
        let at = not_ahead(draft.at, now, "the time of the dose")?;
        let zone = zone_of(&draft.zone)?.to_owned();
        self.unlocked(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            let (name, dose, counts) = if draft.medicine.is_empty() {
                (
                    short(&draft.name, MAX_NAME, "a name")?,
                    short(&draft.dose, MAX_NAME, "a dose")?,
                    draft.counts,
                )
            } else {
                match diary
                    .medicines()
                    .into_iter()
                    .find(|m| m.id == draft.medicine)
                {
                    Some(medicine) => (medicine.name, medicine.dose, medicine.counts),
                    // A dose of a medicine that was taken away is still
                    // changed (its time, its effect), and keeps what it holds.
                    None => {
                        let held = of_kind(&diary.entries, DOSE)
                            .find(|e| {
                                !draft.id.is_empty()
                                    && e.id == draft.id
                                    && Fields(e).str("medicine") == draft.medicine
                            })
                            .ok_or_else(|| no_such("medicine"))?;
                        let f = Fields(held);
                        (
                            f.str("name").to_owned(),
                            f.str("dose").to_owned(),
                            f.flag("counts").unwrap_or(true),
                        )
                    }
                }
            };
            let mut fields = dose_fields(&mm::Dose {
                id: String::new(),
                medicine: draft.medicine.clone(),
                name,
                dose,
                counts,
                at,
                zone,
                by: stored.person.clone(),
                effect: mm::Effect::from(draft.effect),
            });
            if !draft.id.is_empty() {
                // Whoever noted it stays the one who did.
                fields.retain(|(name, _)| name != "by");
            }
            self.put_in(session, stored, &diary.held(), DOSE, &draft.id, fields)
        })
    }

    /// Takes a dose back.
    pub fn delete_migraine_dose(&self, person: String, id: String) -> Result<(), CoreError> {
        self.unlocked(|session, stored| {
            let diary = self.diary_of(session, stored, &person, true)?;
            self.delete_in(session, stored, &diary.held(), DOSE, &id)
        })
    }

    /// Medicines noted as needed in the illness diary and not in this one yet,
    /// by name. For somebody who may write this diary and holds the illness
    /// diary: nobody else has any. The page says that taking one over lets
    /// everybody who reads the migraine diary see it.
    pub fn migraine_medicine_ideas(&self, person: String) -> Result<Vec<MedicineIdea>, CoreError> {
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, true)?;
            let Ok(illness) = find_vault(session, stored, &person, HealthArea::Illness) else {
                return Ok(Vec::new());
            };
            let known: Vec<String> = diary
                .medicines()
                .iter()
                .map(|m| m.name.to_lowercase())
                .collect();
            let held = self.records_in(session, &illness.id)?;
            let mut ideas: Vec<MedicineIdea> = Vec::new();
            for entry in of_kind(&held, "medication") {
                let f = Fields(entry);
                let name = f.str("name");
                let scheduled = f
                    .list("times")
                    .iter()
                    .any(|time| time.parse::<lafamilia_model::Time>().is_ok());
                if name.is_empty()
                    || scheduled
                    || known.contains(&name.to_lowercase())
                    || ideas
                        .iter()
                        .any(|i| i.name.to_lowercase() == name.to_lowercase())
                {
                    continue;
                }
                ideas.push(MedicineIdea {
                    name: name.to_owned(),
                    dose: f.str("dose").to_owned(),
                });
            }
            ideas.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(ideas)
        })
    }

    /// The number of each day in the cycle, from the cycle diary, for the
    /// days `from..=to` (at most 400): "cycle day 27". Only for somebody who
    /// holds the cycle diary itself, not the forecast; for everybody else it
    /// is `None`, also while that diary is turned off. Nothing is written
    /// and no forecast, window or label is made.
    pub fn migraine_cycle_days(
        &self,
        person: String,
        from: String,
        to: String,
    ) -> Result<Option<Vec<CycleDayNumber>>, CoreError> {
        let (from, to) = range(&from, &to)?;
        self.unlocked(|session, stored| {
            Ok(self
                .cycle_numbers_in(session, stored, &person, from, to)?
                .map(|numbers| {
                    numbers
                        .into_iter()
                        .map(|(day, number)| CycleDayNumber {
                            day: day.to_string(),
                            number,
                        })
                        .collect()
                }))
        })
    }

    /// What the printed summary is made of, for `from..=to` (at most 400
    /// days), as of `now_ms` in the viewer's `zone`. The same for whoever
    /// reads the diary. `notes` adds what was written in the notes. `cycle`
    /// adds the cycle day of each attack, and only does so for somebody who
    /// holds the cycle diary. Refused while the diary is off.
    #[allow(clippy::too_many_arguments)]
    pub fn migraine_report(
        &self,
        person: String,
        from: String,
        to: String,
        now_ms: i64,
        zone: String,
        notes: bool,
        cycle: bool,
    ) -> Result<MigraineReport, CoreError> {
        let range = range(&from, &to)?;
        let now = moment(now_ms, "now")?;
        let zone = zone_of(&zone)?.to_owned();
        self.unlocked(|session, stored| {
            let diary = self.diary_for(session, stored, &person, false)?;
            if !diary.enabled() {
                return Err(off());
            }
            let numbers = if cycle {
                self.cycle_numbers_in(session, stored, &person, range.0, range.1)?
            } else {
                None
            };
            report_of(&diary, numbers.as_ref(), range, now, &zone, notes)
        })
    }
}

impl Core {
    /// The cycle numbers of days for a person whose cycle vault this session
    /// holds, else `None`.
    fn cycle_numbers_in(
        &self,
        session: &mut Session,
        stored: &Stored,
        person: &str,
        from: Day,
        to: Day,
    ) -> Result<Option<BTreeMap<Day, u32>>, CoreError> {
        let handle = match find_vault(session, stored, person, HealthArea::Cycle) {
            Ok(handle) => handle,
            Err(CoreError::Health {
                problem: HealthProblem::NotAllowed,
            }) => return Ok(None),
            Err(other) => return Err(other),
        };
        let entries = self.records_in(session, &handle.id)?;
        Ok(super::cycle::cycle_numbers(&entries, from, to))
    }
}
