//! Health records, sealed on the phone (docs/health-vaults.md, sections 2
//! and 5, and ADR 8).
//!
//! The server holds only what is sealed: a person's public key, a box that
//! their recovery key opens, the signed rosters and grants that say who
//! holds a vault's key, and the records of a vault, one ciphertext per
//! device. This module keeps the secret that opens them, what this phone
//! remembers of other people and of each vault, and the open vaults while
//! the phone is unlocked.
//!
//! - `mod.rs`: what the app sees, the state, the session, the locks.
//! - `trust.rs`: whose roster chain a phone believes (pure functions).
//! - `keys.rs`: the person's identity: set-up, recovery, a new phone.
//! - `vault.rs`: sealed records, changing who may open a vault, and the
//!   sync of vaults.
//!
//! Nothing a vault holds, no key and no recovery text is ever part of a
//! `Debug` output, a log line or an error. A slot that does not open is
//! counted, never dropped silently. A listing that is behind what the phone
//! has seen never replaces it.
//!
//! Locks, always taken in this order: `syncing`, `listing`, `live`, the
//! database. `listing` is held from asking the server for a listing, or
//! from building a change, until the result is stored, so that a late
//! answer cannot look like a step back. `live` is held by
//! [`Core::health_step`] alone, the one place that reads, changes and writes
//! keys, pins and the kept vaults; nothing under it awaits.

mod cycle;
mod fields;
mod fitness;
mod illness;
mod keys;
mod migraine;
mod prefs;
mod trust;
mod vault;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::MutexGuard;
use std::time::Instant;

use lafamilia_api::{Keys, Vault};
use lafamilia_crypto::{
    CryptoError, GrantPlace, Identity, LinkOffer, VaultKey, key_check, open_grant, open_previous,
};
use lafamilia_sync::Record;
use serde::{Deserialize, Serialize};

use crate::{Account, Core, CoreError, MemberRole};

pub use cycle::{
    CycleAccess, CycleDayDraft, CycleDayInfo, CycleForecastInfo, CycleOverview, CyclePeriod,
    CycleRhythm, CycleSettings, PastCycle, cycle_symptoms,
};
pub use fitness::{
    DayMinutes, DaySteps, FitnessOverview, ImportedData, ImportedEntry, SleepDraft, SleepInfo,
    SportMinutes, StepsDraft, StepsInfo, WeightDraft, WeightInfo, WorkoutDraft, WorkoutInfo,
    workout_sports,
};
pub use illness::{
    DoseInfo, DoseState, EpisodeDetail, EpisodeDraft, EpisodeInfo, IllnessOverview, IntakeInfo,
    MedicationDraft, MedicationInfo, SymptomDraft, SymptomInfo, TemperatureDraft, TemperatureInfo,
    TimelineEntry, TimelineItem, VaccinationDraft, VaccinationInfo, VaccinationState, VisitDraft,
    VisitInfo, illness_symptoms,
};
pub use migraine::{
    AttackDraft, AttackInfo, AttackState, CycleDayNumber, Effect, EffectSummary, MedicineIdea,
    MigraineDay, MigraineDoseDraft, MigraineDoseInfo, MigraineMedicineDraft,
    MigraineMedicineFigures, MigraineMedicineInfo, MigraineMonth, MigraineNow, MigraineOverview,
    MigrainePerson, MigraineReport, Pain, ReportAttack, ReportDose, RunningAttack, Said, Side,
    TriggerCount, migraine_triggers,
};
pub use prefs::HealthPrefs;
pub use vault::{VaultEntry, VaultHandle, VaultRead};

pub(crate) const KEY_KEYS: &str = "health_keys";
pub(crate) const KEY_VAULTS: &str = "health_vaults";
pub(crate) const KEY_PINS: &str = "health_pins";
pub(crate) const KEY_PREFS: &str = "health_prefs";
pub(crate) const KEY_CONFIRMED: &str = "health_recovery_confirmed";
/// Set after recovering on a phone that remembered no vaults: the person is
/// asked to look through who sees what.
pub(crate) const KEY_CHECK_READERS: &str = "health_check_readers";
pub(crate) const SECRET_IDENTITY: &str = "health_identity";

/// Where this phone stands with the person's keys.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HealthState {
    /// The server knows no keys of this person.
    NotSetUp,
    /// Keys exist, this phone has none: link it to another phone or recover.
    KeysElsewhere,
    /// This phone shows a code that a phone with the keys scans.
    WaitingForLink {
        qr: String,
        seconds_left: u64,
    },
    /// This phone's key is not the server's any more.
    KeysReplaced,
    Locked,
    Unlocked {
        recovery_confirmed: bool,
        /// False after recovering on a phone that knew nothing of the
        /// person's vaults: the server's word was all it had, so the person
        /// should look through who sees their entries.
        readers_checked: bool,
    },
}

/// What a vault is for. The server cannot tell: the area is inside the
/// grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HealthArea {
    Fitness,
    Illness,
    Cycle,
    CycleForecast,
    Migraine,
}

impl HealthArea {
    pub(crate) const ALL: [Self; 5] = [
        Self::Fitness,
        Self::Illness,
        Self::Cycle,
        Self::CycleForecast,
        Self::Migraine,
    ];

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Fitness => 1,
            Self::Illness => 2,
            Self::Cycle => 3,
            Self::CycleForecast => 4,
            Self::Migraine => 5,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|area| area.code() == code)
    }
}

/// How far another person's key can be believed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum KeyTrust {
    /// The server has no key of them.
    NoKeys,
    /// Seen, not remembered yet.
    New,
    /// Remembered at first sight, not checked by scanning codes.
    Unverified,
    /// Checked: the person's own code matched.
    Verified,
    /// The server shows another key than the one remembered. Sharing is
    /// refused until it is accepted or verified.
    Changed,
    /// Somebody this phone does not remember, while somebody it does has
    /// left the household. It may be a new member, or the one who left, put
    /// back by the server under another id: sharing is refused as for
    /// `Changed` until the person says that they know them.
    Newcomer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HealthProblem {
    /// The phone is locked.
    Locked,
    /// The person has no keys yet.
    NotSetUp,
    /// The person has keys already.
    AlreadySetUp,
    /// There is no key to do this with: the person's own, or somebody's.
    NoKeys,
    /// The recovery key does not open the box on the server.
    WrongRecoveryKey,
    /// A key is not the one that was remembered or expected.
    KeyChanged,
    /// A scanned code does not match the server's key.
    KeyMismatch,
    /// The code of a new phone has run out.
    LinkExpired,
    /// Not for this person to do, or no key was handed to this phone.
    NotAllowed,
    /// Sealed data that does not open.
    Unreadable,
    /// The server shows a vault at an older state than this phone has seen.
    WentBack,
    /// The server no longer lists a vault this person keeps. The phone
    /// still has it.
    Missing,
    /// The server shows a vault that nobody this phone trusts has signed.
    Untrusted,
    /// The vault that is listed again has readers that the lost one did not
    /// have: what is in the lost one must not be copied into it. Taking the
    /// readers out of it (`health_unshare`) lets it be brought back.
    MoreReaders,
}

