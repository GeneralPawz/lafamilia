//! Health records, sealed on the phone (docs/health-vaults.md, sections 2
//! and 5, and ADR 8).
//!
//! The server holds only what is sealed: a person's public key, a box that
//! their recovery key opens, the grants that hand a vault's key to somebody,
//! and the records of a vault, one ciphertext per device. This module keeps
//! the secret that opens them, the keys of other people it has seen, and the
//! open vaults while the phone is unlocked.
//!
//! - `mod.rs`: what the app sees, the state, who is trusted, the session.
//! - `keys.rs`: the person's identity: set-up, recovery, a new phone.
//! - `vault.rs`: sealed records, sharing and rotation, and the sync of
//!   vaults.
//!
//! Nothing a vault holds, no key and no recovery text is ever part of a
//! `Debug` output, a log line or an error. A slot that does not open is
//! counted, never dropped silently, and nothing is ever written under a key
//! epoch lower than the highest one seen.

mod cycle;
mod fields;
mod fitness;
mod illness;
mod keys;
mod prefs;
mod vault;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::MutexGuard;
use std::time::Instant;

use lafamilia_api::{Keys, Vault, Vaults};
use lafamilia_crypto::{CryptoError, Identity, LinkOffer, PublicKey, VaultKey};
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
pub use prefs::HealthPrefs;
pub use vault::{VaultEntry, VaultHandle, VaultRead};

pub(crate) const KEY_KEYS: &str = "health_keys";
pub(crate) const KEY_VAULTS: &str = "health_vaults";
pub(crate) const KEY_PINS: &str = "health_pins";
pub(crate) const KEY_PREFS: &str = "health_prefs";
pub(crate) const KEY_CONFIRMED: &str = "health_recovery_confirmed";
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
    },
}

/// What a vault is for. The server cannot tell: the area is inside the
/// grant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum HealthArea {
    Fitness,
    Illness,
    Cycle,
    CycleForecast,
}

impl HealthArea {
    pub(crate) const ALL: [Self; 4] = [
        Self::Fitness,
        Self::Illness,
        Self::Cycle,
        Self::CycleForecast,
    ];

    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Fitness => 1,
            Self::Illness => 2,
            Self::Cycle => 3,
            Self::CycleForecast => 4,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    /// The server shows a vault at an older key epoch than it did before.
    WentBack,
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
            Self::WentBack => "the server went back to an older key",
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
}

/// Somebody a vault is shared with.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct VaultReader {
    pub person_id: String,
    pub name: String,
    pub trust: KeyTrust,
    /// The vault says they were given the key, but the key they hold now is
    /// not the one that was meant: share again.
    pub needs_reshare: bool,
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
    /// The union of whom the server lists as holders (to managers only) and
    /// whom the vault's own `reader` records name, without oneself.
    pub readers: Vec<VaultReader>,
    pub problem: Option<HealthProblem>,
    /// Entries of the vault that do not open here. They are skipped.
    pub unreadable: u32,
}

/// The keys of other people this phone remembers, and the highest key epoch
/// it has seen of each vault.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pins {
    /// Whose phone this is.
    pub person: String,
    #[serde(default)]
    pub pins: BTreeMap<String, Pin>,
    #[serde(default)]
    pub epochs: BTreeMap<String, u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Pin {
    pub key: String,
    pub verified: bool,
}

impl Pins {
    pub(crate) fn trust(&self, person: &str, server: Option<&str>) -> KeyTrust {
        match (server, self.pins.get(person)) {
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
        }
    }

    pub(crate) fn pin(&mut self, person: &str, key: &str, verified: bool) {
        self.pins.insert(
            person.to_owned(),
            Pin {
                key: key.to_owned(),
                verified,
            },
        );
    }

    /// Takes in what a phone that already has the keys remembered.
    pub(crate) fn absorb(&mut self, other: Pins) {
        for (person, pin) in other.pins {
            self.pins.entry(person).or_insert(pin);
        }
        for (vault, epoch) in other.epochs {
            let held = self.epochs.entry(vault).or_insert(0);
            *held = (*held).max(epoch);
        }
    }
}

/// The server's key of a person, as it last said.
pub(crate) fn server_key<'a>(keys: &'a Keys, person: &str) -> Option<&'a str> {
    keys.members
        .iter()
        .find(|member| member.person_id == person)
        .map(|member| member.public_key.as_str())
}

