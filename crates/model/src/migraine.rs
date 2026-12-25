//! What a migraine diary says: which records are one attack, how long it
//! lasted, which days it covers and which medicine belongs to it.
//!
//! The diary is written on several phones, also while they are locked and
//! offline, so two phones can make two records of one attack. [`join`]
//! puts them back together by time alone, with no stored link. Everything
//! else is counting, and says what was noted, nothing about causes: a
//! figure that a doctor reads must not change with who looks or when.
//!
//! All times are UTC milliseconds. Every attack and dose carries the zone it
//! was noted in, and its days are computed in that zone, so the person, a
//! reader and the paper show the same day. "Now" is always a parameter.
//!
//! The crate does not know vaults or JSON. The core builds [`Attack`] and
//! [`Dose`] from its records, left out when they are not [`Attack::valid`]
//! or [`Dose::valid`]; every function here also leaves such records out.
//! Nothing here is advice or a diagnosis.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Day, known_zone, local_day};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;

/// How long after its last sign an attack without an end still counts as
/// running, and how long a record without an end still joins it.
pub const RUNNING_MS: i64 = 12 * HOUR;
/// How long after its last sign an attack without an end is still asked
/// about ("is it still on?"). After that it is unended.
pub const UNSURE_MS: i64 = 72 * HOUR;
/// A dose belongs to an attack that begins at most this long after it.
pub const DOSE_LEAD_MS: i64 = HOUR;
/// How soon after a dose its effect is asked: from this on ...
pub const EFFECT_FROM_MS: i64 = 2 * HOUR;
/// ... until this long after it.
pub const EFFECT_UNTIL_MS: i64 = 24 * HOUR;
/// A dose stands alone if no other dose lies this close to it, or closer.
pub const ALONE_MS: i64 = 2 * HOUR;
/// Without a sign for this long, the end of an attack needs a time.
pub const END_NEEDS_TIME_MS: i64 = 4 * HOUR;
/// An attack that began longer ago than this is long (a note is shown).
pub const LONG_MS: i64 = 72 * HOUR;
/// An attack that began less than this ago can still be cancelled.
pub const CANCEL_MS: i64 = 10 * MINUTE;
/// How many finished attacks it takes before a usual length is told.
pub const MEDIAN_FROM: usize = 3;
/// How many days back "the last days" reaches, today included.
pub const LAST_DAYS: i64 = 30;
/// From this many painkiller days in a month or in the last days, the
/// text about frequent use is shown.
pub const PAINKILLER_NOTE_DAYS: u32 = 10;
/// From this many headache days in a month, the text to take the summary
/// to the practice is shown.
pub const HEADACHE_NOTE_DAYS: u32 = 15;

/// The ticks on an attack, in a fixed order. There is no "period" among
/// them on purpose: a tick is visible to everybody who reads this diary,
/// and a cycle day is only shown to whoever holds the cycle diary.
pub const TRIGGERS: [&str; 6] = ["sleep", "stress", "food", "weather", "alcohol", "other"];

/// Migraine, unless marked as another headache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Migraine,
    Headache,
}

/// How strong the pain was, as the International Headache Society's trial
/// guideline words it. There is no conversion to 0 to 10.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pain {
    #[default]
    NotSaid,
    None,
    Mild,
    Moderate,
    Severe,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    #[default]
    NotSaid,
    Left,
    Right,
    Both,
}

/// An answer that may be missing: "not said" is not "no".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Said {
    #[default]
    NotSaid,
    Yes,
    No,
}

/// How a dose worked, asked two hours after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Effect {
    #[default]
    NotSaid,
    /// The pain was gone.
    Free,
    Better,
    /// Not better.
    None,
}

/// Where an attack stands. Nothing is ended by the app: `Unended` means
/// nobody said when it was over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No end, and a sign within the last [`RUNNING_MS`].
    Running,
    /// No end, the last sign is older than [`RUNNING_MS`] and at most
    /// [`UNSURE_MS`]: the screen asks whether it is still on.
    Unsure,
    /// No end, and either older than that, or a later attack exists, or the
    /// person said they do not know the end.
    Unended,
    /// The end is said.
    Over,
}

/// One record of an attack, as the core reads it. Two phones may make two
/// records of one attack; [`join`] merges them.
///
/// A field that is [`Pain::NotSaid`] and the like, or `None`, is absent: it
/// takes no part when records are merged. Each field that is said has the
/// moment it was said in `said`; the latest answer wins, whichever record
/// holds it or was written last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attack {
    /// The record's id. The smallest id of the records joined is kept.
    pub id: String,
    /// Ids of records this one replaced when it was tidied up.
    pub joined: Vec<String>,
    /// When the record was last written; the later write wins a field.
    pub saved: i64,
    pub start: i64,
    /// When it was over, if somebody said.
    pub end: Option<i64>,
    /// Somebody said that the end is not known: it is not asked again.
    pub end_unknown: bool,
    /// The last moment an attack function was used on it; 0 for none.
    pub sign: i64,
    /// The IANA zone the attack was noted in.
    pub zone: String,
    /// When each of the fields in [`SAID`] was said; one that has no entry
    /// was said when the record was `saved`. Tidying up copies the stamps
    /// unchanged, so an old answer does not become a new one by being
    /// written again.
    pub said: BTreeMap<String, i64>,
    /// `None`: nobody said, which is not the same as a migraine.
    pub kind: Option<Kind>,
    pub pain: Pain,
    pub side: Side,
    pub aura: Said,
    pub nausea: Said,
    pub light: Said,
    pub sound: Said,
    /// Ids from [`TRIGGERS`]; `None` is not said, an empty list is none.
    pub triggers: Option<Vec<String>>,
    pub note: Option<String>,
}

impl Attack {
    /// A record with an id, a start and a zone, and nothing else said.
    pub fn new(id: &str, start: i64, zone: &str) -> Self {
        Self {
            id: id.to_owned(),
            joined: Vec::new(),
            saved: 0,
            start,
            end: None,
            end_unknown: false,
            sign: 0,
            zone: zone.to_owned(),
            said: BTreeMap::new(),
            kind: None,
            pain: Pain::NotSaid,
            side: Side::NotSaid,
            aura: Said::NotSaid,
            nausea: Said::NotSaid,
            light: Said::NotSaid,
            sound: Said::NotSaid,
            triggers: None,
            note: None,
        }
    }

    /// Whether the record can be counted: a start after 1970, an end after
    /// the start, and a zone this build knows. The core leaves out the rest.
    pub fn valid(&self) -> bool {
        self.start > 0 && self.end.is_none_or(|end| end > self.start) && known_zone(&self.zone)
    }

    /// The latest moment known to belong to the attack: the later of the
    /// start and the last sign.
    pub fn last_sign(&self) -> i64 {
        self.start.max(self.sign)
    }

    /// When the field was said: its stamp, else when the record was saved.
    pub fn said_at(&self, field: &str) -> i64 {
        self.said.get(field).copied().unwrap_or(self.saved)
    }

    /// Stamps `at` on every field that differs from `before` and keeps the
    /// stamps of the others (this attack is `before` with a change), so that
    /// only an answer that was changed counts as given now.
    pub fn stamp_changes(&mut self, before: &Attack, at: i64) {
        let changed = [
            ("zone", self.zone != before.zone),
            ("end", self.end != before.end),
            ("end_unknown", self.end_unknown != before.end_unknown),
            ("type", self.kind != before.kind),
            ("pain", self.pain != before.pain),
            ("side", self.side != before.side),
            ("aura", self.aura != before.aura),
            ("nausea", self.nausea != before.nausea),
            ("light", self.light != before.light),
            ("sound", self.sound != before.sound),
            ("triggers", self.triggers != before.triggers),
            ("note", self.note != before.note),
        ];
        for (field, changed) in changed {
            if changed {
                self.said.insert(field.to_owned(), at);
            }
        }
    }
}

/// The fields whose answers are decided one by one by when they were said.
pub const SAID: [&str; 12] = [
    "zone",
    "end",
    "end_unknown",
    "type",
    "pain",
    "side",
    "aura",
    "nausea",
    "light",
    "sound",
    "triggers",
    "note",
];

/// One dose of a medicine, as the core reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dose {
    pub id: String,
    /// The medicine's id, or empty if it was noted without one.
    pub medicine: String,
    pub name: String,
    pub dose: String,
    /// Whether it counts towards the painkiller days. The core takes this
    /// from the medicine when there is one, so a later change applies to old
    /// doses too.
    pub counts: bool,
    pub at: i64,
    /// The IANA zone the dose was noted in.
    pub zone: String,
    /// The person who noted it.
    pub by: String,
    pub effect: Effect,
}

