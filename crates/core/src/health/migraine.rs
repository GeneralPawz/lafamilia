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

use lafamilia_model::migraine as mm;
use serde_json::{Value, json};

use super::fields::{
    Fields, Held, MAX_NOTE, invalid, moment, no_such, of_kind, one_of, pairs, short,
};
use super::vault::find_vault;
use super::{HealthArea, HealthProblem, Session, Stored, VaultEntry, problem, trust};
use crate::calendar::zone_of;
use crate::family::now_millis;
use crate::{Core, CoreError};

const SETTINGS: &str = "migraine_settings";
const ATTACK: &str = "migraine_attack";
const MEDICINE: &str = "migraine_medicine";
const DOSE: &str = "migraine_dose";

const MINUTE_MS: i64 = 60_000;
/// How far ahead of the clock a time may be: a phone's clock is not exact.
const AHEAD_MS: i64 = 5 * MINUTE_MS;
/// A resumed attack must have ended less than this long ago.
const RESUME_MS: i64 = 24 * 60 * MINUTE_MS;
/// The same medicine by the same person within this is one tap.
const TWICE_MS: i64 = 2 * MINUTE_MS;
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
words!(kind_word, kind_of, mm::Kind { Migraine => "migraine", Headache => "headache" });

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
    pub note: String,
    /// By time.
    pub doses: Vec<MigraineDoseInfo>,
}