impl std::fmt::Display for HealthProblem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Locked => "the health records are locked",
            Self::NotSetUp => "health is not set up",
            Self::AlreadySetUp => "health is set up already",
            Self::NoKeys => "there is no key for this",
            Self::WrongRecoveryKey => "the recovery key is wrong",
            Self::KeyChanged => "a key has changed",
            Self::KeyMismatch => "the code does not match the server's key",
            Self::LinkExpired => "the code has expired",
            Self::NotAllowed => "this is not allowed",
            Self::Unreadable => "sealed data does not open",
            Self::WentBack => "the server went back to an older state",
            Self::Missing => "the server does not list this vault any more",
            Self::Untrusted => "nobody this phone trusts has signed this",
            Self::MoreReaders => "this vault has readers that the one it replaces did not have",
        })
    }
}

pub(crate) fn problem(problem: HealthProblem) -> CoreError {
    CoreError::Health { problem }
}

/// What a failed crypto step is for the app. The crate says no more than
/// that something did not open, and neither does this.
pub(crate) fn crypto(error: CryptoError) -> CoreError {
    match error {
        CryptoError::Random => CoreError::Storage {
            reason: "no source of randomness".to_owned(),
        },
        CryptoError::TooLarge => CoreError::Invalid {
            reason: "this record is too large to seal".to_owned(),
        },
        CryptoError::RecoveryKey => problem(HealthProblem::WrongRecoveryKey),
        CryptoError::Format | CryptoError::Version | CryptoError::Open => {
            problem(HealthProblem::Unreadable)
        }
    }
}

/// Somebody of the person's households, and whether their key is believed.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HealthMember {
    pub person_id: String,
    pub name: String,
    pub trust: KeyTrust,
    /// The key the server shows for them: what `health_accept_key` takes.
    pub key: Option<String>,
}

/// Somebody a vault is shared with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VaultReader {
    pub person_id: String,
    /// The name this phone pinned for them, else the server's, else the
    /// first characters of their id.
    pub name: String,
    /// They share a household with this person according to the server. If
    /// not, the roster still lists them, and may hold the key.
    pub known: bool,
    pub trust: KeyTrust,
    /// The roster lists them, but they hold no key of this epoch, or the
    /// key they hold now is not the one that was meant: share again.
    pub needs_reshare: bool,
    /// They look after the vault: they may change who opens it.
    pub manages: bool,
}

/// A vault of a person, as far as this phone can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HealthVault {
    /// The person the vault belongs to.
    pub person_id: String,
    pub name: String,
    /// `None` while no grant to this phone opens: the area is inside it.
    pub area: Option<HealthArea>,
    pub can_write: bool,
    /// Every member of the newest roster this phone accepted, without
    /// oneself, whether or not the server lists them in the household, and
    /// whether they keep the vault.
    pub readers: Vec<VaultReader>,
    pub problem: Option<HealthProblem>,
    /// Entries of the vault that do not open here. They are skipped.
    pub unreadable: u32,
    /// This phone rings for the medicine of this vault, and shows a running
    /// attack in a notification and a widget: it is an illness or a
    /// migraine vault that opens, and the person set it up themself or its
    /// keepers' keys were checked by scanning their codes. A vault taken on
    /// the server's word, at first contact, does neither: say so where the
    /// people to remind are chosen and on the migraine page.
    pub rings: bool,
    /// Nobody who keeps the vault shares a household with its person any
    /// more. It can still be read by who has its key; an admin may erase it
    /// (`health_erase_stranded`), and the person can be set up anew beside it.
    pub stranded: bool,
    /// A vault of a child that this phone does not believe (`Untrusted`, or
    /// `KeyChanged` of who signed it), and that the server lists this person
    /// as a keeper of: it blocks setting the child
    /// up anew, and no keeper's phone that refuses it can use it. A keeper
    /// who looks after the child may erase it for everybody
    /// (`health_erase_stranded`); "delete from this phone" leaves it.
    pub erasable: bool,
    /// Who signed a vault of a child that this phone refuses, if the person
    /// may be asked "did they set these up?" (`health_accept_keeper`): their
    /// key is believed here (pinned, not `Changed`, no `Newcomer`), or it is
    /// new and the codes are to be compared first, and they look after the
    /// child by the household. Empty otherwise, and for every
    /// vault that is not refused.
    pub signer: Option<VaultSigner>,
}

/// Somebody who signed a vault that this phone refuses, as the screen asks
/// about them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VaultSigner {
    pub person_id: String,
    /// The name this phone pinned for them.
    pub name: String,
    /// This phone has never used their key, and so has it on the server's
    /// word alone: the screen sends the person to compare codes, and asks
    /// afterwards. A yes before that is refused.
    pub compare_first: bool,
}