impl Dose {
    /// Whether the dose can be counted: a time after 1970 and a known zone.
    pub fn valid(&self) -> bool {
        self.at > 0 && known_zone(&self.zone)
    }

    /// The key doses of one medicine are counted under: its id, or the name
    /// when it was noted without one.
    fn key(&self) -> &str {
        if self.medicine.is_empty() {
            &self.name
        } else {
            &self.medicine
        }
    }
}

/// An attack as the screens show it: the joined records, their state and
/// days, and the doses that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttackInfo {
    pub id: String,
    pub joined: Vec<String>,
    pub start: i64,
    pub end: Option<i64>,
    pub end_unknown: bool,
    /// The last moment known to belong to it, see [`Attack::last_sign`].
    pub sign: i64,
    pub zone: String,
    pub state: State,
    /// The day it began, in its zone.
    pub first_day: Day,
    /// The last day it covers: see [`days`].
    pub last_day: Day,
    /// Elapsed minutes from start to end, once the end is said.
    pub minutes: Option<u32>,
    /// Marked as another headache, not as migraine.
    pub headache_only: bool,
    pub pain: Pain,
    pub side: Side,
    pub aura: Said,
    pub nausea: Said,
    pub light: Said,
    pub sound: Said,
    pub triggers: Vec<String>,
    pub note: String,
    /// By time of the dose, then id.
    pub doses: Vec<Dose>,
}

/// A calendar month.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Month {
    pub year: i32,
    pub month: u8,
}

impl Month {
    pub fn of(day: Day) -> Self {
        Self {
            year: day.year(),
            month: day.month(),
        }
    }

    /// The first day, or `None` for no such month.
    pub fn first(self) -> Option<Day> {
        Day::new(self.year, self.month, 1).ok()
    }

    /// The month after, or `None` past the calendar's end.
    pub fn next(self) -> Option<Self> {
        if self.month >= 12 {
            Some(Self {
                year: self.year.checked_add(1)?,
                month: 1,
            })
            .filter(|m| m.first().is_some())
        } else {
            Some(Self {
                year: self.year,
                month: self.month + 1,
            })
        }
    }

    /// The last day, or `None` for no such month.
    pub fn last(self) -> Option<Day> {
        self.next()
            .and_then(Month::first)
            .and_then(|d| d.plus_days(-1))
            .or_else(|| Day::new(self.year, self.month, 31).ok())
    }
}

/// What the records of one cluster say together, see [`join`].
fn merge(cluster: &[&Attack]) -> Attack {
    // The answer that was said last wins a field; at the same moment, the
    // smaller id does, so that the order the records arrive in never matters.
    // Not the record that was written last: a phone that only said "nausea"
    // writes the whole record again, and must not make its older answers
    // newer than what another phone said in between.
    let latest = |field: &str, says: &dyn Fn(&Attack) -> bool| {
        cluster.iter().copied().filter(|a| says(a)).min_by(|a, b| {
            b.said_at(field)
                .cmp(&a.said_at(field))
                .then_with(|| a.id.cmp(&b.id))
        })
    };

    let kept = cluster
        .iter()
        .map(|a| &a.id)
        .min()
        .cloned()
        .unwrap_or_default();
    let mut joined: BTreeSet<String> = BTreeSet::new();
    for a in cluster {
        joined.insert(a.id.clone());
        joined.extend(a.joined.iter().cloned());
    }
    joined.remove(&kept);

    let sign = cluster.iter().map(|a| a.last_sign()).max().unwrap_or(0);
    let said_end = latest("end", &|a| a.end.is_some());
    // A record without an end that was used after the end somebody said
    // means the attack came back or was never over.
    let end = said_end.and_then(|a| a.end).filter(|end| {
        !cluster
            .iter()
            .any(|a| a.end.is_none() && a.last_sign() > *end)
    });
    let mut merged = Attack::new(
        &kept,
        cluster.iter().map(|a| a.start).min().unwrap_or(0),
        latest("zone", &|_| true).map_or("", |a| a.zone.as_str()),
    );
    merged.joined = joined.into_iter().collect();
    merged.saved = cluster.iter().map(|a| a.saved).max().unwrap_or(0);
    merged.end = end;
    // Not knowing the end holds only while nothing was used after somebody
    // said so: a later sign, from any record, is a sign that the attack went
    // on, or that a later one began.
    let marked = cluster
        .iter()
        .filter(|a| a.end_unknown)
        .map(|a| a.said_at("end_unknown"))
        .max();
    merged.end_unknown = end.is_none() && marked.is_some_and(|at| sign <= at);
    if merged.end_unknown {
        merged
            .said
            .insert("end_unknown".to_owned(), marked.unwrap_or(0));
    }
    merged.sign = sign;
    let mut stamp = |field: &str, from: Option<&Attack>| {
        if let Some(a) = from {
            merged.said.insert(field.to_owned(), a.said_at(field));
        }
    };
    // An answer that was taken back is "not said", with the moment it was
    // taken back: that stamp is what makes it win over an older answer of
    // another record, which a field that was never said has none of.
    let says_kind = latest("type", &|a| a.kind.is_some());
    let says_pain = latest("pain", &|a| {
        a.pain != Pain::NotSaid || a.said.contains_key("pain")
    });
    let says_side = latest("side", &|a| {
        a.side != Side::NotSaid || a.said.contains_key("side")
    });
    let says_aura = latest("aura", &|a| {
        a.aura != Said::NotSaid || a.said.contains_key("aura")
    });
    let says_nausea = latest("nausea", &|a| {
        a.nausea != Said::NotSaid || a.said.contains_key("nausea")
    });
    let says_light = latest("light", &|a| {
        a.light != Said::NotSaid || a.said.contains_key("light")
    });
    let says_sound = latest("sound", &|a| {
        a.sound != Said::NotSaid || a.said.contains_key("sound")
    });
    let says_triggers = latest("triggers", &|a| a.triggers.is_some());
    let says_note = latest("note", &|a| a.note.is_some());
    // Every record has a zone; it needs a stamp only where they differ.
    if cluster.iter().any(|a| a.zone != merged.zone) {
        stamp("zone", latest("zone", &|_| true));
    }
    stamp("end", said_end.filter(|_| end.is_some()));
    stamp("type", says_kind);
    stamp("pain", says_pain);
    stamp("side", says_side);
    stamp("aura", says_aura);
    stamp("nausea", says_nausea);
    stamp("light", says_light);
    stamp("sound", says_sound);
    stamp("triggers", says_triggers);
    stamp("note", says_note);
    merged.kind = says_kind.and_then(|a| a.kind);
    merged.pain = says_pain.map_or(Pain::NotSaid, |a| a.pain);
    merged.side = says_side.map_or(Side::NotSaid, |a| a.side);
    merged.aura = says_aura.map_or(Said::NotSaid, |a| a.aura);
    merged.nausea = says_nausea.map_or(Said::NotSaid, |a| a.nausea);
    merged.light = says_light.map_or(Said::NotSaid, |a| a.light);
    merged.sound = says_sound.map_or(Said::NotSaid, |a| a.sound);
    merged.triggers = says_triggers.and_then(|a| a.triggers.clone());
    merged.note = says_note.and_then(|a| a.note.clone());
    merged
}

/// Whether a record that starts at `start` is part of the attack `merged`
/// says: it starts before the attack's end or, while no end is said,
/// within [`RUNNING_MS`] after its last sign. This is the time in which one
/// phone would have returned the same attack without asking. The kind plays
/// no part. An attack whose end somebody said they do not know takes no
/// record that starts after its last sign: it was left open on purpose.
fn takes(merged: &Attack, start: i64) -> bool {
    match merged.end {
        Some(end) => start < end,
        None if merged.end_unknown => start <= merged.last_sign(),
        None => start <= merged.last_sign().saturating_add(RUNNING_MS),
    }
}