/// What a draft says of an attack; `None` is not touched.
///
/// Said answers cannot be taken back to "not said": a draft that tries is
/// refused. `end` of `Some(0)` says that it is not over.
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
    /// Some diary of the person, or of a child they look after, is on.
    pub enabled: bool,
    /// Notifications name nothing of health (the phone's setting).
    pub discreet: bool,
    /// The phone is locked and asks for the screen lock before it shows
    /// health: no medicine has a name in this answer, and the dose button
    /// says only that a medicine was taken. The core decides, not the app.
    pub names_hidden: bool,
    pub running: Vec<RunningAttack>,
    /// The first moment after now at which something about a running
    /// attack changes by itself, so that the screen is drawn again.
    pub next_change_ms: Option<i64>,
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
    attack.kind = kind_of(f.str("type"));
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
        note: info.note.clone(),
        doses: info.doses.iter().map(|d| dose_info(d, hide)).collect(),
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
        return Err(invalid(format!("{what} is not in the future")));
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
        ("type", json!(kind_word(attack.kind))),
    ]);
    let said = [
        ("pain", pain_word(attack.pain)),
        ("side", side_word(attack.side)),
        ("aura", said_word(attack.aura)),
        ("nausea", said_word(attack.nausea)),
        ("light", said_word(attack.light)),
        ("sound", said_word(attack.sound)),
    ];
    for (name, word) in said {
        if !word.is_empty() {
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
        "type" => value.as_str() == Some("migraine"),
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
        attack.kind = if headache {
            mm::Kind::Headache
        } else {
            mm::Kind::Migraine
        };
    }
    let said = |taken_back: bool| {
        if taken_back {
            Err(invalid("an answer that was given cannot be taken back"))
        } else {
            Ok(())
        }
    };
    if let Some(pain) = draft.pain {
        said(pain == Pain::NotSaid)?;
        attack.pain = pain.into();
    }
    if let Some(side) = draft.side {
        said(side == Side::NotSaid)?;
        attack.side = side.into();
    }
    for (new, old) in [
        (draft.aura, &mut attack.aura),
        (draft.nausea, &mut attack.nausea),
        (draft.light, &mut attack.light),
        (draft.sound, &mut attack.sound),
    ] {
        if let Some(answer) = new {
            said(answer == Said::NotSaid)?;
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

/// A sign that the attack is still on, for one that has no end.
fn sign(attack: &mut mm::Attack, at: i64) {
    if attack.end.is_none() {
        attack.sign = attack.sign.max(at);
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
            entries,
        })
    }

    /// The diary of a person, which must be on when it is written.
    fn diary_of(
        &self,
        session: &mut Session,
        stored: &Stored,
        person: &str,
        writable: bool,
    ) -> Result<Diary, CoreError> {
        let handle = find_vault(session, stored, person, HealthArea::Migraine)?;
        let diary = self.diary(session, stored, &handle.id, writable)?;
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
        let held = diary
            .entries
            .iter()
            .find(|entry| entry.id == *kept)
            .ok_or_else(|| no_such("attack"))?;
        let before = attack_of(held).map_or(0, |a| a.last_sign());
        let mut fields: Vec<(String, Value)> = attack_pairs(next)
            .into_iter()
            .filter(|(name, value)| match held.fields.get(name) {
                Some(have) => have != value,
                // The last sign of a record that has none is its start.
                None if name == "sign" => next.sign != before,
                None => !is_default(name, value),
            })
            .collect();
        // Above every record it replaces, so that this one's fields win if a
        // replaced record comes back from a phone that was offline.
        let saved = clock().max(found.attack.saved.saturating_add(1));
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
    ) -> Result<String, CoreError> {
        let mut fields = attack_pairs(attack);
        fields.retain(|(name, value)| !is_default(name, value));
        fields.push(("saved".to_owned(), json!(clock())));
        self.put_in(session, stored, &diary.held(), ATTACK, "", fields)
    }
}

/// The attack with `id`, or one that replaced it, among the joined records.
fn found_in(diary: &Diary, id: &str, now: i64) -> Result<Found, CoreError> {
    let all = mm::join(&diary.records());
    let infos = diary.attacks(now);
    let index = all
        .iter()
        .position(|a| a.id == id)
        .or_else(|| all.iter().position(|a| a.joined.iter().any(|j| j == id)))
        .ok_or_else(|| no_such("attack"))?;
    let attack = all[index].clone();
    let info = infos
        .into_iter()
        .find(|info| info.id == attack.id)
        .ok_or_else(|| no_such("attack"))?;
    // The records of the vault that make it. What it lists as joined may
    // hold an id that is an attack of its own now, which is not touched.
    let members = of_kind(&diary.entries, ATTACK)
        .map(|entry| entry.id.clone())
        .filter(|record| {
            *record == attack.id
                || (attack.joined.contains(record) && !all.iter().any(|a| a.id == *record))
        })
        .collect();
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
        let hide = prefs.ask_to_unlock && self.live().session.is_none();
        let (enabled, running, infos) = self.with_keys(|session, stored| {
            let mine: Vec<String> = stored
                .kept
                .iter()
                .filter(|kept| kept.trusted && trust::accepted_by_self(&stored.pins, &kept.vault))
                .map(|kept| kept.vault.id.clone())
                .collect();
            let (mut enabled, mut running, mut infos) = (false, Vec::new(), Vec::new());
            for vault in mine {
                let Ok(opened) = session.opened(&vault) else {
                    continue;
                };
                if opened.area != HealthArea::Migraine || !opened.can_write {
                    continue;
                }
                let Ok(diary) = self.diary(session, stored, &vault, true) else {
                    continue;
                };
                if !diary.enabled() {
                    continue;
                }
                enabled = true;
                let offered: Vec<MigraineMedicineInfo> = if hide {
                    Vec::new()
                } else {
                    diary.offered().iter().map(medicine_info).collect()
                };
                for info in diary.attacks(now) {
                    if !matches!(info.state, mm::State::Running | mm::State::Unsure) {
                        continue;
                    }
                    running.push(RunningAttack {
                        key: key_of(&vault, &info.id),
                        person: diary.person.clone(),
                        attack: attack_info(&info, hide),
                        medicines: offered.clone(),
                        asks_effect: info.doses.iter().any(|d| mm::effect_due(d, now)),
                        end_needs_time: mm::end_needs_time(&info, now),
                        long: mm::is_long(&info, now),
                        can_cancel: mm::can_cancel(&info, now),
                    });
                    infos.push(info);
                }
            }
            Ok((enabled, running, infos))
        })?;
        Ok(MigraineNow {
            enabled,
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
            let open = diary
                .attacks(now)
                .into_iter()
                .rev()
                .find(|a| matches!(a.state, mm::State::Running | mm::State::Unsure));
            if let Some(open) = open {
                if !new_one {
                    return Ok(key_of(&diary.vault, &open.id));
                }
                if at <= open.sign {
                    return Err(invalid(
                        "a new attack begins after the last sign of the one that was open",
                    ));
                }
                let found = found_in(&diary, &open.id, now)?;
                let mut next = found.attack.clone();
                next.end_unknown = true;
                self.write_attack(session, stored, &diary, &found, &next)?;
            }
            let id =
                self.create_attack(session, stored, &diary, &mm::Attack::new("", at, &zone))?;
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
            sign(&mut next, now);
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
            sign(&mut next, now);
            let twice = diary
                .doses()
                .into_iter()
                .find(|d| d.medicine == medicine && d.by == me && (d.at - at).abs() <= TWICE_MS);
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
    /// 24 hours after each. Works while locked. When none waits, because
    /// another phone answered, nothing is written.
    pub fn migraine_effect(
        &self,
        key: String,
        effect: Effect,
        now_ms: i64,
    ) -> Result<(), CoreError> {
        let now = not_ahead(now_ms, clock(), "now")?;
        if effect == Effect::NotSaid {
            return Err(invalid("an answer says something"));
        }
        self.with_keys(|session, stored| {
            let (diary, found) = self.attack_in(session, stored, &key, now)?;
            let due: Vec<&mm::Dose> = found
                .info
                .doses
                .iter()
                .filter(|d| mm::effect_due(d, now))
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
            sign(&mut next, now);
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
            sign(&mut next, now);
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
            sign(&mut next, now);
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
            for id in &found.members {
                self.delete_in(session, stored, &diary.held(), ATTACK, id)?;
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