/// What this phone remembers: whose it is, its own public key, the keys of
/// other people, how far it has seen each vault, and which vaults were
/// erased or let go of.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pins {
    /// Whose phone this is.
    pub person: String,
    /// This person's name when they last signed in, to say whose health
    /// records a phone holds when somebody else signs in.
    #[serde(default)]
    pub name: String,
    /// This person's own public key as text; empty until known.
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub pins: BTreeMap<String, Pin>,
    #[serde(default)]
    pub vaults: BTreeMap<String, VaultMemory>,
    /// Vaults this person erased or let go of: a listing of them is not
    /// taken again.
    #[serde(default)]
    pub gone: BTreeSet<String>,
    /// Of those in `gone`, the vaults this person erased on the server on
    /// purpose (`health_delete_vault`), as against those they only let go of
    /// on the phone. A server restored from before lists them again, and
    /// bringing back deletes them once more. An older phone's memory has
    /// none.
    #[serde(default)]
    pub erased: BTreeSet<String>,
    /// Who kept the vaults of each person last, and with which keys, also
    /// when the vaults themselves are forgotten: so that forgetting never
    /// leads back to a first contact. Only `health_forget_person` lets go.
    #[serde(default)]
    pub keepers_of: BTreeMap<String, BTreeMap<String, String>>,
    /// Whom the person took for a keeper of a child's vaults on their own
    /// command (`health_accept_keeper`): subject, keeper, key. They count
    /// with the keepers the phone remembers, until `health_forget_person`.
    #[serde(default)]
    pub accepted: BTreeMap<String, BTreeMap<String, String>>,
    /// The same, said no to: the vaults that keeper signed may be erased
    /// (`HealthVault::erasable`) while this stays so for their key.
    #[serde(default)]
    pub declined: BTreeMap<String, BTreeMap<String, String>>,
    /// How often a vault was repaired, to make a server that lies about it
    /// use up its epochs no faster than a few a day.
    #[serde(default)]
    pub repairs: BTreeMap<String, Repairs>,
    /// The names the server gives the people of the person's households
    /// now. Not kept: read at the start of a step.
    #[serde(skip)]
    pub household: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Repairs {
    /// The day, as days since 1970, of the count.
    pub day: u64,
    pub count: u8,
}

/// How often a vault is repaired in a day.
pub(crate) const REPAIRS_PER_DAY: u8 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pin {
    pub key: String,
    pub verified: bool,
    /// The name the person had when the key was believed. Pinned people are
    /// shown under it, and a server that gives their id another name, or
    /// their name to another id, makes the key `Changed`.
    #[serde(default)]
    pub name: String,
}

/// How far this phone has seen one vault: the length of the chain, the
/// digest of its last roster, and who kept it then, with their keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct VaultMemory {
    pub subject: String,
    pub epoch: u32,
    pub digest: String,
    pub keepers: BTreeMap<String, String>,
    /// What the vault was for, once this phone knew: the area is inside the
    /// grant, which only an unlocked phone opens. Memories from before this
    /// was kept have none.
    #[serde(default)]
    pub area: Option<HealthArea>,
}

/// Whether a character shows nothing: control, format and variation
/// characters, and the few letters that are drawn blank. A name that has one
/// must not differ from the same name without it. (Unicode's categories
/// Cc and Cf, the variation selectors and the combining marks, by range:
/// the standard library has no table, and no crate for it is in the
/// lockfile.)
fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
            | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0x2800 | 0x3164
            | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0 | 0xFFF9..=0xFFFB
            | 0x0600..=0x0605 | 0x06DD | 0x070F | 0x08E2 | 0x110BD
            | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001 | 0xE0020..=0xE007F
            | 0xE0100..=0xE01EF
            // Combining marks: an accent apart from its letter is the
            // same name as the accent on it.
            | 0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F)
}

/// One character of a name as it is compared: full-width forms as plain
/// ones, accented Latin-1 letters as their plain letters, and the case
/// folded. Only what a name that looks like another one needs: this is no
/// NFKC, which would need a table that no crate of the lockfile has.
fn folded(c: char, out: &mut String) {
    let c = match c as u32 {
        0xFF01..=0xFF5E => char::from_u32(c as u32 - 0xFF01 + 0x21).unwrap_or(c),
        0x3000 => ' ',
        _ => c,
    };
    for c in c.to_lowercase() {
        match c {
            'ß' => out.push_str("ss"),
            'ς' => out.push('σ'),
            'ſ' => out.push('s'),
            'à'..='å' => out.push('a'),
            'æ' => out.push_str("ae"),
            'ç' => out.push('c'),
            'è'..='ë' => out.push('e'),
            'ì'..='ï' => out.push('i'),
            'ð' => out.push('d'),
            'ñ' => out.push('n'),
            'ò'..='ö' | 'ø' => out.push('o'),
            'ù'..='ü' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            c => out.push(c),
        }
    }
}

/// A name as it is compared: without invisible characters, spaces of any
/// kind made one, trimmed, and folded (see [`folded`]).
fn normal(name: &str) -> String {
    let seen: String = name.chars().filter(|c| !invisible(*c)).collect();
    let mut out = String::new();
    for word in seen.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        word.chars().for_each(|c| folded(c, &mut out));
    }
    out
}

/// The first characters of an id, for somebody this phone knows no name of.
pub(crate) fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

impl Pins {
    /// Whether the server's names for the household's people do not fit
    /// what was pinned: a pinned person has another name now, or is not in
    /// the household any more, or somebody else carries the name of a
    /// pinned person (compared by [`normal`]). Without any household nothing
    /// can be compared.
    fn name_changed(&self, person: &str) -> bool {
        if self.household.is_empty() {
            return false;
        }
        let now = self.household.get(person).map(|name| normal(name));
        match self.pins.get(person) {
            Some(pin) if !pin.name.is_empty() => now.is_none_or(|now| now != normal(&pin.name)),
            Some(_) => false,
            None => now.is_some_and(|now| {
                self.pins
                    .iter()
                    .any(|(other, pin)| other != person && normal(&pin.name) == now)
            }),
        }
    }

    /// Whether `person` is new to this phone while a pinned person is not in
    /// the household any more.
    fn newcomer(&self, person: &str) -> bool {
        !self.household.is_empty()
            && !self.pins.contains_key(person)
            && self
                .pins
                .keys()
                .any(|other| other != &self.person && !self.household.contains_key(other))
    }

    pub(crate) fn trust(&self, person: &str, server: Option<&str>) -> KeyTrust {
        let by_key = match (server, self.pins.get(person)) {
            (None, _) => KeyTrust::NoKeys,
            (Some(_), None) => KeyTrust::New,
            (Some(server), Some(pin)) if pin.key == server => {
                if pin.verified {
                    KeyTrust::Verified
                } else {
                    KeyTrust::Unverified
                }
            }
            (Some(_), Some(_)) => KeyTrust::Changed,
        };
        if by_key != KeyTrust::NoKeys && self.name_changed(person) {
            KeyTrust::Changed
        } else if by_key == KeyTrust::New && self.newcomer(person) {
            KeyTrust::Newcomer
        } else {
            by_key
        }
    }