/// The records of attacks put together, the oldest first.
///
/// Records that are not [`Attack::valid`] are left out. The result does not
/// depend on the order of the input, no two attacks in it overlap (see
/// `takes`), and joining its result again changes nothing.
///
/// Fields: the start is the earliest; the end is the one of the latest write
/// that says one, unless a record without an end was used after it, then
/// there is none; the last sign is the latest; every other field is the
/// value that was said last, field by field (see [`Attack::said`]), and the
/// kind is left out unless somebody said it. The id is the smallest id, and
/// `joined` lists every other id, including those the records had joined
/// before.
pub fn join(records: &[Attack]) -> Vec<Attack> {
    clusters(records).into_iter().map(|(a, _)| a).collect()
}

/// The same as [`join`], and for each attack the ids of the records it was
/// made of now: what a change or a deletion must touch. What an attack lists
/// as `joined` may hold the id of a record that came back and lies in
/// another attack now.
pub fn clusters(records: &[Attack]) -> Vec<(Attack, Vec<String>)> {
    let mut valid: Vec<&Attack> = records.iter().filter(|a| a.valid()).collect();
    valid.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.id.cmp(&b.id)));
    let mut clusters: Vec<Vec<&Attack>> = Vec::new();
    let mut state: Option<Attack> = None;
    for record in valid {
        match (&state, clusters.last_mut()) {
            (Some(merged), Some(cluster)) if takes(merged, record.start) => {
                cluster.push(record);
            }
            _ => clusters.push(vec![record]),
        }
        state = clusters.last().map(|c| merge(c));
    }
    clusters
        .iter()
        .map(|c| {
            let mut ids: Vec<String> = c.iter().map(|a| a.id.clone()).collect();
            ids.sort();
            (merge(c), ids)
        })
        .collect()
}

/// Where an attack stands now. `later` says that a later attack exists:
/// it makes an earlier open one unended. Only the attack functions move the
/// last sign, so this is never changed by editing an old attack.
pub fn state(attack: &Attack, later: bool, now: i64) -> State {
    if attack.end.is_some() {
        State::Over
    } else if later || attack.end_unknown {
        State::Unended
    } else {
        let age = now.saturating_sub(attack.last_sign());
        if age <= RUNNING_MS {
            State::Running
        } else if age <= UNSURE_MS {
            State::Unsure
        } else {
            State::Unended
        }
    }
}

/// The time an attack covers for the doses that belong to it: from its
/// start to its end (not including it), or while no end is said to
/// [`RUNNING_MS`] after its last sign (including it).
fn holds(attack: &Attack, at: i64) -> bool {
    match attack.end {
        Some(end) => attack.start <= at && at < end,
        None => attack.start <= at && at <= attack.last_sign().saturating_add(RUNNING_MS),
    }
}

/// The id of the attack a dose belongs to, from joined attacks: the one
/// whose span contains the dose (the later one if two do), else the one that
/// begins within [`DOSE_LEAD_MS`] after it (the nearest), else none. By time,
/// not by a stored link, so that a dose taken before the attack was noted, or
/// on a phone that did not know of it, still finds it.
pub fn owner<'a>(attacks: &'a [Attack], dose: &Dose) -> Option<&'a str> {
    attacks
        .iter()
        .filter(|a| holds(a, dose.at))
        .max_by_key(|a| a.start)
        .or_else(|| {
            attacks
                .iter()
                .filter(|a| a.start > dose.at && a.start - dose.at <= DOSE_LEAD_MS)
                .min_by_key(|a| a.start)
        })
        .map(|a| a.id.as_str())
}

/// The first and last day an attack covers, in its zone. The first is the
/// day it began. The last is the day of its end, except that an end at
/// exactly 00:00 belongs to the day before; with no end it is the day of the
/// last sign, so a figure never shrinks. `None` for a zone this build does
/// not know.
pub fn days(attack: &Attack) -> Option<(Day, Day)> {
    let first = local_day(attack.start, &attack.zone)?;
    let last = match attack.end {
        Some(end) => local_day(end.checked_sub(1)?, &attack.zone)?,
        None => local_day(attack.last_sign(), &attack.zone)?,
    };
    Some((first, last.max(first)))
}

/// Elapsed minutes between two moments: a night with the clock change is
/// what the clock on the wall of the room did not show. `None` unless the
/// end is after the start.
pub fn minutes(start: i64, end: i64) -> Option<u32> {
    (end > start).then(|| u32::try_from((end - start) / MINUTE).unwrap_or(u32::MAX))
}

/// The joined attacks with their state, days and doses, the oldest first.
/// Doses that are not [`Dose::valid`] are left out.
pub fn attacks(records: &[Attack], doses: &[Dose], now: i64) -> Vec<AttackInfo> {
    let joined = join(records);
    let mut doses: Vec<&Dose> = doses.iter().filter(|d| d.valid()).collect();
    doses.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    joined
        .iter()
        .enumerate()
        .filter_map(|(n, a)| {
            let (first_day, last_day) = days(a)?;
            Some(AttackInfo {
                id: a.id.clone(),
                joined: a.joined.clone(),
                start: a.start,
                end: a.end,
                end_unknown: a.end_unknown,
                sign: a.last_sign(),
                zone: a.zone.clone(),
                state: state(a, n + 1 < joined.len(), now),
                first_day,
                last_day,
                minutes: a.end.and_then(|end| minutes(a.start, end)),
                headache_only: a.kind == Some(Kind::Headache),
                pain: a.pain,
                side: a.side,
                aura: a.aura,
                nausea: a.nausea,
                light: a.light,
                sound: a.sound,
                triggers: a.triggers.clone().unwrap_or_default(),
                note: a.note.clone().unwrap_or_default(),
                doses: doses
                    .iter()
                    .filter(|d| owner(&joined, d) == Some(a.id.as_str()))
                    .map(|d| (*d).clone())
                    .collect(),
            })
        })
        .collect()
}

/// Whether the effect of a dose is to be asked at `now`: not answered yet,
/// from [`EFFECT_FROM_MS`] to [`EFFECT_UNTIL_MS`] after it.
pub fn effect_due(dose: &Dose, now: i64) -> bool {
    let age = now.saturating_sub(dose.at);
    dose.effect == Effect::NotSaid && (EFFECT_FROM_MS..=EFFECT_UNTIL_MS).contains(&age)
}

/// Whether a dose has an answer to the question of its effect that can still
/// be taken back: asked within the same time as [`effect_due`].
pub fn effect_given(dose: &Dose, now: i64) -> bool {
    let age = now.saturating_sub(dose.at);
    dose.effect != Effect::NotSaid && (EFFECT_FROM_MS..=EFFECT_UNTIL_MS).contains(&age)
}

/// Whether the end of a running attack needs a time: no sign for
/// [`END_NEEDS_TIME_MS`], so "now" would be a wrong end.
pub fn end_needs_time(attack: &AttackInfo, now: i64) -> bool {
    now.saturating_sub(attack.sign) >= END_NEEDS_TIME_MS
}

/// Whether an attack began more than [`LONG_MS`] before `now`.
pub fn is_long(attack: &AttackInfo, now: i64) -> bool {
    now.saturating_sub(attack.start) > LONG_MS
}

/// Whether an attack began less than [`CANCEL_MS`] before `now`, so that a
/// tap by mistake can be taken back. One that begins ahead of the clock, as
/// after a clock that ran fast, can always be: nothing else takes it back.
pub fn can_cancel(attack: &AttackInfo, now: i64) -> bool {
    now.saturating_sub(attack.start) < CANCEL_MS
}

/// The first moment after `now` at which something about a running or unsure
/// attack changes by itself: the end of its cancel time, the time its end
/// needs a time, its state, being long, or a dose's effect becoming due or
/// no longer due. `None` when nothing will. The phone sets one alarm for
/// it, so that a screen drawn from the old state is drawn again.
pub fn next_change(attacks: &[AttackInfo], now: i64) -> Option<i64> {
    let mut at: Vec<i64> = Vec::new();
    for a in attacks {
        if !matches!(a.state, State::Running | State::Unsure) {
            continue;
        }
        at.extend([
            a.start.saturating_add(CANCEL_MS),
            a.start.saturating_add(LONG_MS + 1),
            a.sign.saturating_add(END_NEEDS_TIME_MS),
            a.sign.saturating_add(RUNNING_MS + 1),
            a.sign.saturating_add(UNSURE_MS + 1),
        ]);
        for d in &a.doses {
            if d.effect == Effect::NotSaid {
                at.extend([
                    d.at.saturating_add(EFFECT_FROM_MS),
                    d.at.saturating_add(EFFECT_UNTIL_MS + 1),
                ]);
            }
        }
    }
    at.into_iter().filter(|t| *t > now).min()
}