/// What the phone has stored of the server's answers and of whom it
/// trusts, read at the start of a step.
pub(crate) struct Stored {
    pub person: String,
    pub keys: Option<Keys>,
    pub vaults: Vec<Vault>,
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

    pub(crate) fn listed(&self, vault: &str) -> Option<&Vault> {
        self.vaults.iter().find(|listed| listed.id == vault)
    }
}

/// What a vault gave this phone: its area, and the keys of the epochs it
/// could reach, the current one and those below it that the chain of
/// previous boxes opened.
pub(crate) struct Opened {
    pub area: HealthArea,
    pub keys: BTreeMap<u32, VaultKey>,
}

struct Loaded {
    /// The listing this was made from; another listing is opened again.
    from: Vault,
    open: Result<Opened, HealthProblem>,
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

    /// Opens the grants of the listing that were not opened before.
    pub(crate) fn load(&mut self, stored: &mut Stored) {
        let Stored {
            vaults,
            keys,
            pins,
            person,
            ..
        } = stored;
        self.loaded
            .retain(|id, _| vaults.iter().any(|vault| vault.id == *id));
        for vault in vaults.iter() {
            if self.loaded.get(&vault.id).is_some_and(|l| l.from == *vault) {
                continue;
            }
            self.cache.retain(|(id, _), _| *id != vault.id);
            let open = self.open_vault(vault, keys.as_ref(), pins, person);
            self.loaded.insert(
                vault.id.clone(),
                Loaded {
                    from: vault.clone(),
                    open,
                },
            );
        }
    }

    fn open_vault(
        &self,
        vault: &Vault,
        keys: Option<&Keys>,
        pins: &mut Pins,
        me: &str,
    ) -> Result<Opened, HealthProblem> {
        use base64::Engine;
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use lafamilia_crypto::{GrantPlace, open_grant, open_previous};

        let grant = vault.grant.as_ref().ok_or(HealthProblem::NotAllowed)?;
        if vault.epoch == 0 {
            return Err(HealthProblem::Unreadable);
        }
        // A grant sealed to another key of mine is for a key that is gone.
        if grant.recipient_key != self.identity.public().to_text() {
            return Err(HealthProblem::KeyChanged);
        }
        let sender = if grant.sender_id == me {
            *self.identity.public()
        } else {
            let text = match pins.pins.get(&grant.sender_id) {
                Some(pin) => pin.key.clone(),
                // First sight of this person's key: remember it.
                None => {
                    let seen = keys
                        .and_then(|keys| server_key(keys, &grant.sender_id))
                        .ok_or(HealthProblem::NoKeys)?
                        .to_owned();
                    pins.pin(&grant.sender_id, &seen, false);
                    seen
                }
            };
            PublicKey::from_text(&text).map_err(|_| HealthProblem::Unreadable)?
        };
        let sealed = URL_SAFE_NO_PAD
            .decode(&grant.sealed)
            .map_err(|_| HealthProblem::Unreadable)?;
        let place = GrantPlace {
            vault: &vault.id,
            epoch: vault.epoch,
            subject: &vault.person_id,
            sender: &grant.sender_id,
            recipient: me,
        };
        let (code, key) = open_grant(&sealed, &place, &self.identity, &sender).map_err(|_| {
            // A sender who started over has a key that the one remembered
            // does not open.
            let server = keys.and_then(|keys| server_key(keys, &grant.sender_id));
            if grant.sender_id != me && pins.trust(&grant.sender_id, server) == KeyTrust::Changed {
                HealthProblem::KeyChanged
            } else {
                HealthProblem::Unreadable
            }
        })?;
        let area = HealthArea::from_code(code).ok_or(HealthProblem::Unreadable)?;
        let mut opened = BTreeMap::new();
        let mut epoch = vault.epoch;
        let mut current = key;
        loop {
            opened.insert(epoch, current.clone());
            if epoch <= 1 {
                break;
            }
            // The box of epoch N holds the key of N - 1. A box that is
            // missing or does not open ends the chain: older entries stay
            // unreadable, and are counted when read.
            let Some(boxed) = vault.previous.iter().find(|p| p.epoch == epoch) else {
                break;
            };
            let Ok(bytes) = URL_SAFE_NO_PAD.decode(&boxed.sealed) else {
                break;
            };
            let Ok(older) = open_previous(&current, &vault.id, epoch, &bytes) else {
                break;
            };
            epoch -= 1;
            current = older;
        }
        Ok(Opened { area, keys: opened })
    }