    /// The name to show for somebody: the pinned one, else the server's,
    /// else the start of their id.
    pub(crate) fn display_name(&self, person: &str) -> String {
        self.pins
            .get(person)
            .map(|pin| pin.name.as_str())
            .filter(|name| !name.is_empty())
            .or_else(|| self.household.get(person).map(String::as_str))
            .map_or_else(|| short_id(person), str::to_owned)
    }

    /// Believes `key` for `person`, under the name the server gives them.
    /// Nobody the household does not list is believed, so a pin never has
    /// an empty name, which the name check would skip. Says whether it did.
    pub(crate) fn pin(&mut self, person: &str, key: &str, verified: bool) -> bool {
        let Some(name) = self.household.get(person).filter(|name| !name.is_empty()) else {
            return false;
        };
        let name = name.clone();
        self.pins.insert(
            person.to_owned(),
            Pin {
                key: key.to_owned(),
                verified,
                name,
            },
        );
        true
    }

    /// Takes in what a phone that already has the keys remembered: its pins
    /// win unless ours is verified, the higher epoch of a vault wins, and
    /// what was erased is erased.
    pub(crate) fn absorb(&mut self, other: Pins) {
        for (person, pin) in other.pins {
            if !self.pins.get(&person).is_some_and(|ours| ours.verified) {
                self.pins.insert(person, pin);
            }
        }
        for (vault, memory) in other.vaults {
            match self.vaults.get(&vault) {
                Some(ours) if ours.epoch >= memory.epoch => {
                    if let Some(ours) = self.vaults.get_mut(&vault) {
                        ours.area = ours.area.or(memory.area);
                    }
                }
                _ => {
                    self.vaults.insert(vault, memory);
                }
            }
        }
        for (person, keepers) in other.keepers_of {
            self.keepers_of.entry(person).or_insert(keepers);
        }
        for (person, keepers) in other.accepted {
            let ours = self.accepted.entry(person).or_default();
            for (keeper, key) in keepers {
                ours.entry(keeper).or_insert(key);
            }
        }
        self.gone.extend(other.gone);
        self.erased.extend(other.erased);
        for vault in &self.gone {
            self.vaults.remove(vault);
        }
    }
}

/// The vaults of `kept` that this person keeps: the phone's own key is a
/// keeper in the roster it holds.
pub(crate) fn keeping(kept: &[Kept], pins: &Pins) -> HashSet<String> {
    kept.iter()
        .filter(|kept| kept.trusted && !pins.key.is_empty())
        .filter(|kept| {
            trust::read(&kept.vault).is_ok_and(|chain| {
                chain.rosters.last().is_some_and(|last| {
                    last.member(&pins.person)
                        .is_some_and(|member| member.manages && member.key == pins.key)
                })
            })
        })
        .map(|kept| kept.vault.id.clone())
        .collect()
}

/// The server's key of a person, as it last said.
pub(crate) fn server_key<'a>(keys: &'a Keys, person: &str) -> Option<&'a str> {
    keys.members
        .iter()
        .find(|member| member.person_id == person)
        .map(|member| member.public_key.as_str())
}

/// A vault as this phone holds it: the last state of it that really opened
/// here, the newest listing that is not open yet, and what is wrong with the
/// server's present one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Kept {
    /// The last listing that was accepted and, once `area` is known, opened:
    /// the chain, the grant and the boxes that gave the keys. A listing that
    /// does not open never replaces it, so that a server that garbles a
    /// grant, or withholds the one of a new epoch, costs the phone nothing.
    pub vault: Vault,
    /// Whether the chain was accepted. An entry that was not is never
    /// opened.
    pub trusted: bool,
    pub problem: Option<HealthProblem>,
    /// The server shows a true prefix of this vault, this many rosters.
    #[serde(default)]
    pub behind: Option<u32>,
    /// Already repaired from there.
    #[serde(default)]
    pub tried: Option<u32>,
    /// What the vault is for, from the grant that opened it. The phone's own
    /// store holds it, the server never learns it. Known once `vault` has
    /// opened; it is what tells a made-up second vault of the same area from
    /// the first, also while the first does not open.
    #[serde(default)]
    pub area: Option<HealthArea>,
    /// The newest accepted listing of the vault, while it has not opened: the
    /// phone was locked when it came, or its grant or boxes do not open. An
    /// unlocked phone tries it, and it replaces `vault` only if it opens.
    #[serde(default)]
    pub listed: Option<Vault>,
    /// The server shows a fork of this vault (`WentBack`, and no prefix):
    /// whether somebody signed its newest roster who keeps the version held
    /// here, with the key it lists for them. Only then may the listed one be
    /// taken instead of this one, on the person's command.
    #[serde(default)]
    pub fork_by_keeper: Option<bool>,
}

impl Kept {
    pub(crate) fn accepted(vault: Vault) -> Self {
        Self {
            vault,
            trusted: true,
            problem: None,
            behind: None,
            tried: None,
            area: None,
            listed: None,
            fork_by_keeper: None,
        }
    }

    /// A vault this phone remembers and has no copy of: nobody lists it. It
    /// is not trusted, never opened, and only shown as `Missing`.
    pub(crate) fn remembered(id: &str, subject: &str, area: HealthArea) -> Self {
        Self {
            area: Some(area),
            trusted: false,
            problem: Some(HealthProblem::Missing),
            ..Self::accepted(Vault {
                id: id.to_owned(),
                person_id: subject.to_owned(),
                epochs: Vec::new(),
                grant: None,
            })
        }
    }

    /// Whether this is such a vault (see [`Kept::remembered`]).
    pub(crate) fn is_remembered(&self) -> bool {
        !self.trusted
            && self.vault.epochs.is_empty()
            && self.problem == Some(HealthProblem::Missing)
    }

    /// An entry this phone made itself: its grant opens, and the area is
    /// the one it was made for.
    pub(crate) fn made(vault: Vault, area: Option<HealthArea>) -> Self {
        Self {
            area,
            ..Self::accepted(vault)
        }
    }
}

/// What the phone has stored of the server's answers and of whom it
/// trusts, read at the start of a step.
pub(crate) struct Stored {
    pub person: String,
    pub keys: Option<Keys>,
    pub kept: Vec<Kept>,
    pub pins: Pins,
}