/// Headache days and migraine days in a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DayCounts {
    /// Days on which any attack, of either kind, was on.
    pub headache: u32,
    /// Days on which an attack not marked as another headache was on.
    pub migraine: u32,
}

/// The days of `from` to `to`, both included, on which an attack was on,
/// each day counted once however many attacks cover it. An attack counts
/// on every day [`days`] gives, so one over midnight is two days.
pub fn day_counts(attacks: &[AttackInfo], from: Day, to: Day) -> DayCounts {
    let mut headache: BTreeSet<Day> = BTreeSet::new();
    let mut migraine: BTreeSet<Day> = BTreeSet::new();
    for a in attacks {
        let mut day = a.first_day.max(from);
        let last = a.last_day.min(to);
        while day <= last {
            headache.insert(day);
            if !a.headache_only {
                migraine.insert(day);
            }
            let Some(next) = day.plus_days(1) else { break };
            day = next;
        }
    }
    DayCounts {
        headache: u32::try_from(headache.len()).unwrap_or(u32::MAX),
        migraine: u32::try_from(migraine.len()).unwrap_or(u32::MAX),
    }
}

/// The days of `from` to `to`, both included, on which a dose that counts
/// was taken. A dose's day is the day in the zone it was noted in; days are
/// counted, not tablets.
pub fn painkiller_days(doses: &[Dose], from: Day, to: Day) -> u32 {
    let days: BTreeSet<Day> = doses
        .iter()
        .filter(|d| d.valid() && d.counts)
        .filter_map(|d| local_day(d.at, &d.zone))
        .filter(|day| (from..=to).contains(day))
        .collect();
    u32::try_from(days.len()).unwrap_or(u32::MAX)
}

/// The painkiller days of the [`LAST_DAYS`] days up to and including today,
/// with today in `zone` (the viewer's). `None` for a zone this build does
/// not know.
pub fn painkiller_days_lately(doses: &[Dose], now: i64, zone: &str) -> Option<u32> {
    let today = local_day(now, zone).filter(|_| known_zone(zone))?;
    let from = today.plus_days(1 - LAST_DAYS)?;
    Some(painkiller_days(doses, from, today))
}

/// Answers to how a dose worked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EffectCounts {
    /// How many doses stand alone (see [`effect_counts`]).
    pub alone: u32,
    /// Of those, how many were answered. Always shown with the answers: a
    /// share of the unanswered would be a guess.
    pub answered: u32,
    pub free: u32,
    pub better: u32,
    pub none: u32,
}

fn tally(counts: &mut EffectCounts, effect: Effect) {
    counts.alone += 1;
    match effect {
        Effect::NotSaid => return,
        Effect::Free => counts.free += 1,
        Effect::Better => counts.better += 1,
        Effect::None => counts.none += 1,
    }
    counts.answered += 1;
}

/// Whether no other dose lies [`ALONE_MS`] or less from the one at `index`
/// of `sorted` (by time). Two medicines an hour apart cannot both be said to
/// have helped.
fn stands_alone(sorted: &[&Dose], index: usize) -> bool {
    let at = sorted[index].at;
    sorted
        .iter()
        .enumerate()
        .all(|(n, d)| n == index || (d.at - at).abs() > ALONE_MS)
}

/// The doses that stand alone, by time: no other dose, of any medicine, lies
/// two hours or less from them.
fn alone(doses: &[Dose]) -> Vec<&Dose> {
    let mut sorted: Vec<&Dose> = doses.iter().filter(|d| d.valid()).collect();
    sorted.sort_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
    (0..sorted.len())
        .filter(|n| stands_alone(&sorted, *n))
        .map(|n| sorted[n])
        .collect()
}

/// How the doses that stand alone worked, of the doses on the days `from` to
/// `to`. Doses with another dose near them are left out of the count, since
/// the answer cannot tell which one helped; that is judged among all the
/// doses given, not only those in the range, so that a page and a paper over
/// the same days agree at the edge.
pub fn effect_counts(doses: &[Dose], from: Day, to: Day) -> EffectCounts {
    let mut counts = EffectCounts::default();
    for d in alone(doses)
        .into_iter()
        .filter(|d| local_day(d.at, &d.zone).is_some_and(|day| (from..=to).contains(&day)))
    {
        tally(&mut counts, d.effect);
    }
    counts
}

/// What one medicine adds up to in a range of days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MedicineFigures {
    /// The medicine's id, or the name of doses noted without one.
    pub key: String,
    /// The name of the latest dose.
    pub name: String,
    /// Days on which it was taken, counted or not.
    pub days: u32,
    pub doses: u32,
    /// Of the doses that stand alone, see [`effect_counts`].
    pub effects: EffectCounts,
}

/// Per medicine, the days taken, the doses and how they worked, for the doses
/// from `from` to `to`, both included. Whether a dose stands alone is judged
/// among all doses. The most days first, then by name and key.
pub fn per_medicine(doses: &[Dose], from: Day, to: Day) -> Vec<MedicineFigures> {
    let in_range =
        |d: &Dose| local_day(d.at, &d.zone).is_some_and(|day| (from..=to).contains(&day));
    let standing: BTreeSet<&str> = alone(doses).iter().map(|d| d.id.as_str()).collect();
    let mut by_key: BTreeMap<&str, Vec<&Dose>> = BTreeMap::new();
    for d in doses.iter().filter(|d| d.valid() && in_range(d)) {
        by_key.entry(d.key()).or_default().push(d);
    }
    let mut figures: Vec<MedicineFigures> = by_key
        .into_iter()
        .map(|(key, taken)| {
            let days: BTreeSet<Day> = taken
                .iter()
                .filter_map(|d| local_day(d.at, &d.zone))
                .collect();
            let mut effects = EffectCounts::default();
            for d in taken.iter().filter(|d| standing.contains(d.id.as_str())) {
                tally(&mut effects, d.effect);
            }
            let latest = taken
                .iter()
                .max_by(|a, b| a.at.cmp(&b.at).then_with(|| a.id.cmp(&b.id)));
            MedicineFigures {
                key: key.to_owned(),
                name: latest.map(|d| d.name.clone()).unwrap_or_default(),
                days: u32::try_from(days.len()).unwrap_or(u32::MAX),
                doses: u32::try_from(taken.len()).unwrap_or(u32::MAX),
                effects,
            }
        })
        .collect();
    figures.sort_by(|a, b| {
        b.days
            .cmp(&a.days)
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.key.cmp(&b.key))
    });
    figures
}

/// The usual length of an attack in minutes: the median of the attacks that
/// have an end, once there are [`MEDIAN_FROM`] of them. With an even number
/// it is the mean of the two in the middle, rounded down. Attacks without an
/// end say nothing about length and are left out.
pub fn median_minutes(attacks: &[AttackInfo]) -> Option<u32> {
    let mut lengths: Vec<u32> = attacks.iter().filter_map(|a| a.minutes).collect();
    if lengths.len() < MEDIAN_FROM {
        return None;
    }
    lengths.sort_unstable();
    let mid = lengths.len() / 2;
    if lengths.len() % 2 == 1 {
        Some(lengths[mid])
    } else {
        let sum = u64::from(lengths[mid - 1]) + u64::from(lengths[mid]);
        u32::try_from(sum / 2).ok()
    }
}

/// How often a trigger was ticked on attacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TriggerCounts {
    /// All attacks counted, ticked or not.
    pub attacks: u32,
    /// For each of [`TRIGGERS`] that was ticked at least once, in that
    /// order: on how many attacks. Counts only: ticks on attacks alone allow
    /// no comparison with days without one, so none is made.
    pub ticked: Vec<(&'static str, u32)>,
}

pub fn trigger_counts(attacks: &[AttackInfo]) -> TriggerCounts {
    let ticked = TRIGGERS
        .iter()
        .filter_map(|id| {
            let n = attacks
                .iter()
                .filter(|a| a.triggers.iter().any(|t| t == id))
                .count();
            (n > 0).then(|| (*id, u32::try_from(n).unwrap_or(u32::MAX)))
        })
        .collect();
    TriggerCounts {
        attacks: u32::try_from(attacks.len()).unwrap_or(u32::MAX),
        ticked,
    }
}

/// One month of the overview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MonthRow {
    pub month: Month,
    /// The day of the month the diary was turned on, when that is this month
    /// and not its first: the days before it were not kept.
    pub since_day: Option<u8>,
    /// Attacks that began in this month, however far they went on.
    pub attacks: u32,
    pub days: DayCounts,
    /// Days with a dose that counts, in this calendar month.
    pub painkiller_days: u32,
}