    pub(crate) fn opened(&self, vault: &str) -> Result<&Opened, HealthProblem> {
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
}

pub(crate) struct Link {
    pub offer: LinkOffer,
    pub started: Instant,
}

/// How long a new phone waits for the old one.
pub(crate) const LINK_SECONDS: u64 = lafamilia_api::KEY_LINK_SECONDS;

/// What is ended when a sign-in ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// The person signed out or forgot the server: everything goes.
    Voluntary,
    /// The sign-in ended by itself, or another server was chosen. The
    /// identity, the remembered keys and the preferences stay: otherwise an
    /// expired session could cost the only key, and a hostile server could
    /// make a phone trust a new key at first sight by answering 401.
    Involuntary,
}

impl Core {
    pub(crate) fn live(&self) -> MutexGuard<'_, Live> {
        self.health
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Ends the health part of a sign-in: locks, and removes what `ending`
    /// says.
    pub(crate) fn end_health(&self, ending: Ending) -> Result<(), CoreError> {
        *self.live() = Live::default();
        self.local.remove(KEY_KEYS)?;
        self.local.remove(KEY_VAULTS)?;
        self.local.remove(KEY_CONFIRMED)?;
        self.local.set_vaults(HashSet::new());
        if ending == Ending::Voluntary {
            self.local.remove(KEY_PINS)?;
            self.local.remove(KEY_PREFS)?;
            self.secrets.remove(SECRET_IDENTITY.to_owned())?;
        }
        Ok(())
    }

    /// Removes everything of health, whoever it belonged to.
    pub(crate) fn wipe_health(&self) -> Result<(), CoreError> {
        self.end_health(Ending::Voluntary)
    }

    /// Called when somebody has signed in: another person than the one the
    /// health data on this phone belongs to must find none of it.
    pub(crate) fn health_signed_in(&self, account: &Account) -> Result<(), CoreError> {
        let pins = self.local.get::<Pins>(KEY_PINS)?;
        let belongs = pins.as_ref().map(|pins| pins.person.as_str());
        // An identity that cannot be read is nobody's: it is not removed here.
        let identity = keys::stored_person(self).ok().flatten();
        let others = |owner: Option<&str>| owner.is_some_and(|owner| owner != account.person_id);
        if others(belongs) || others(identity.as_deref()) {
            self.wipe_health()?;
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
        let person = self.me()?;
        let mut pins = self.local.get::<Pins>(KEY_PINS)?.unwrap_or_default();
        if pins.person != person {
            // Not this person's: nothing remembered applies.
            pins = Pins {
                person: person.clone(),
                ..Pins::default()
            };
        }
        Ok(Stored {
            person,
            keys: self.local.get::<Keys>(KEY_KEYS)?,
            vaults: self
                .local
                .get::<Vaults>(KEY_VAULTS)?
                .map(|listing| listing.vaults)
                .unwrap_or_default(),
            pins,
        })
    }

    pub(crate) fn save_pins(&self, pins: &Pins) -> Result<(), CoreError> {
        self.local.set(KEY_PINS, pins)
    }

    /// Runs `f` with the unlocked session and what is stored, once the
    /// session has opened the grants of the latest listing. Remembered keys
    /// that `f` or the opening changed are kept.
    pub(crate) fn unlocked<T>(
        &self,
        f: impl FnOnce(&mut Session, &mut Stored) -> Result<T, CoreError>,
    ) -> Result<T, CoreError> {
        let mut stored = self.stored()?;
        let before = stored.pins.clone();
        let mut live = self.live();
        let Some(session) = live.session.as_mut() else {
            return Err(problem(HealthProblem::Locked));
        };
        if stored.mine() != Some(session.identity.public().to_text().as_str()) {
            // The server's key is another one: this phone's is of no use.
            live.session = None;
            return Err(problem(HealthProblem::KeyChanged));
        }
        session.load(&mut stored);
        let out = f(session, &mut stored);
        if stored.pins != before {
            self.save_pins(&stored.pins)?;
        }
        out
    }

    /// Whether the person is a child in one of their households.
    pub(crate) fn is_child(&self) -> Result<bool, CoreError> {
        Ok(self
            .households()?
            .iter()
            .any(|household| household.role == MemberRole::Child))
    }
}