impl Stored {
    /// The key the server holds for this person.
    pub(crate) fn mine(&self) -> Option<&str> {
        self.keys
            .as_ref()?
            .mine
            .as_ref()
            .map(|mine| mine.public_key.as_str())
    }

    pub(crate) fn server_key(&self, person: &str) -> Option<&str> {
        server_key(self.keys.as_ref()?, person)
    }

    pub(crate) fn trust(&self, person: &str) -> KeyTrust {
        self.pins.trust(person, self.server_key(person))
    }

    pub(crate) fn entry(&self, vault: &str) -> Option<&Kept> {
        self.kept.iter().find(|kept| kept.vault.id == vault)
    }
}

/// What a vault gave this phone: its area, and the keys of the epochs it
/// could reach, the newest one and those below it that the chain of
/// previous boxes opened and the rosters vouch for.
pub(crate) struct Opened {
    pub area: HealthArea,
    pub keys: BTreeMap<u32, VaultKey>,
    /// The newest epoch of the entry.
    pub epoch: u32,
    /// The roster lists this person with their key as keeper who holds the
    /// key. For their own vault it also needs a roster signed by them.
    pub can_write: bool,
}

struct Loaded {
    /// What this was made from; another entry is opened again.
    from: Vault,
    trusted: bool,
    open: Result<Opened, HealthProblem>,
    /// Another vault of the same person and area came before this one: the
    /// first one accepted is the vault, a second one is not trusted
    /// (`Untrusted`). A server that lists a made-up vault beside a true one
    /// gets nowhere. `MoreReaders` for one that is not used because it has
    /// readers that the lost vault in its place did not have.
    duplicate: Option<HealthProblem>,
    /// This person signed one of its rosters.
    own: bool,
    /// The newer listing that was tried in this session and did not open,
    /// and why, so that it is not tried again at every step.
    failed: Option<(Vault, HealthProblem)>,
}

/// A record as read, with the versions of the outer record it was read at.
pub(crate) struct Cached {
    pub versions: Vec<(String, lafamilia_sync::Stamp)>,
    pub record: Record,
    pub unreadable: u32,
}

/// An unlocked phone: the identity, the vaults it opened and what it read.
/// It lives in memory only, and locking drops it.
pub(crate) struct Session {
    pub identity: Identity,
    loaded: HashMap<String, Loaded>,
    pub cache: HashMap<(String, String), Cached>,
}

impl Session {
    pub(crate) fn new(identity: Identity) -> Self {
        Self {
            identity,
            loaded: HashMap::new(),
            cache: HashMap::new(),
        }
    }

    /// Opens the grants of the kept vaults that were not opened before, and
    /// tries the newer listings that wait. A listing replaces what opened
    /// only if it opens here, and the keys that opened before stay: a server
    /// that garbles a grant or a box, or withholds the grant of a new epoch,
    /// must not cost the key. What does not open is shown as a problem of the
    /// vault, and tried again when the listing changes.
    pub(crate) fn load(&mut self, stored: &mut Stored) {
        self.loaded
            .retain(|id, _| stored.kept.iter().any(|kept| kept.vault.id == *id));
        let (me, own_key) = (stored.person.clone(), stored.pins.key.clone());
        for kept in &mut stored.kept {
            let id = kept.vault.id.clone();
            let held = self.loaded.get(&id);
            if !held.is_some_and(|l| l.from == kept.vault && l.trusted == kept.trusted) {
                let open = if kept.trusted {
                    self.open_vault(&kept.vault, &me)
                } else {
                    Err(kept.problem.unwrap_or(HealthProblem::Untrusted))
                };
                self.cache.retain(|(vault, _), _| *vault != id);
                self.loaded.insert(
                    id.clone(),
                    Loaded {
                        from: kept.vault.clone(),
                        trusted: kept.trusted,
                        open,
                        duplicate: None,
                        own: trust::read(&kept.vault)
                            .is_ok_and(|chain| trust::signed_by(&chain, &me, &own_key)),
                        failed: None,
                    },
                );
            }
            let Some(listed) = kept.listed.clone().filter(|_| kept.trusted) else {
                continue;
            };
            let failed = self
                .loaded
                .get(&id)
                .and_then(|l| l.failed.as_ref())
                .filter(|(vault, _)| *vault == listed)
                .map(|(_, found)| *found);
            // What the server shows now (a step back, a lost vault) stays
            // shown beside it.
            if let Some(found) = failed {
                kept.problem = kept.problem.or(Some(found));
                continue;
            }
            let mut opened = self.open_vault(&listed, &me);
            // A listing that gives fewer keys than the phone holds, a box of
            // the previous key that is wrong, would cost the older keys once
            // the session ends: it waits, and is shown as unreadable.
            if let (Ok(open), Some(Ok(before))) = (&opened, self.loaded.get(&id).map(|l| &l.open))
                && before
                    .keys
                    .keys()
                    .any(|epoch| !open.keys.contains_key(epoch))
            {
                opened = Err(HealthProblem::Unreadable);
            }
            match opened {
                Ok(mut open) => {
                    // The keys that opened before stay, whatever the new
                    // boxes give: the chain is the same, so they still fit.
                    if let Some(Ok(before)) = self.loaded.get(&id).map(|l| &l.open) {
                        for (epoch, key) in &before.keys {
                            open.keys.entry(*epoch).or_insert_with(|| key.clone());
                        }
                    }
                    self.cache.retain(|(vault, _), _| *vault != id);
                    kept.vault = listed.clone();
                    kept.listed = None;
                    // The listing opened: what kept it from opening is over,
                    // what the server shows now is not.
                    if matches!(
                        kept.problem,
                        Some(HealthProblem::NotAllowed | HealthProblem::Unreadable)
                    ) {
                        kept.problem = None;
                    }
                    self.loaded.insert(
                        id,
                        Loaded {
                            from: listed,
                            trusted: true,
                            open: Ok(open),
                            duplicate: None,
                            own: trust::read(&kept.vault)
                                .is_ok_and(|chain| trust::signed_by(&chain, &me, &own_key)),
                            failed: None,
                        },
                    );
                }
                Err(found) => {
                    kept.problem = kept.problem.or(Some(found));
                    if let Some(loaded) = self.loaded.get_mut(&id) {
                        loaded.failed = Some((listed, found));
                    }
                }
            }
        }
        // Of the vaults of one person and area the first is the vault: one
        // this person signed comes first, so that a made-up vault listed
        // earlier cannot be it; then the order they were accepted in. The
        // area of one that does not open now is the one it had.
        for kept in &mut stored.kept {
            if let Some(Ok(open)) = self.loaded.get(&kept.vault.id).map(|l| &l.open) {
                kept.area = Some(open.area);
            }
            // What the phone remembers of a vault says what it was for, so
            // that a phone that is linked later knows it too.
            if let Some(memory) = stored.pins.vaults.get_mut(&kept.vault.id) {
                memory.area = memory.area.or(kept.area);
            }
        }
        // Of those this person signed, one the server still lists beats one
        // it lost: another phone, or this one, made it anew, and this one
        // has to write into it. Unless what is lost would be copied into it
        // and has fewer readers: it stays the vault, and what is written
        // waits in it, and the listed one is shown with the problem.
        let own = |kept: &Kept| self.loaded.get(&kept.vault.id).is_some_and(|l| l.own);
        let lost = |kept: &Kept| {
            kept.trusted
                && kept.problem == Some(HealthProblem::Missing)
                && (own(kept) || kept.vault.person_id == me)
        };
        let mut held_back: HashMap<usize, HealthProblem> = HashMap::new();
        for (at, listed) in stored.kept.iter().enumerate() {
            let Some(area) = listed.area.filter(|_| {
                listed.trusted && listed.problem != Some(HealthProblem::Missing) && own(listed)
            }) else {
                continue;
            };
            for gone in stored.kept.iter().filter(|gone| {
                lost(gone)
                    && gone.vault.person_id == listed.vault.person_id
                    && gone.area == Some(area)
            }) {
                let own_vault = listed.vault.person_id == me;
                if let Err(found) =
                    trust::vouches(&listed.vault, &gone.vault, &stored.pins, own_vault)
                {
                    held_back.insert(at, found);
                }
            }
        }
        let mut order: Vec<usize> = (0..stored.kept.len()).collect();
        // A vault only remembered (nobody lists it) holds its area against
        // the ones that others signed.
        order.sort_by_key(|at| {
            let kept = &stored.kept[*at];
            (
                !own(kept),
                if held_back.contains_key(at) {
                    2
                } else {
                    u8::from(lost(kept))
                },
                !kept.is_remembered(),
            )
        });
        let mut first = HashSet::new();
        for at in order {
            let kept = &stored.kept[at];
            let Some(loaded) = self.loaded.get_mut(&kept.vault.id) else {
                continue;
            };
            loaded.duplicate = kept
                .area
                .filter(|area| !first.insert((kept.vault.person_id.clone(), *area)))
                .map(|_| {
                    held_back
                        .get(&at)
                        .copied()
                        .unwrap_or(HealthProblem::Untrusted)
                });
        }
    }