/// The months to show, the oldest first, from the month of `since` (the day
/// the diary was turned on, the earliest of several) up to the month of
/// `today` or of the latest entry. Months before `since` are shown only if
/// they hold entries. Empty means nothing was noted, not that nothing
/// happened.
pub fn months(since: Day, today: Day, attacks: &[AttackInfo], doses: &[Dose]) -> Vec<MonthRow> {
    let dose_days: Vec<Day> = doses
        .iter()
        .filter(|d| d.valid())
        .filter_map(|d| local_day(d.at, &d.zone))
        .collect();
    // A record dated far ahead, malformed or from another version, would
    // make a row for every month up to it. A day after today covers the zones.
    let ceiling = today.plus_days(1).unwrap_or(today);
    let first = attacks
        .iter()
        .map(|a| a.first_day)
        .chain(dose_days.iter().copied())
        .min()
        .map_or(since, |d| d.min(since));
    let last = attacks
        .iter()
        .map(|a| a.last_day)
        .chain(dose_days.iter().copied())
        .max()
        .map_or(today, |d| d.max(today))
        .min(ceiling.max(today));
    let (since_month, last_month) = (Month::of(since), Month::of(last));
    let mut rows = Vec::new();
    let mut month = Some(Month::of(first));
    while let Some(m) = month.filter(|m| *m <= last_month) {
        month = m.next();
        let (Some(from), Some(to)) = (m.first(), m.last()) else {
            break;
        };
        let began = attacks
            .iter()
            .filter(|a| Month::of(a.first_day) == m)
            .count();
        let row = MonthRow {
            month: m,
            since_day: (m == since_month && since.day() > 1).then_some(since.day()),
            attacks: u32::try_from(began).unwrap_or(u32::MAX),
            days: day_counts(attacks, from, to),
            painkiller_days: painkiller_days(doses, from, to),
        };
        let held =
            began > 0 || row.days.headache > 0 || dose_days.iter().any(|d| Month::of(*d) == m);
        if m >= since_month || held {
            rows.push(row);
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{Time, local_ms};

    const BERLIN: &str = "Europe/Berlin";

    fn day(text: &str) -> Day {
        text.parse().unwrap()
    }

    /// A moment on a day, given as `YYYY-MM-DD HH:MM` in a zone.
    fn at(text: &str, zone: &str) -> i64 {
        let (d, t) = text.split_once(' ').unwrap();
        local_ms(day(d), t.parse::<Time>().unwrap(), zone).unwrap()
    }

    fn berlin(text: &str) -> i64 {
        at(text, BERLIN)
    }

    fn record(id: &str, start: &str, end: Option<&str>) -> Attack {
        let mut a = Attack::new(id, berlin(start), BERLIN);
        a.end = end.map(berlin);
        a
    }

    fn dose(id: &str, when: &str, counts: bool) -> Dose {
        Dose {
            id: id.to_owned(),
            medicine: "m1".to_owned(),
            name: "Ibuprofen".to_owned(),
            dose: "400 mg".to_owned(),
            counts,
            at: berlin(when),
            zone: BERLIN.to_owned(),
            by: "p".to_owned(),
            effect: Effect::NotSaid,
        }
    }

    fn infos(records: &[Attack], doses: &[Dose], now: &str) -> Vec<AttackInfo> {
        attacks(records, doses, berlin(now))
    }

    #[test]
    fn an_open_record_inside_a_said_attack_is_one_attack() {
        let joined = join(&[
            record("a", "2026-05-04 14:00", Some("2026-05-04 18:00")),
            record("b", "2026-05-04 14:05", None),
        ]);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].id, "a");
        assert_eq!(joined[0].joined, ["b"]);
        assert_eq!(joined[0].end, Some(berlin("2026-05-04 18:00")));
    }

    #[test]
    fn an_attack_that_begins_when_the_other_ends_is_another() {
        let joined = join(&[
            record("a", "2026-05-04 10:00", Some("2026-05-04 12:00")),
            record("b", "2026-05-04 12:00", Some("2026-05-04 13:00")),
        ]);
        assert_eq!(joined.len(), 2);
    }

    #[test]
    fn an_open_monday_and_a_new_wednesday_are_two() {
        let mut monday = record("a", "2026-05-04 09:00", None);
        monday.sign = berlin("2026-05-04 09:30");
        let joined = join(&[monday, record("b", "2026-05-06 08:00", None)]);
        assert_eq!(joined.len(), 2);
    }

    #[test]
    fn an_open_record_joins_within_twelve_hours_of_the_last_sign_and_not_after() {
        let mut a = record("a", "2026-05-04 09:00", None);
        a.sign = berlin("2026-05-04 10:00");
        let near = record("b", "2026-05-04 22:00", None);
        let far = record("c", "2026-05-04 22:01", None);
        assert_eq!(join(&[a.clone(), near]).len(), 1);
        assert_eq!(join(&[a, far]).len(), 2);
    }

    #[test]
    fn the_kind_plays_no_part_in_joining() {
        let mut other = record("b", "2026-05-04 14:02", None);
        other.kind = Some(Kind::Headache);
        other.saved = 5;
        let joined = join(&[record("a", "2026-05-04 14:00", None), other]);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].kind, Some(Kind::Headache));
    }

    #[test]
    fn a_record_that_does_not_say_the_kind_does_not_overrule_one_that_does() {
        let mut marked = record("b", "2026-05-04 14:00", None);
        marked.kind = Some(Kind::Headache);
        marked.saved = 5;
        let mut plain = record("a", "2026-05-04 14:02", None);
        plain.saved = 9;
        let merged = &join(&[marked, plain])[0];
        assert_eq!(merged.kind, Some(Kind::Headache));
        assert!(infos(std::slice::from_ref(merged), &[], "2026-05-04 15:00")[0].headache_only);
        let nobody = &join(&[record("a", "2026-05-04 14:00", None)])[0];
        assert_eq!(nobody.kind, None);
    }

    #[test]
    fn an_older_answer_does_not_become_newer_by_an_edit_of_another_field() {
        // Phone 1 said mild at 10 in record "a"; phone 2 said severe at 20 in
        // record "b". Later phone 1 said nausea in "a": the record was
        // written at 30, its pain is still from 10.
        let mut a = record("a", "2026-05-04 14:00", None);
        a.pain = Pain::Mild;
        a.nausea = Said::Yes;
        a.saved = 30;
        a.said = BTreeMap::from([("pain".to_owned(), 10), ("nausea".to_owned(), 30)]);
        let mut b = record("b", "2026-05-04 14:03", None);
        b.pain = Pain::Severe;
        b.saved = 20;
        let merged = join(&[a, b]);
        assert_eq!(merged[0].pain, Pain::Severe);
        assert_eq!(merged[0].nausea, Said::Yes);
        // Tidying up copies the stamps, so a phone that knew both records and
        // writes the result again does not change who wins.
        let mut again = merged[0].clone();
        again.saved = 40;
        let mut old = record("c", "2026-05-04 14:05", None);
        old.pain = Pain::Moderate;
        old.saved = 15;
        assert_eq!(join(&[again, old])[0].pain, Pain::Severe);
    }

    #[test]
    fn an_answer_taken_back_wins_over_an_older_one_and_loses_to_a_newer_one() {
        let mut said = record("a", "2026-05-04 14:00", None);
        said.pain = Pain::Mild;
        said.nausea = Said::Yes;
        said.saved = 10;
        // Taken back at 20 on another phone's record, which holds no pain.
        let mut back = record("b", "2026-05-04 14:02", None);
        back.saved = 20;
        back.said = BTreeMap::from([("pain".to_owned(), 20), ("nausea".to_owned(), 20)]);
        let merged = &join(&[said.clone(), back.clone()])[0];
        assert_eq!((merged.pain, merged.nausea), (Pain::NotSaid, Said::NotSaid));
        // The stamp is kept, so that a later tidy-up does not bring the old
        // answer back.
        assert_eq!(merged.said_at("pain"), 20);
        let mut again = merged.clone();
        again.saved = 30;
        assert_eq!(join(&[again, said.clone()])[0].pain, Pain::NotSaid);
        // Said again later, it is an answer once more.
        let mut newer = record("c", "2026-05-04 14:03", None);
        newer.pain = Pain::Severe;
        newer.saved = 25;
        assert_eq!(join(&[said, back, newer])[0].pain, Pain::Severe);
    }

    #[test]
    fn changing_a_field_stamps_it_and_nothing_else() {
        let mut before = record("a", "2026-05-04 14:00", None);
        before.pain = Pain::Mild;
        before.saved = 7;
        let mut next = before.clone();
        next.nausea = Said::Yes;
        next.stamp_changes(&before, 50);
        assert_eq!(next.said_at("nausea"), 50);
        assert_eq!(next.said_at("pain"), 7);
    }

    #[test]
    fn not_knowing_the_end_does_not_hold_against_a_later_use() {
        let mut old = record("a", "2026-05-04 09:00", None);
        old.sign = berlin("2026-05-04 10:00");
        old.end_unknown = true;
        old.saved = berlin("2026-05-04 11:00");
        // Another phone said "still on" after a new attack began.
        let mut still = record("b", "2026-05-04 09:30", None);
        still.sign = berlin("2026-05-04 11:30");
        let new = record("c", "2026-05-04 11:00", None);
        let joined = join(&[old.clone(), still, new]);
        assert_eq!(joined.len(), 1);
        assert!(!joined[0].end_unknown);
        // Nobody used it later: it stays marked.
        let inside = record("d", "2026-05-04 09:30", None);
        assert!(join(&[old, inside])[0].end_unknown);
    }

    #[test]
    fn an_attack_marked_end_unknown_does_not_take_a_later_start() {
        let mut old = record("a", "2026-05-04 09:00", None);
        old.sign = berlin("2026-05-04 10:00");
        old.end_unknown = true;
        old.saved = berlin("2026-05-04 10:30");
        let new = record("b", "2026-05-04 11:00", None);
        let joined = join(&[old.clone(), new]);
        assert_eq!(joined.len(), 2);
        assert_eq!(
            state(&joined[0], true, berlin("2026-05-04 11:30")),
            State::Unended
        );
        // A record that begins inside what was known still joins it.
        let inside = record("c", "2026-05-04 09:30", None);
        assert_eq!(join(&[old, inside]).len(), 1);
    }

    #[test]
    fn a_record_used_after_a_said_end_makes_the_attack_go_on() {
        let said = record("a", "2026-05-04 14:00", Some("2026-05-04 16:00"));
        let mut used = record("b", "2026-05-04 14:05", None);
        used.sign = berlin("2026-05-04 17:00");
        let merged = &join(&[said.clone(), used])[0];
        assert_eq!(merged.end, None);
        assert_eq!(merged.sign, berlin("2026-05-04 17:00"));
        // Used before the end: the end counts.
        let mut early = record("b", "2026-05-04 14:05", None);
        early.sign = berlin("2026-05-04 15:00");
        assert_eq!(
            join(&[said, early])[0].end,
            Some(berlin("2026-05-04 16:00"))
        );
    }

    #[test]
    fn the_latest_write_wins_each_field_and_the_smallest_id_is_kept() {
        let mut a = record("b", "2026-05-04 14:00", None);
        a.saved = 10;
        a.pain = Pain::Severe;
        a.nausea = Said::Yes;
        a.note = Some("old".to_owned());
        let mut b = record("a", "2026-05-04 14:03", None);
        b.saved = 20;
        b.pain = Pain::Mild;
        b.triggers = Some(vec!["sleep".to_owned()]);
        b.note = Some(String::new());
        b.joined = vec!["z".to_owned()];
        let merged = &join(&[a, b])[0];
        assert_eq!(merged.id, "a");
        assert_eq!(merged.joined, ["b", "z"]);
        assert_eq!(merged.start, berlin("2026-05-04 14:00"));
        assert_eq!(merged.pain, Pain::Mild);
        assert_eq!(merged.nausea, Said::Yes);
        assert_eq!(merged.note.as_deref(), Some(""));
        assert_eq!(merged.triggers.as_deref(), Some(&["sleep".to_owned()][..]));
        assert_eq!(merged.saved, 20);
    }

    #[test]
    fn invalid_records_are_left_out() {
        let mut bad_zone = record("a", "2026-05-04 14:00", None);
        bad_zone.zone = "Mars/Olympus".to_owned();
        let mut backwards = record("b", "2026-05-04 14:00", None);
        backwards.end = Some(backwards.start - 1);
        assert!(join(&[bad_zone, backwards]).is_empty());
        let mut d = dose("d", "2026-05-04 14:00", true);
        d.zone = "nowhere".to_owned();
        assert_eq!(
            painkiller_days(&[d], day("2026-05-01"), day("2026-05-31")),
            0
        );
    }

    #[test]
    fn an_attack_over_midnight_is_two_days_and_one_attack() {
        let a = infos(
            &[record("a", "2026-05-04 22:00", Some("2026-05-05 02:00"))],
            &[],
            "2026-05-06 09:00",
        );
        assert_eq!(a.len(), 1);
        assert_eq!(
            (a[0].first_day, a[0].last_day),
            (day("2026-05-04"), day("2026-05-05"))
        );
        let counts = day_counts(&a, day("2026-05-01"), day("2026-05-31"));
        assert_eq!(
            counts,
            DayCounts {
                headache: 2,
                migraine: 2
            }
        );
    }

    #[test]
    fn an_end_at_midnight_belongs_to_the_day_before() {
        let a = infos(
            &[record("a", "2026-05-04 22:00", Some("2026-05-05 00:00"))],
            &[],
            "2026-05-06 09:00",
        );
        assert_eq!(a[0].last_day, day("2026-05-04"));
        assert_eq!(
            day_counts(&a, day("2026-05-01"), day("2026-05-31")).headache,
            1
        );
        // One minute later it is on the second day.
        let b = infos(
            &[record("a", "2026-05-04 22:00", Some("2026-05-05 00:01"))],
            &[],
            "2026-05-06 09:00",
        );
        assert_eq!(b[0].last_day, day("2026-05-05"));
    }

    #[test]
    fn minutes_are_elapsed_time_across_the_clock_change() {
        let a = infos(
            &[record("a", "2026-03-29 00:30", Some("2026-03-29 05:30"))],
            &[],
            "2026-03-30 09:00",
        );
        assert_eq!(a[0].minutes, Some(240));
        assert_eq!(minutes(10, 10), None);
    }

    #[test]
    fn a_day_is_the_day_in_the_zone_it_was_noted_in() {
        // 01:00 on 2 May in Tokyo is 18:00 on 1 May in Berlin.
        let tokyo = "Asia/Tokyo";
        let mut a = Attack::new("a", at("2026-05-02 01:00", tokyo), tokyo);
        a.end = Some(at("2026-05-02 03:00", tokyo));
        let info = attacks(&[a], &[], at("2026-05-03 09:00", BERLIN));
        assert_eq!(info[0].first_day, day("2026-05-02"));
        assert_eq!(info[0].last_day, day("2026-05-02"));
        let mut d = dose("d", "2026-05-01 18:00", true);
        d.at = at("2026-05-02 01:00", tokyo);
        d.zone = tokyo.to_owned();
        assert_eq!(
            painkiller_days(&[d.clone()], day("2026-05-02"), day("2026-05-02")),
            1
        );
        assert_eq!(
            painkiller_days(&[d], day("2026-05-01"), day("2026-05-01")),
            0
        );
    }

    #[test]
    fn an_attack_without_an_end_counts_to_its_last_sign_and_never_shrinks() {
        let mut a = record("a", "2026-05-04 20:00", None);
        a.sign = berlin("2026-05-06 08:00");
        for now in ["2026-05-06 09:00", "2026-05-10 09:00", "2026-07-01 09:00"] {
            let info = infos(&[a.clone()], &[], now);
            assert_eq!(info[0].last_day, day("2026-05-06"), "{now}");
        }
    }

    #[test]
    fn states_follow_the_last_sign_and_later_attacks() {
        let mut a = record("a", "2026-05-04 09:00", None);
        a.sign = berlin("2026-05-04 10:00");
        let s = |now: &str| state(&a, false, berlin(now));
        assert_eq!(s("2026-05-04 22:00"), State::Running);
        assert_eq!(s("2026-05-04 22:01"), State::Unsure);
        assert_eq!(s("2026-05-07 10:00"), State::Unsure);
        assert_eq!(s("2026-05-07 10:01"), State::Unended);
        assert_eq!(state(&a, true, berlin("2026-05-04 10:05")), State::Unended);
        a.end = Some(berlin("2026-05-04 11:00"));
        assert_eq!(state(&a, true, berlin("2026-06-04 10:05")), State::Over);
    }

    #[test]
    fn a_later_attack_makes_the_earlier_open_one_unended() {
        let infos = infos(
            &[
                record("a", "2026-05-04 09:00", None),
                record("b", "2026-05-05 09:00", None),
            ],
            &[],
            "2026-05-05 09:30",
        );
        assert_eq!(infos[0].state, State::Unended);
        assert_eq!(infos[1].state, State::Running);
    }

    #[test]
    fn a_dose_belongs_to_the_attack_that_holds_it_or_begins_within_an_hour() {
        let joined = join(&[
            record("a", "2026-05-04 10:00", Some("2026-05-04 12:00")),
            record("b", "2026-05-04 13:00", Some("2026-05-04 14:00")),
        ]);
        let owner_of = |when: &str| owner(&joined, &dose("d", when, true)).map(str::to_owned);
        assert_eq!(owner_of("2026-05-04 11:00"), Some("a".to_owned()));
        assert_eq!(owner_of("2026-05-04 10:00"), Some("a".to_owned()));
        // The end itself is outside; an hour before the next start is inside its lead.
        assert_eq!(owner_of("2026-05-04 12:00"), Some("b".to_owned()));
        assert_eq!(owner_of("2026-05-04 12:59"), Some("b".to_owned()));
        assert_eq!(owner_of("2026-05-04 09:00"), Some("a".to_owned()));
        assert_eq!(owner_of("2026-05-04 08:59"), None);
        assert_eq!(owner_of("2026-05-04 14:00"), None);
    }

    #[test]
    fn an_attack_without_an_end_does_not_collect_later_doses_for_weeks() {
        let mut a = record("a", "2026-05-04 09:00", None);
        a.sign = berlin("2026-05-04 10:00");
        let joined = join(&[a]);
        let owner_of = |when: &str| owner(&joined, &dose("d", when, true)).is_some();
        assert!(owner_of("2026-05-04 22:00"));
        assert!(!owner_of("2026-05-04 22:01"));
        assert!(!owner_of("2026-05-20 09:00"));
    }

    #[test]
    fn doses_are_listed_by_the_attack_they_belong_to() {
        let info = infos(
            &[record("a", "2026-05-04 10:00", Some("2026-05-04 12:00"))],
            &[
                dose("2", "2026-05-04 11:00", true),
                dose("1", "2026-05-04 10:30", true),
                dose("3", "2026-05-05 10:30", true),
            ],
            "2026-05-06 09:00",
        );
        let ids: Vec<&str> = info[0].doses.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["1", "2"]);
    }

    #[test]
    fn painkiller_days_count_days_and_only_doses_that_count() {
        let doses = [
            dose("1", "2026-05-04 08:00", true),
            dose("2", "2026-05-04 20:00", true),
            dose("3", "2026-05-05 08:00", false),
            dose("4", "2026-05-31 23:30", true),
            dose("5", "2026-06-01 00:30", true),
        ];
        assert_eq!(
            painkiller_days(&doses, day("2026-05-01"), day("2026-05-31")),
            2
        );
        assert_eq!(
            painkiller_days(&doses, day("2026-06-01"), day("2026-06-30")),
            1
        );
    }

    #[test]
    fn the_last_thirty_days_include_today_and_the_twenty_nine_before() {
        let doses = [
            dose("1", "2026-05-02 08:00", true),
            dose("2", "2026-05-01 08:00", true),
            dose("3", "2026-05-31 08:00", true),
        ];
        let now = berlin("2026-05-31 12:00");
        assert_eq!(painkiller_days_lately(&doses, now, BERLIN), Some(2));
        assert_eq!(painkiller_days_lately(&doses, now, "nowhere"), None);
    }

    #[test]
    fn nine_ten_and_eleven_painkiller_days() {
        let make = |n: i64| -> Vec<Dose> {
            (0..n)
                .map(|i| {
                    let d = day("2026-05-01").plus_days(i).unwrap();
                    dose(&format!("d{i}"), &format!("{d} 08:00"), true)
                })
                .collect()
        };
        for n in [9, 10, 11] {
            let got = painkiller_days(&make(n), day("2026-05-01"), day("2026-05-31"));
            assert_eq!(i64::from(got), n);
            assert_eq!(got >= PAINKILLER_NOTE_DAYS, n >= 10);
        }
    }

    #[test]
    fn only_doses_that_stand_alone_count_for_the_effect() {
        let mut lone = dose("a", "2026-05-04 08:00", true);
        lone.effect = Effect::Free;
        let mut pair1 = dose("b", "2026-05-04 14:00", true);
        pair1.effect = Effect::Better;
        let mut pair2 = dose("c", "2026-05-04 15:00", true);
        pair2.effect = Effect::Better;
        let mut unanswered = dose("d", "2026-05-05 08:00", true);
        unanswered.effect = Effect::NotSaid;
        let mut worse = dose("e", "2026-05-06 08:00", true);
        worse.effect = Effect::None;
        let got = effect_counts(
            &[lone, pair1, pair2, unanswered, worse],
            day("2026-05-01"),
            day("2026-05-31"),
        );
        assert_eq!(
            got,
            EffectCounts {
                alone: 3,
                answered: 2,
                free: 1,
                better: 0,
                none: 1
            }
        );
    }

    #[test]
    fn exactly_two_hours_apart_is_not_alone_and_a_minute_more_is() {
        let a = dose("a", "2026-05-04 08:00", true);
        let b = dose("b", "2026-05-04 10:00", true);
        let c = dose("c", "2026-05-04 12:01", true);
        let (from, to) = (day("2026-05-01"), day("2026-05-31"));
        assert_eq!(effect_counts(&[a, b, c], from, to).alone, 1);
    }

    #[test]
    fn standing_alone_is_judged_among_the_doses_outside_the_range_too() {
        // 23:30 the evening before the range and 00:30 on its first day.
        let before = dose("a", "2026-05-03 23:30", true);
        let first = dose("b", "2026-05-04 00:30", true);
        let doses = [before, first];
        let range = effect_counts(&doses, day("2026-05-04"), day("2026-05-31"));
        assert_eq!(range.alone, 0);
        assert_eq!(
            effect_counts(&doses, day("2026-05-01"), day("2026-05-31")).alone,
            0
        );
    }

    #[test]
    fn a_record_dated_far_ahead_makes_no_rows_beyond_tomorrow() {
        let today = day("2026-05-04");
        let far = dose("a", "2026-05-04 08:00", true);
        let mut ahead = dose("b", "2026-05-04 08:00", true);
        ahead.at = berlin("2099-01-01 08:00");
        let rows = months(today, today, &[], &[far, ahead]);
        assert_eq!(rows.last().map(|r| r.month), Some(Month::of(today)));
    }

    #[test]
    fn figures_per_medicine_count_days_doses_and_answers() {
        let mut a = dose("a", "2026-05-04 08:00", true);
        a.effect = Effect::Free;
        let b = dose("b", "2026-05-04 20:00", true);
        let mut c = dose("c", "2026-05-08 08:00", true);
        c.medicine = "m2".to_owned();
        c.name = "Sumatriptan".to_owned();
        c.effect = Effect::Better;
        let out = dose("o", "2026-06-02 08:00", true);
        let got = per_medicine(&[a, b, c, out], day("2026-05-01"), day("2026-05-31"));
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].key.as_str(), got[0].days, got[0].doses),
            ("m1", 1, 2)
        );
        assert_eq!(
            got[0].effects,
            EffectCounts {
                alone: 2,
                answered: 1,
                free: 1,
                better: 0,
                none: 0
            }
        );
        assert_eq!(
            (got[1].name.as_str(), got[1].effects.better),
            ("Sumatriptan", 1)
        );
    }

    #[test]
    fn the_usual_length_needs_three_finished_attacks() {
        let make = |lengths: &[i64]| -> Vec<AttackInfo> {
            let records: Vec<Attack> = lengths
                .iter()
                .enumerate()
                .map(|(n, m)| {
                    let d = day("2026-05-01")
                        .plus_days(i64::try_from(n).unwrap() * 2)
                        .unwrap();
                    let mut a =
                        Attack::new(&format!("a{n}"), berlin(&format!("{d} 08:00")), BERLIN);
                    a.end = Some(a.start + m * MINUTE);
                    a
                })
                .collect();
            attacks(&records, &[], berlin("2026-07-01 08:00"))
        };
        assert_eq!(median_minutes(&make(&[60, 120])), None);
        assert_eq!(median_minutes(&make(&[300, 60, 120])), Some(120));
        assert_eq!(median_minutes(&make(&[60, 120, 180, 600])), Some(150));
        // An attack without an end is not a length.
        let mut open = make(&[60, 120]);
        open.extend(attacks(
            &[record("z", "2026-06-01 08:00", None)],
            &[],
            berlin("2026-06-01 09:00"),
        ));
        assert_eq!(median_minutes(&open), None);
    }

    #[test]
    fn triggers_are_counted_in_a_fixed_order_with_the_total() {
        let mut records = Vec::new();
        for (n, ticks) in [
            vec!["stress", "sleep"],
            vec!["sleep"],
            vec![],
            vec!["unknown"],
        ]
        .into_iter()
        .enumerate()
        {
            let mut a = record(&format!("a{n}"), &format!("2026-05-0{} 08:00", n + 1), None);
            a.end = Some(a.start + HOUR);
            a.triggers = Some(ticks.into_iter().map(str::to_owned).collect());
            records.push(a);
        }
        let got = trigger_counts(&attacks(&records, &[], berlin("2026-06-01 08:00")));
        assert_eq!(got.attacks, 4);
        assert_eq!(got.ticked, [("sleep", 2), ("stress", 1)]);
    }

    #[test]
    fn an_attack_counts_in_the_month_it_began_and_its_days_where_they_fall() {
        let a = infos(
            &[record("a", "2026-05-30 22:00", Some("2026-06-02 10:00"))],
            &[],
            "2026-06-10 08:00",
        );
        let rows = months(day("2026-05-01"), day("2026-06-10"), &a, &[]);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].attacks, rows[0].days.headache), (1, 2));
        assert_eq!((rows[1].attacks, rows[1].days.headache), (0, 2));
    }

    #[test]
    fn months_start_at_since_and_mark_a_partial_first_month() {
        let rows = months(day("2026-03-12"), day("2026-05-20"), &[], &[]);
        let shown: Vec<(u8, Option<u8>)> =
            rows.iter().map(|r| (r.month.month, r.since_day)).collect();
        assert_eq!(shown, [(3, Some(12)), (4, None), (5, None)]);
        let whole = months(day("2026-03-01"), day("2026-03-20"), &[], &[]);
        assert_eq!(whole[0].since_day, None);
    }

    #[test]
    fn months_before_since_appear_only_with_entries() {
        let early = infos(
            &[record("a", "2026-01-10 08:00", Some("2026-01-10 10:00"))],
            &[],
            "2026-05-20 08:00",
        );
        let doses = [dose("d", "2026-02-03 08:00", true)];
        let rows = months(day("2026-04-12"), day("2026-05-20"), &early, &doses);
        let shown: Vec<(u8, u32)> = rows
            .iter()
            .map(|r| (r.month.month, r.painkiller_days))
            .collect();
        // March is empty and before since: left out.
        assert_eq!(shown, [(1, 0), (2, 1), (4, 0), (5, 0)]);
    }

    #[test]
    fn the_next_change_is_the_earliest_moment_a_running_attack_changes() {
        let mut a = record("a", "2026-05-04 09:00", None);
        a.sign = berlin("2026-05-04 09:30");
        let d = dose("d", "2026-05-04 09:20", true);
        let now = "2026-05-04 09:05";
        let info = infos(&[a], &[d], now);
        // The cancel time ends at 09:10.
        assert_eq!(
            next_change(&info, berlin(now)),
            Some(berlin("2026-05-04 09:10"))
        );
        // Then the dose's question at 11:20 is the next, before 13:30.
        assert_eq!(
            next_change(&info, berlin("2026-05-04 09:11")),
            Some(berlin("2026-05-04 11:20"))
        );
        assert_eq!(
            next_change(&info, berlin("2026-05-04 11:21")),
            Some(berlin("2026-05-04 13:30"))
        );
        let over = infos(
            &[record("a", "2026-05-04 09:00", Some("2026-05-04 10:00"))],
            &[],
            now,
        );
        assert_eq!(next_change(&over, berlin(now)), None);
    }

    #[test]
    fn the_effect_is_asked_from_two_to_twenty_four_hours_and_only_once() {
        let mut d = dose("d", "2026-05-04 09:00", true);
        assert!(!effect_due(&d, berlin("2026-05-04 10:59")));
        assert!(effect_due(&d, berlin("2026-05-04 11:00")));
        assert!(effect_due(&d, berlin("2026-05-05 09:00")));
        assert!(!effect_due(&d, berlin("2026-05-05 09:01")));
        d.effect = Effect::Better;
        assert!(!effect_due(&d, berlin("2026-05-04 12:00")));
    }

    #[test]
    fn the_end_the_long_note_and_the_cancel_time() {
        let mut a = record("a", "2026-05-04 09:00", None);
        a.sign = berlin("2026-05-04 09:05");
        let info = &infos(&[a], &[], "2026-05-04 09:05")[0];
        assert!(can_cancel(info, berlin("2026-05-04 09:09")));
        assert!(!can_cancel(info, berlin("2026-05-04 09:10")));
        assert!(!end_needs_time(info, berlin("2026-05-04 13:04")));
        assert!(end_needs_time(info, berlin("2026-05-04 13:05")));
        assert!(!is_long(info, berlin("2026-05-07 09:00")));
        assert!(is_long(info, berlin("2026-05-07 09:01")));
    }

    fn shaped(spec: &[(u8, u16, Option<u16>, u16)]) -> Vec<Attack> {
        // Minutes from a fixed Monday, so the cases pile up and overlap.
        let base = berlin("2026-05-04 00:00");
        spec.iter()
            .map(|(n, start, len, sign)| {
                let mut a = Attack::new(
                    &format!("r{n:03}"),
                    base + i64::from(*start) * 10 * MINUTE,
                    BERLIN,
                );
                a.end = len.map(|l| a.start + (i64::from(l) + 1) * 10 * MINUTE);
                a.sign = if *sign == 0 {
                    0
                } else {
                    a.start + i64::from(*sign) * 10 * MINUTE
                };
                a.saved = i64::from(*n) * 7 % 5;
                a.end_unknown = n % 7 == 0;
                a
            })
            .collect()
    }

    fn arbitrary_records() -> impl Strategy<Value = Vec<Attack>> {
        prop::collection::vec((0u16..400, prop::option::of(0u16..40), 0u16..200), 0..14).prop_map(
            |raw| {
                let spec: Vec<(u8, u16, Option<u16>, u16)> = raw
                    .into_iter()
                    .enumerate()
                    .map(|(n, (s, l, g))| (u8::try_from(n).unwrap(), s, l, g))
                    .collect();
                shaped(&spec)
            },
        )
    }

    proptest! {
        #[test]
        fn the_order_of_records_does_not_matter(
            records in arbitrary_records(), seed in any::<u64>()
        ) {
            let mut shuffled = records.clone();
            let n = shuffled.len().max(1);
            // A fixed, seeded rotation and reversal: enough to change the order.
            shuffled.rotate_left(usize::try_from(seed % n as u64).unwrap());
            if seed % 2 == 0 {
                shuffled.reverse();
            }
            prop_assert_eq!(join(&records), join(&shuffled));
        }

        #[test]
        fn joined_attacks_never_overlap(records in arbitrary_records()) {
            let joined = join(&records);
            for pair in joined.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                prop_assert!(a.start <= b.start);
                match a.end {
                    Some(end) => prop_assert!(b.start >= end),
                    None if a.end_unknown => prop_assert!(b.start > a.last_sign()),
                    None => prop_assert!(b.start > a.last_sign() + RUNNING_MS),
                }
            }
        }

        #[test]
        fn joining_again_changes_nothing(records in arbitrary_records()) {
            let once = join(&records);
            prop_assert_eq!(join(&once), once);
        }

        #[test]
        fn every_record_is_in_some_attack(records in arbitrary_records()) {
            let joined = join(&records);
            let mut ids: Vec<&str> = joined
                .iter()
                .flat_map(|a| std::iter::once(a.id.as_str()).chain(a.joined.iter().map(String::as_str)))
                .collect();
            ids.sort_unstable();
            let mut want: Vec<&str> = records.iter().map(|a| a.id.as_str()).collect();
            want.sort_unstable();
            prop_assert_eq!(ids, want);
        }
    }
}