    /// Opens an accepted entry. The key must match what the roster says
    /// about it, whoever sealed it.
    fn open_vault(&self, vault: &Vault, me: &str) -> Result<Opened, HealthProblem> {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;

        let chain = trust::read(vault)?;
        let epoch = chain.rosters.len() as u32;
        let last = chain.rosters.last().ok_or(HealthProblem::Unreadable)?;
        let mine = last.member(me).ok_or(HealthProblem::NotAllowed)?;
        let my_key = self.identity.public().to_text();
        // A roster that names another key of mine is for a key that is gone.
        if mine.key != my_key {
            return Err(HealthProblem::KeyChanged);
        }
        let grant = vault
            .grant
            .as_ref()
            .filter(|_| mine.given)
            .ok_or(HealthProblem::NotAllowed)?;
        let sealed = URL_SAFE_NO_PAD
            .decode(grant)
            .map_err(|_| HealthProblem::Unreadable)?;
        let place = GrantPlace {
            vault: &vault.id,
            epoch,
            recipient: me,
        };
        let (code, key) =
            open_grant(&sealed, &place, &self.identity).map_err(|_| HealthProblem::Unreadable)?;
        let matches = |key: &VaultKey, epoch: u32, roster: &lafamilia_crypto::Roster| {
            key_check(key, code, &vault.id, epoch).is_ok_and(|check| check == roster.key_check)
        };
        if !matches(&key, epoch, last) {
            return Err(HealthProblem::Unreadable);
        }
        let area = HealthArea::from_code(code).ok_or(HealthProblem::Unreadable)?;
        let mut keys = BTreeMap::new();
        let mut at = epoch;
        let mut current = key;
        loop {
            keys.insert(at, current.clone());
            if at <= 1 {
                break;
            }
            // The box of epoch N holds the key of N - 1, which the roster
            // of N - 1 must vouch for. A box that is missing, does not
            // open or holds another key ends the chain: older entries stay
            // unreadable, and are counted when read.
            let Some(boxed) = vault.epochs[at as usize - 1].previous.as_ref() else {
                break;
            };
            let Ok(bytes) = URL_SAFE_NO_PAD.decode(boxed) else {
                break;
            };
            let Ok(older) = open_previous(&current, &vault.id, at, &bytes) else {
                break;
            };
            if !matches(&older, at - 1, &chain.rosters[at as usize - 2]) {
                break;
            }
            at -= 1;
            current = older;
        }
        let own = vault.person_id == me;
        Ok(Opened {
            area,
            keys,
            epoch,
            can_write: mine.manages
                && mine.given
                && (!own || trust::signed_by(&chain, me, &my_key)),
        })
    }

    /// What a vault says it is for, read from its grant without believing the
    /// vault: the grant must be this person's, for the newest roster, and
    /// its key must be the one that roster checks. For asking the person
    /// about a refused vault (`health_accept_keeper`), never for using it.
    pub(crate) fn area_of(&self, vault: &Vault, me: &str) -> Option<HealthArea> {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;

        let chain = trust::read(vault).ok()?;
        let epoch = chain.rosters.len() as u32;
        let last = chain.rosters.last()?;
        last.member(me)
            .filter(|mine| mine.given && mine.key == self.identity.public().to_text())?;
        let sealed = URL_SAFE_NO_PAD.decode(vault.grant.as_ref()?).ok()?;
        let place = GrantPlace {
            vault: &vault.id,
            epoch,
            recipient: me,
        };
        let (code, key) = open_grant(&sealed, &place, &self.identity).ok()?;
        (key_check(&key, code, &vault.id, epoch).ok()? == last.key_check)
            .then(|| HealthArea::from_code(code))?
    }

    pub(crate) fn opened(&self, vault: &str) -> Result<&Opened, HealthProblem> {
        match self.loaded.get(vault) {
            Some(Loaded {
                duplicate: Some(found),
                ..
            }) => Err(*found),
            _ => self.opened_raw(vault),
        }
    }

    /// What the vault gave this phone, also when it is a second vault of its
    /// area that is not used: for copying what it holds into the first.
    pub(crate) fn opened_raw(&self, vault: &str) -> Result<&Opened, HealthProblem> {
        match self.loaded.get(vault) {
            Some(Loaded { open: Ok(open), .. }) => Ok(open),
            Some(Loaded { open: Err(p), .. }) => Err(*p),
            None => Err(HealthProblem::NotAllowed),
        }
    }
}

/// The unlocked session and the code that a new phone is showing.
#[derive(Default)]
pub(crate) struct Live {
    pub session: Option<Session>,
    pub link: Option<Link>,
    /// The person agreed that the health records of somebody else may be
    /// wiped by the next sign-in. Used once; memory only.
    pub allow_wipe: bool,
    /// When the app last left the screen (milliseconds), until it is back.
    pub left_ms: Option<i64>,
}

pub(crate) struct Link {
    pub offer: LinkOffer,
    pub started: Instant,
}

/// How long a new phone waits for the old one.
pub(crate) const LINK_SECONDS: u64 = lafamilia_api::KEY_LINK_SECONDS;

/// Proof that the order lock is held: whatever fetches a listing, or builds
/// a change of members, takes it as an argument.
pub(crate) struct Listing<'a> {
    _guard: async_lock::MutexGuard<'a, ()>,
}

/// What is ended when a sign-in ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The person signed out or forgot the server: everything goes.
    Voluntary,
    /// The sign-in ended by itself, or another server was chosen. The
    /// phone only locks: the identity, the remembered keys, the vaults with
    /// the edits that were not sent and the preferences stay. Otherwise an
    /// expired session could cost the only key and the person's entries, and
    /// a hostile server could make a phone trust a new key at first sight by
    /// answering 401.
    Involuntary,
}

impl Core {
    pub(crate) fn live(&self) -> MutexGuard<'_, Live> {
        self.health
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Waits for the order lock (see the module's docs).
    pub(crate) async fn hold_listing(&self) -> Listing<'_> {
        Listing {
            _guard: self.listing.lock().await,
        }
    }

    /// Ends the health part of a sign-in: locks, and removes what `ending`
    /// says.
    pub(crate) fn end_health(&self, ending: Ending) -> Result<(), CoreError> {
        *self.live() = Live::default();
        if ending == Ending::Voluntary {
            for space in self.local.vault_spaces() {
                self.local.forget_space(&space)?;
            }
            self.local.set_vaults(HashSet::new(), HashSet::new());
            for key in [
                KEY_KEYS,
                KEY_VAULTS,
                KEY_CONFIRMED,
                KEY_CHECK_READERS,
                KEY_PINS,
                KEY_PREFS,
            ] {
                self.local.remove(key)?;
            }
            self.secrets.remove(SECRET_IDENTITY.to_owned())?;
        }
        Ok(())
    }

    /// Removes everything of health, whoever it belonged to.
    pub(crate) fn wipe_health(&self) -> Result<(), CoreError> {
        self.end_health(Ending::Voluntary)
    }

    /// Called when somebody has signed in: another person than the one the
    /// health data on this phone belongs to must find none of it. It is not
    /// wiped unasked, though, as it may be the last copy and the only key (a
    /// server built anew gives the same person another id):
    /// [`CoreError::HealthOfOther`] is returned instead, until the person
    /// has agreed ([`Core::allow_health_wipe`]).
    pub(crate) fn health_signed_in(&self, account: &Account) -> Result<(), CoreError> {
        let pins = self.local.get::<Pins>(KEY_PINS)?;
        let belongs = pins.as_ref().map(|pins| pins.person.as_str());
        // An identity that cannot be read is nobody's: it is not removed here.
        let identity = keys::stored_person(self).ok().flatten();
        let others = |owner: Option<&str>| owner.is_some_and(|owner| owner != account.person_id);
        if others(belongs) || others(identity.as_deref()) {
            let allowed = std::mem::take(&mut self.live().allow_wipe);
            if !allowed {
                return Err(CoreError::HealthOfOther {
                    name: pins.map(|pins| pins.name).unwrap_or_default(),
                });
            }
            self.wipe_health()?;
        }
        Ok(())
    }

    /// The person's consent to wipe health records is used up or void: it
    /// lasts for one sign-in, sign-out or forgetting of the server.
    pub(crate) fn end_consent(&self) {
        self.live().allow_wipe = false;
    }

    /// Refuses what would wipe the health identity on this phone, whoever
    /// it belongs to, unless the person has just agreed.
    pub(crate) fn health_may_go(&self) -> Result<(), CoreError> {
        // An identity that cannot be read is still there: unknown counts as
        // held.
        let held = keys::stored_person(self).map_or(true, |person| person.is_some());
        if !held || std::mem::take(&mut self.live().allow_wipe) {
            return Ok(());
        }
        Err(CoreError::HealthOfOther {
            name: self
                .local
                .get::<Pins>(KEY_PINS)?
                .map(|pins| pins.name)
                .unwrap_or_default(),
        })
    }

    /// Remembers the signed-in person's name with their health records, to
    /// say whose they are if somebody else signs in on this phone later.
    pub(crate) fn health_note_name(&self, account: &Account) -> Result<(), CoreError> {
        let _live = self.live();
        let Some(mut pins) = self.local.get::<Pins>(KEY_PINS)? else {
            return Ok(());
        };
        if pins.person == account.person_id && pins.name != account.name {
            pins.name.clone_from(&account.name);
            self.local.set(KEY_PINS, &pins)?;
        }
        Ok(())
    }

    /// The signed-in person's id.
    pub(crate) fn me(&self) -> Result<String, CoreError> {
        self.local
            .get::<Account>(crate::KEY_ACCOUNT)?
            .map(|account| account.person_id)
            .ok_or(CoreError::SignInRequired)
    }

    pub(crate) fn stored(&self) -> Result<Stored, CoreError> {
        let account = self
            .local
            .get::<Account>(crate::KEY_ACCOUNT)?
            .ok_or(CoreError::SignInRequired)?;
        let person = account.person_id;
        let mut pins = self.local.get::<Pins>(KEY_PINS)?.unwrap_or_default();
        if pins.person != person {
            // Not this person's: nothing remembered applies.
            pins = Pins {
                person: person.clone(),
                ..Pins::default()
            };
        }
        pins.name = account.name;
        pins.household = self
            .households()?
            .into_iter()
            .flat_map(|household| household.members)
            .map(|member| (member.person_id, member.name))
            .collect();
        Ok(Stored {
            person,
            keys: self.local.get::<Keys>(KEY_KEYS)?,
            kept: self.local.get::<Vec<Kept>>(KEY_VAULTS)?.unwrap_or_default(),
            pins,
        })
    }

    /// What is stored, read without a step: for what only looks.
    pub(crate) fn peek(&self) -> Result<Stored, CoreError> {
        let _live = self.live();
        self.stored()
    }

    /// The one place where keys, pins and kept vaults are read, changed and
    /// written: under the `live` lock, so that no other step can overwrite
    /// what this one changed. What `f` changed is kept if it succeeds, the
    /// pins first.
    pub(crate) fn health_step<T>(
        &self,
        f: impl FnOnce(&mut Live, &mut Stored) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut live = self.live();
        let mut stored = self.stored()?;
        let before = (
            stored.pins.clone(),
            stored.kept.clone(),
            stored.keys.clone(),
        );
        let out = f(&mut live, &mut stored)?;
        if stored.pins != before.0 {
            self.local.set(KEY_PINS, &stored.pins)?;
        }
        if stored.kept != before.1 {
            self.local.set(KEY_VAULTS, &stored.kept)?;
            self.local.set_vaults(
                stored.kept.iter().map(|k| k.vault.id.clone()).collect(),
                keeping(&stored.kept, &stored.pins),
            );
        }
        if stored.keys != before.2 {
            match &stored.keys {
                Some(keys) => self.local.set(KEY_KEYS, keys)?,
                None => self.local.remove(KEY_KEYS)?,
            }
        }
        Ok(out)
    }

    /// Runs `f` with the unlocked session and what is stored, once the
    /// session has opened the vaults that were kept. Whatever `f` changes in
    /// the pins or the kept vaults is stored.
    pub(crate) fn unlocked<T>(
        &self,
        f: impl FnOnce(&mut Session, &mut Stored) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        self.health_step(|live, stored| {
            let Some(session) = live.session.as_mut() else {
                return Err(problem(HealthProblem::Locked));
            };
            let mine = session.identity.public().to_text();
            if stored.mine() != Some(mine.as_str()) {
                // The server's key is another one: this phone's is of no use.
                live.session = None;
                return Err(problem(HealthProblem::KeyChanged));
            }
            if stored.pins.key.is_empty() {
                stored.pins.key = mine;
            }
            session.load(stored);
            f(session, stored)
        })
    }

    /// Whether the person is a child in one of their households.
    pub(crate) fn is_child(&self) -> Result<bool, CoreError> {
        Ok(self
            .households()?
            .iter()
            .any(|household| household.role == MemberRole::Child))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_look_alike_are_equal() {
        let ben = normal("Ben");
        for alike in [
            "Ben\u{200b}",
            "  BEN ",
            "B\u{feff}e\u{202e}n",
            "Ben\u{fe0f}",
            "Ｂｅｎ",
            "Be\u{301}n",
            "bén",
        ] {
            assert_eq!(normal(alike), ben, "{alike:?}");
        }
        assert_eq!(normal("Ben\u{3000}Hopper"), normal("ben hopper"));
        assert_eq!(normal("Ben\u{2003}\u{a0}Hopper"), normal("ben hopper"));
        assert_eq!(normal("STRASSE"), normal("Straße"));
        assert_ne!(normal("Ben"), normal("Bea"));
        assert_ne!(normal("Ben Hopper"), normal("BenHopper"));
    }

    #[test]
    fn a_memory_from_before_the_area_was_kept_still_reads() {
        // Also what an old phone hands over when another is linked.
        let old = r#"{"subject":"s","epoch":2,"digest":"d","keepers":{"a":"k"}}"#;
        let memory: VaultMemory = serde_json::from_str(old).unwrap();
        assert_eq!(memory.area, None);
        let now: VaultMemory = serde_json::from_str(
            r#"{"subject":"s","epoch":2,"digest":"d","keepers":{},"area":"Illness"}"#,
        )
        .unwrap();
        assert_eq!(now.area, Some(HealthArea::Illness));
    }

    fn pinned(names: &[(&str, &str)], household: &[(&str, &str)]) -> Pins {
        let mut pins = Pins {
            person: "me".to_owned(),
            ..Pins::default()
        };
        pins.household = household
            .iter()
            .map(|(id, name)| ((*id).to_owned(), (*name).to_owned()))
            .collect();
        for (id, name) in names {
            pins.pins.insert(
                (*id).to_owned(),
                Pin {
                    key: "k".to_owned(),
                    verified: false,
                    name: (*name).to_owned(),
                },
            );
        }
        pins
    }

    #[test]
    fn a_new_id_is_a_newcomer_while_somebody_pinned_is_gone() {
        let me = ("me", "Rosa");
        let there = pinned(&[("ben", "Ben")], &[me, ("ben", "Ben"), ("cy", "Cy")]);
        assert_eq!(there.trust("cy", Some("k2")), KeyTrust::New);
        let gone = pinned(&[("ben", "Ben")], &[me, ("cy", "Cy")]);
        assert_eq!(gone.trust("cy", Some("k2")), KeyTrust::Newcomer);
        assert_eq!(gone.trust("ben", Some("k")), KeyTrust::Changed);
        // The invisible character does not make the swapped one new.
        let swapped = pinned(&[("ben", "Ben")], &[me, ("x", "Ben\u{200b}")]);
        assert_eq!(swapped.trust("x", Some("k2")), KeyTrust::Changed);
    }
}
