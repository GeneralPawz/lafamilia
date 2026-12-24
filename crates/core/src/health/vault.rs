//! Vaults: records sealed per device, sharing, rotation, and the sync.
//!
//! The server keeps, for each record of a vault, one ciphertext per device
//! (a "slot"). Inside a slot is the device's whole view of the record as a
//! `lafamilia_sync::Record`, with the stamps that decide a merge. Reading
//! opens every live slot and merges them; writing merges, applies the change
//! with one new stamp, and seals the result into this device's own slot.

use std::collections::{BTreeMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AddGrant, Keys, Member, NewGrant, NewManagedMember, NewVault, NewVaults, RotateVault, Vault,
    Vaults, family_paths, health_paths,
};
use lafamilia_crypto::{
    EntryPlace, GrantPlace, Identity, PublicKey, VaultKey, Zeroizing, entry_epoch, open_entry,
    seal_entry, seal_grant, seal_previous,
};
use lafamilia_sync::{Change, Record, Stamp};
use serde_json::Value;

use super::{
    HealthArea, HealthProblem, HealthVault, KEY_KEYS, KEY_VAULTS, KeyTrust, Pins, Session, Stored,
    VaultReader, crypto, problem,
};
use crate::family::{SEALED, now_millis};
use crate::{Core, CoreError, MemberRole, SyncSummary};

/// One record of a vault, as the merge of what its slots hold.
#[derive(Clone, PartialEq, Eq)]
pub struct VaultEntry {
    pub id: String,
    pub fields: BTreeMap<String, Value>,
}

// What is in a vault is never printed.
impl std::fmt::Debug for VaultEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "VaultEntry({}, {} fields)", self.id, self.fields.len())
    }
}

/// What a vault holds, and how many slots did not open.
#[derive(Clone, PartialEq, Eq)]
pub struct VaultRead {
    pub records: Vec<VaultEntry>,
    /// Slots that did not open here. They are left out and counted.
    pub unreadable: u32,
}

impl std::fmt::Debug for VaultRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "VaultRead({} records, {} unreadable)",
            self.records.len(),
            self.unreadable
        )
    }
}

/// A vault of a person and an area, found through the grants that opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultHandle {
    pub id: String,
    pub person: String,
    pub area: HealthArea,
    pub epoch: u32,
    pub can_write: bool,
}

/// A vault's id and a record's: 32 lowercase hex characters.
fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn valid_field(name: &str) -> Result<(), CoreError> {
    if name.is_empty() || name.len() > 64 || name.chars().any(char::is_control) {
        return Err(CoreError::Invalid {
            reason: "a field name has 1 to 64 characters".to_owned(),
        });
    }
    Ok(())
}

fn open_slot(
    keys: &BTreeMap<u32, VaultKey>,
    vault: &str,
    record: &str,
    slot: &str,
    value: &Value,
    stamp: Stamp,
) -> Option<Record> {
    let bytes = URL_SAFE_NO_PAD.decode(value.as_str()?).ok()?;
    let epoch = entry_epoch(&bytes).ok()?;
    let key = keys.get(&epoch)?;
    let place = EntryPlace {
        vault,
        record,
        slot,
        epoch,
    };
    let plain = open_entry(key, &place, &bytes).ok()?;
    let inner = serde_json::from_slice::<Record>(&plain).ok()?;
    // The server stamps what it passes on; old content under a new stamp
    // is not this slot's latest edit.
    (inner.latest() == Some(stamp)).then_some(inner)
}

impl Session {
    /// A record as the merge of its slots, and how many slots did not
    /// open. Reused while no field of the outer record, nor its deletion,
    /// has another stamp.
    pub(crate) fn read(
        &mut self,
        vault: &str,
        record: &str,
        outer: &Record,
    ) -> Result<(Record, u32), HealthProblem> {
        let versions = outer.versions();
        let at = (vault.to_owned(), record.to_owned());
        if let Some(cached) = self.cache.get(&at)
            && cached.versions == versions
        {
            return Ok((cached.record.clone(), cached.unreadable));
        }
        let keys = &self.opened(vault)?.keys;
        let mut merged = Record::default();
        let mut unreadable = 0;
        for (slot, value, stamp) in outer.live_at() {
            match open_slot(keys, vault, record, slot, value, stamp) {
                Some(inner) => merged.merge(&inner),
                None => unreadable += 1,
            }
        }
        self.cache.insert(
            at,
            super::Cached {
                versions,
                record: merged.clone(),
                unreadable,
            },
        );
        Ok((merged, unreadable))
    }

    /// Whether this device's own slot of a record, if there is one, opens.
    fn own_slot_opens(&self, vault: &str, record: &str, slot: &str, outer: &Record) -> bool {
        let Ok(opened) = self.opened(vault) else {
            return false;
        };
        outer
            .live_at()
            .find(|(name, _, _)| *name == slot)
            .is_none_or(|(_, value, stamp)| {
                open_slot(&opened.keys, vault, record, slot, value, stamp).is_some()
            })
    }

    /// The key to write a vault with, and its epoch: refused when the vault
    /// is not this person's to write, cannot be opened, or the server shows
    /// an epoch below the highest one seen.
    pub(crate) fn writable(
        &self,
        stored: &Stored,
        vault: &str,
    ) -> Result<(VaultKey, u32), CoreError> {
        let listed = stored
            .listed(vault)
            .ok_or_else(|| problem(HealthProblem::NotAllowed))?;
        if listed.epoch < stored.pins.epochs.get(vault).copied().unwrap_or(0) {
            return Err(problem(HealthProblem::WentBack));
        }
        let opened = self.opened(vault).map_err(problem)?;
        if !listed.may_write {
            return Err(problem(HealthProblem::NotAllowed));
        }
        let key = opened
            .keys
            .get(&listed.epoch)
            .ok_or_else(|| problem(HealthProblem::Unreadable))?;
        Ok((key.clone(), listed.epoch))
    }

    /// Opens the grants again against what is remembered now.
    pub(crate) fn reset(&mut self) {
        self.loaded.clear();
        self.cache.clear();
    }
}

fn find_vault(
    session: &Session,
    stored: &Stored,
    person: &str,
    area: HealthArea,
) -> Result<VaultHandle, CoreError> {
    stored
        .vaults
        .iter()
        .find_map(|listed| {
            if listed.person_id != person {
                return None;
            }
            let opened = session.opened(&listed.id).ok()?;
            (opened.area == area).then(|| VaultHandle {
                id: listed.id.clone(),
                person: person.to_owned(),
                area,
                epoch: listed.epoch,
                can_write: listed.may_write,
            })
        })
        .ok_or_else(|| problem(HealthProblem::NotAllowed))
}

/// The people of the person's households, by id.
fn names(core: &Core) -> Result<BTreeMap<String, String>, CoreError> {
    Ok(core
        .households()?
        .into_iter()
        .flat_map(|household| household.members)
        .map(|member| (member.person_id, member.name))
        .collect())
}

fn vault_path(vault: &str, suffix: &str) -> String {
    format!("{}/{vault}{suffix}", health_paths::VAULTS)
}

impl Core {
    // --- the server's listing ------------------------------------------------

    /// Reads the server's keys and vaults and keeps them.
    pub(crate) async fn fetch_health(&self) -> Result<(), CoreError> {
        let keys = self.fetch_keys().await?;
        let vaults: Vaults = self.call("GET", health_paths::VAULTS, None::<&()>).await?;
        self.store_listing(keys, vaults)
    }

    /// Keeps a listing: the highest epoch of every vault, and which spaces
    /// are vaults. A vault that left the listing is forgotten, unless it is
    /// the person's own and has edits that were not sent.
    pub(crate) fn store_listing(&self, keys: Keys, vaults: Vaults) -> Result<(), CoreError> {
        let person = self.me()?;
        // A hostile server could name a household's space as a vault.
        let spaces: HashSet<String> = self
            .local
            .get::<Vec<lafamilia_api::Household>>(crate::family::KEY_HOUSEHOLDS)?
            .unwrap_or_default()
            .into_iter()
            .flat_map(|household| household.spaces)
            .map(|space| space.id)
            .collect();
        let mut seen = HashSet::new();
        let vaults: Vec<Vault> = vaults
            .vaults
            .into_iter()
            .filter(|vault| {
                is_id(&vault.id) && !spaces.contains(&vault.id) && seen.insert(vault.id.clone())
            })
            .collect();
        let mut pins = self.local.get::<Pins>(super::KEY_PINS)?.unwrap_or_default();
        if pins.person != person {
            pins = Pins {
                person: person.clone(),
                ..Pins::default()
            };
        }
        for vault in &vaults {
            let high = pins.epochs.entry(vault.id.clone()).or_insert(0);
            *high = (*high).max(vault.epoch);
        }
        self.save_pins(&pins)?;
        let before = self
            .local
            .get::<Vaults>(KEY_VAULTS)?
            .map(|listing| listing.vaults)
            .unwrap_or_default();
        let mut vaults = vaults;
        for gone in before {
            if seen.contains(&gone.id) {
                continue;
            }
            if gone.person_id == person && !self.local.outbox(&gone.id, 1)?.0.is_empty() {
                // The person's own, with edits that were not sent: kept for
                // the day it is listed again. Nothing can be sent to it, and
                // nothing else may be written to it, meanwhile.
                vaults.push(Vault {
                    grant: None,
                    holders: Vec::new(),
                    may_write: false,
                    ..gone
                });
            } else {
                self.local.forget_space(&gone.id)?;
            }
        }
        let spaces: HashSet<String> = vaults.iter().map(|vault| vault.id.clone()).collect();
        self.local.set(KEY_KEYS, &keys)?;
        self.local.set(KEY_VAULTS, &Vaults { vaults })?;
        self.local.set_vaults(spaces);
        Ok(())
    }

    // --- making vaults and keeping grants ------------------------------------

    /// Makes the four vaults of `subject`, in random order, each opened by
    /// a grant to the person and to every one of `guardians`. The stored
    /// listing must be fresh: the server refuses a batch for a person who
    /// has other vaults than the caller knows.
    pub(crate) async fn vault_create(
        &self,
        identity: &Identity,
        subject: &str,
        guardians: &[String],
    ) -> Result<(), CoreError> {
        let mut stored = self.stored()?;
        let me = stored.person.clone();
        let known = stored
            .vaults
            .iter()
            .filter(|vault| vault.person_id == subject)
            .count() as u32;
        let mut recipients = vec![(me.clone(), *identity.public())];
        for guardian in guardians {
            if recipients.iter().all(|(person, _)| person != guardian) {
                let key = share_key(&mut stored, guardian)?;
                recipients.push((guardian.clone(), key));
            }
        }
        self.save_pins(&stored.pins)?;
        let mut areas = HealthArea::ALL;
        shuffle(&mut areas)?;
        let mut made = Vec::new();
        for area in areas {
            let id = self.new_record_id()?;
            let key = VaultKey::generate().map_err(crypto)?;
            let mut grants = Vec::new();
            for (person, public) in &recipients {
                let place = GrantPlace {
                    vault: &id,
                    epoch: 1,
                    subject,
                    sender: &me,
                    recipient: person,
                };
                let sealed =
                    seal_grant(&key, area.code(), &place, identity, public).map_err(crypto)?;
                grants.push(NewGrant {
                    person_id: person.clone(),
                    recipient_key: public.to_text(),
                    sealed: URL_SAFE_NO_PAD.encode(sealed),
                });
            }
            made.push(NewVault { id, grants });
        }
        let body = NewVaults {
            person_id: subject.to_owned(),
            known,
            vaults: made,
        };
        let _: Vaults = self.call("POST", health_paths::VAULTS, Some(&body)).await?;
        self.fetch_health().await
    }

    /// A vault shared with this person by somebody else is sealed to this
    /// person's own key as well, so that recovering later does not depend
    /// on the sender's key still being the same.
    pub(crate) async fn adopt_grants(&self) -> Result<(), CoreError> {
        let posts = self.unlocked(|session, stored| {
            let mut posts = Vec::new();
            for listed in &stored.vaults {
                let (Some(grant), Ok(opened)) = (&listed.grant, session.opened(&listed.id)) else {
                    continue;
                };
                let high = stored.pins.epochs.get(&listed.id).copied().unwrap_or(0);
                if grant.sender_id == stored.person || listed.epoch < high {
                    continue;
                }
                let Some(key) = opened.keys.get(&listed.epoch) else {
                    continue;
                };
                let mine = *session.identity.public();
                let place = GrantPlace {
                    vault: &listed.id,
                    epoch: listed.epoch,
                    subject: &listed.person_id,
                    sender: &stored.person,
                    recipient: &stored.person,
                };
                let sealed = seal_grant(key, opened.area.code(), &place, &session.identity, &mine)
                    .map_err(crypto)?;
                posts.push((
                    vault_path(&listed.id, health_paths::GRANTS_SUFFIX),
                    AddGrant {
                        epoch: listed.epoch,
                        grant: NewGrant {
                            person_id: stored.person.clone(),
                            recipient_key: mine.to_text(),
                            sealed: URL_SAFE_NO_PAD.encode(sealed),
                        },
                    },
                ));
            }
            Ok(posts)
        })?;
        if posts.is_empty() {
            return Ok(());
        }
        let mut first = None;
        for (path, body) in posts {
            if let Err(error) = self.call::<_, Vault>("POST", &path, Some(&body)).await {
                first.get_or_insert(error);
            }
        }
        self.fetch_health().await?;
        first.map_or(Ok(()), Err)
    }

    /// Makes the person's vaults if the server has none of them: set-up
    /// can be cut off between the keys and the vaults.
    pub(crate) async fn make_missing_vaults(&self) -> Result<(), CoreError> {
        let (identity, person, none) = self.unlocked(|session, stored| {
            let none = !stored.vaults.iter().any(|v| v.person_id == stored.person);
            Ok((session.identity.clone(), stored.person.clone(), none))
        })?;
        if !none || self.is_child()? {
            return Ok(());
        }
        match self.vault_create(&identity, &person, &[]).await {
            // Another phone was quicker.
            Err(CoreError::Server {
                status: 409, code, ..
            }) if code == "vaults_exist" => self.fetch_health().await,
            other => other,
        }
    }

    // --- records -------------------------------------------------------------

    /// Everything a vault holds, as far as it opens.
    pub(crate) fn read_all(
        &self,
        session: &mut Session,
        vault: &str,
    ) -> Result<VaultRead, CoreError> {
        session.opened(vault).map_err(problem)?;
        let mut records = Vec::new();
        let mut unreadable = 0;
        for (id, outer) in self.local.records(vault)? {
            let (inner, bad) = session.read(vault, &id, &outer).map_err(problem)?;
            unreadable += bad;
            let fields: BTreeMap<String, Value> = inner
                .live()
                .map(|(name, value)| (name.to_owned(), value.clone()))
                .collect();
            if !fields.is_empty() {
                records.push(VaultEntry { id, fields });
            }
        }
        Ok(VaultRead {
            records,
            unreadable,
        })
    }

    /// Sets fields of a record of a vault: merges what the slots hold,
    /// applies the fields with one new stamp and seals the whole into this
    /// device's own slot. Refused if that slot does not open.
    pub(crate) fn seal_put(
        &self,
        session: &mut Session,
        stored: &Stored,
        vault: &str,
        record: &str,
        fields: Vec<(String, Value)>,
    ) -> Result<(), CoreError> {
        if !is_id(record) {
            return Err(CoreError::Invalid {
                reason: "a record's id is 32 lowercase hex characters".to_owned(),
            });
        }
        if fields.is_empty() {
            return Ok(());
        }
        for (name, _) in &fields {
            valid_field(name)?;
        }
        let (key, epoch) = session.writable(stored, vault)?;
        self.local
            .edit_with(vault, record, now_millis(), |stamp, outer| {
                let slot = format!("{:016x}", stamp.device);
                if !session.own_slot_opens(vault, record, &slot, outer) {
                    // What cannot be read is never overwritten.
                    return Err(problem(HealthProblem::Unreadable));
                }
                let (mut merged, _) = session.read(vault, record, outer).map_err(problem)?;
                for (field, value) in fields {
                    merged.apply(stamp, &Change::Set { field, value });
                }
                let plain = Zeroizing::new(serde_json::to_vec(&merged).map_err(|_| {
                    CoreError::Invalid {
                        reason: "the record cannot be sealed".to_owned(),
                    }
                })?);
                let place = EntryPlace {
                    vault,
                    record,
                    slot: &slot,
                    epoch,
                };
                let sealed = seal_entry(&key, &place, &plain).map_err(crypto)?;
                Ok(Change::Set {
                    field: slot,
                    value: Value::String(URL_SAFE_NO_PAD.encode(sealed)),
                })
            })
    }

    /// Deletes a record of a vault, for every device.
    pub(crate) fn seal_remove(
        &self,
        session: &Session,
        stored: &Stored,
        vault: &str,
        record: &str,
    ) -> Result<(), CoreError> {
        if !is_id(record) {
            return Err(CoreError::Invalid {
                reason: "a record's id is 32 lowercase hex characters".to_owned(),
            });
        }
        session.writable(stored, vault)?;
        self.local
            .edit_with(vault, record, now_millis(), |_, _| Ok(Change::Delete))
    }

    /// Writes (or updates) the `reader` record that says `person` was given
    /// the key `key`.
    fn put_reader(
        &self,
        session: &mut Session,
        stored: &Stored,
        vault: &str,
        person: &str,
        key: &str,
    ) -> Result<(), CoreError> {
        let read = self.read_all(session, vault)?;
        let id = match readers(&read).find(|(_, who, _)| *who == person) {
            Some((id, _, _)) => id.to_owned(),
            None => self.new_record_id()?,
        };
        let fields = vec![
            ("kind".to_owned(), Value::from("reader")),
            ("person".to_owned(), Value::from(person)),
            ("key".to_owned(), Value::from(key)),
            ("since".to_owned(), Value::from(now_millis())),
        ];
        self.seal_put(session, stored, vault, &id, fields)
    }

    // --- the sync --------------------------------------------------------------

    /// Syncs every vault the person holds a grant to. One vault's error does
    /// not stop the others; the first is returned at the end.
    pub(crate) async fn sync_vaults(&self, summary: &mut SyncSummary) -> Result<(), CoreError> {
        let known = self
            .local
            .get::<Keys>(KEY_KEYS)?
            .is_some_and(|keys| keys.mine.is_some());
        if !known {
            return Ok(());
        }
        self.fetch_health().await?;
        let held: Vec<String> = self
            .stored()?
            .vaults
            .into_iter()
            .filter(|vault| vault.grant.is_some())
            .map(|vault| vault.id)
            .collect();
        let mut first = None;
        for vault in held {
            if let Err(error) = self.sync_space(&vault, summary, SEALED).await {
                let stop = matches!(error, CoreError::Offline { .. } | CoreError::SignInRequired);
                first.get_or_insert(error);
                if stop {
                    break;
                }
            }
        }
        first.map_or(Ok(()), Err)
    }
}

/// The `reader` records of a read: record id, person and key.
fn readers(read: &VaultRead) -> impl Iterator<Item = (&str, &str, &str)> {
    read.records.iter().filter_map(|entry| {
        let text = |name: &str| entry.fields.get(name).and_then(Value::as_str);
        (text("kind") == Some("reader")).then_some(())?;
        Some((entry.id.as_str(), text("person")?, text("key")?))
    })
}

/// The key to give somebody: refused when the server's key is not the one
/// remembered or there is none; remembered now if it is the first seen.
fn share_key(stored: &mut Stored, person: &str) -> Result<PublicKey, CoreError> {
    let server = match stored.trust(person) {
        KeyTrust::NoKeys => return Err(problem(HealthProblem::NoKeys)),
        KeyTrust::Changed => return Err(problem(HealthProblem::KeyChanged)),
        KeyTrust::New => {
            let key = stored
                .server_key(person)
                .ok_or_else(|| problem(HealthProblem::NoKeys))?
                .to_owned();
            stored.pins.pin(person, &key, false);
            key
        }
        KeyTrust::Unverified | KeyTrust::Verified => stored
            .server_key(person)
            .ok_or_else(|| problem(HealthProblem::NoKeys))?
            .to_owned(),
    };
    PublicKey::from_text(&server).map_err(|_| problem(HealthProblem::Unreadable))
}

fn shuffle<T>(items: &mut [T]) -> Result<(), CoreError> {
    for i in (1..items.len()).rev() {
        let mut bytes = [0u8; 4];
        getrandom::fill(&mut bytes).map_err(|e| CoreError::Storage {
            reason: format!("no source of randomness: {e}"),
        })?;
        items.swap(i, u32::from_le_bytes(bytes) as usize % (i + 1));
    }
    Ok(())
}

impl Core {
    /// Finds the vault of a person and an area among those this phone has
    /// opened.
    #[doc(hidden)]
    pub fn vault_of(&self, person: &str, area: HealthArea) -> Result<VaultHandle, CoreError> {
        self.unlocked(|session, stored| find_vault(session, stored, person, area))
    }

    /// What a vault holds, as far as it opens here.
    #[doc(hidden)]
    pub fn vault_records(&self, vault: &VaultHandle) -> Result<VaultRead, CoreError> {
        self.unlocked(|session, _| self.read_all(session, &vault.id))
    }

    /// Sets fields of a record of a vault. The record's id is 32 lowercase
    /// hex, as `new_record_id` makes.
    #[doc(hidden)]
    pub fn vault_put(
        &self,
        vault: &VaultHandle,
        record: &str,
        fields: Vec<(String, Value)>,
    ) -> Result<(), CoreError> {
        self.unlocked(|session, stored| self.seal_put(session, stored, &vault.id, record, fields))
    }

    /// Deletes a record of a vault.
    #[doc(hidden)]
    pub fn vault_delete(&self, vault: &VaultHandle, record: &str) -> Result<(), CoreError> {
        self.unlocked(|session, stored| self.seal_remove(session, stored, &vault.id, record))
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The vaults this phone knows of, with whom they are shared. Needs the
    /// phone unlocked: what a vault is for is inside its grant.
    pub fn health_vaults(&self) -> Result<Vec<HealthVault>, CoreError> {
        let names = names(self)?;
        let name = |person: &str| {
            names
                .get(person)
                .cloned()
                .unwrap_or_else(|| person.to_owned())
        };
        self.unlocked(|session, stored| {
            let mut out = Vec::new();
            for listed in stored.vaults.clone() {
                let high = stored.pins.epochs.get(&listed.id).copied().unwrap_or(0);
                let went_back = listed.epoch < high;
                let (area, mut found) = match session.opened(&listed.id) {
                    Ok(opened) => (Some(opened.area), None),
                    Err(error) => (None, Some(error)),
                };
                let mut unreadable = 0;
                let mut people: BTreeMap<String, (Option<String>, Option<String>)> =
                    BTreeMap::new();
                if area.is_some() {
                    let read = self.read_all(session, &listed.id)?;
                    unreadable = read.unreadable;
                    for (_, person, key) in readers(&read) {
                        people.entry(person.to_owned()).or_default().0 = Some(key.to_owned());
                    }
                }
                for holder in &listed.holders {
                    people.entry(holder.person_id.clone()).or_default().1 =
                        Some(holder.recipient_key.clone());
                }
                people.remove(&stored.person);
                if went_back {
                    found = Some(HealthProblem::WentBack);
                } else if found.is_none() && unreadable > 0 {
                    found = Some(HealthProblem::Unreadable);
                }
                out.push(HealthVault {
                    person_id: listed.person_id.clone(),
                    name: name(&listed.person_id),
                    area,
                    can_write: listed.may_write && area.is_some() && !went_back,
                    readers: people
                        .into_iter()
                        .map(|(person, (recorded, held))| {
                            let server = stored.server_key(&person);
                            let pinned = stored.pins.pins.get(&person).map(|pin| pin.key.as_str());
                            let needs_reshare = recorded.as_deref().is_some_and(|key| {
                                server != Some(key)
                                    || pinned != Some(key)
                                    || (listed.may_write && held.as_deref() != Some(key))
                            });
                            VaultReader {
                                name: name(&person),
                                trust: stored.trust(&person),
                                person_id: person,
                                needs_reshare,
                            }
                        })
                        .collect(),
                    problem: found,
                    unreadable,
                });
            }
            Ok(out)
        })
    }

    /// Gives somebody the key to a vault: a grant for the current epoch,
    /// then a `reader` record in the vault. Refused when their key is not
    /// the one remembered (`KeyChanged`) or there is none (`NoKeys`).
    pub async fn health_share(
        &self,
        person: String,
        area: HealthArea,
        with: String,
    ) -> Result<(), CoreError> {
        let (id, epoch, grant, key) = self.unlocked(|session, stored| {
            if with == stored.person {
                return Err(CoreError::Invalid {
                    reason: "a vault is shared with somebody else".to_owned(),
                });
            }
            let handle = find_vault(session, stored, &person, area)?;
            let (vault_key, epoch) = session.writable(stored, &handle.id)?;
            let theirs = share_key(stored, &with)?;
            let place = GrantPlace {
                vault: &handle.id,
                epoch,
                subject: &person,
                sender: &stored.person,
                recipient: &with,
            };
            let sealed = seal_grant(&vault_key, area.code(), &place, &session.identity, &theirs)
                .map_err(crypto)?;
            Ok((
                handle.id,
                epoch,
                NewGrant {
                    person_id: with.clone(),
                    recipient_key: theirs.to_text(),
                    sealed: URL_SAFE_NO_PAD.encode(sealed),
                },
                theirs.to_text(),
            ))
        })?;
        let _: Vault = self
            .call(
                "POST",
                &vault_path(&id, health_paths::GRANTS_SUFFIX),
                Some(&AddGrant { epoch, grant }),
            )
            .await?;
        self.fetch_health().await?;
        self.unlocked(|session, stored| self.put_reader(session, stored, &id, &with, &key))?;
        if area == HealthArea::CycleForecast {
            // What a partner is shared exists from the first moment.
            self.publish_forecast(&person)?;
        }
        Ok(())
    }

    /// Takes the key from somebody: the `reader` record goes first, so that
    /// a crash can never give it again; then a new key, one epoch on, goes
    /// to the person and to every reader whose key is the one remembered.
    /// `409 epoch` means another phone rotated: the listing is read again
    /// and the person may try again.
    pub async fn health_unshare(
        &self,
        person: String,
        area: HealthArea,
        with: String,
    ) -> Result<(), CoreError> {
        let (id, rotation) = self.unlocked(|session, stored| {
            if with == stored.person {
                return Err(CoreError::Invalid {
                    reason: "a vault is taken from somebody else".to_owned(),
                });
            }
            let handle = find_vault(session, stored, &person, area)?;
            let (old, epoch) = session.writable(stored, &handle.id)?;
            let new_epoch = epoch.checked_add(1).ok_or_else(|| CoreError::Invalid {
                reason: "the vault's key cannot change again".to_owned(),
            })?;
            let read = self.read_all(session, &handle.id)?;
            for (record, who, _) in readers(&read) {
                if who == with {
                    self.seal_remove(session, stored, &handle.id, record)?;
                }
            }
            let new = VaultKey::generate().map_err(crypto)?;
            let previous = seal_previous(&new, &old, &handle.id, new_epoch).map_err(crypto)?;
            let mine = *session.identity.public();
            let mut recipients = vec![(stored.person.clone(), mine)];
            for (_, who, key) in readers(&read) {
                // The vault decides who is a reader, not the server. A key
                // that is not the one remembered and the server's gets no
                // key: it was not the one that was shared with.
                let eligible = who != with
                    && who != stored.person
                    && recipients.iter().all(|(person, _)| person != who)
                    && stored.pins.pins.get(who).is_some_and(|pin| pin.key == key)
                    && stored.server_key(who) == Some(key)
                    && self.shares_household(&person, who)?;
                if eligible && let Ok(public) = PublicKey::from_text(key) {
                    recipients.push((who.to_owned(), public));
                }
            }
            let mut grants = Vec::new();
            for (who, public) in &recipients {
                let place = GrantPlace {
                    vault: &handle.id,
                    epoch: new_epoch,
                    subject: &person,
                    sender: &stored.person,
                    recipient: who,
                };
                let sealed = seal_grant(&new, area.code(), &place, &session.identity, public)
                    .map_err(crypto)?;
                grants.push(NewGrant {
                    person_id: who.clone(),
                    recipient_key: public.to_text(),
                    sealed: URL_SAFE_NO_PAD.encode(sealed),
                });
            }
            Ok((
                handle.id,
                RotateVault {
                    epoch: new_epoch,
                    previous: URL_SAFE_NO_PAD.encode(previous),
                    grants,
                },
            ))
        })?;
        let sent: Result<Vault, CoreError> = self
            .call(
                "POST",
                &vault_path(&id, health_paths::ROTATE_SUFFIX),
                Some(&rotation),
            )
            .await;
        // The new key is used once the listing shows it, and not before.
        let refreshed = self.fetch_health().await;
        sent?;
        refreshed
    }

    /// Makes the vaults of a child, who has no phone or is not yet old
    /// enough to have their own: the person and the other `guardians` get
    /// the keys, and the vaults name them as readers.
    pub async fn health_set_up_child(
        &self,
        child: String,
        guardians: Vec<String>,
    ) -> Result<(), CoreError> {
        let me = self.me()?;
        let grown_up = |person: &str| {
            self.households().map(|households| {
                households.iter().any(|household| {
                    let role = |id: &str| {
                        household
                            .members
                            .iter()
                            .find(|member| member.person_id == id)
                            .map(|member| member.role)
                    };
                    role(&child) == Some(MemberRole::Child)
                        && matches!(role(person), Some(MemberRole::Admin | MemberRole::Adult))
                })
            })
        };
        for guardian in std::iter::once(&me).chain(&guardians) {
            if !grown_up(guardian)? {
                return Err(problem(HealthProblem::NotAllowed));
            }
        }
        self.fetch_health().await?;
        let identity = self.unlocked(|session, stored| {
            if stored.vaults.iter().any(|vault| vault.person_id == child) {
                return Err(problem(HealthProblem::AlreadySetUp));
            }
            Ok(session.identity.clone())
        })?;
        self.vault_create(&identity, &child, &guardians).await?;
        self.unlocked(|session, stored| {
            let made: Vec<String> = stored
                .vaults
                .iter()
                .filter(|vault| vault.person_id == child)
                .map(|vault| vault.id.clone())
                .collect();
            for vault in made {
                for guardian in &guardians {
                    if *guardian == stored.person {
                        continue;
                    }
                    let key = stored
                        .server_key(guardian)
                        .ok_or_else(|| problem(HealthProblem::NoKeys))?
                        .to_owned();
                    self.put_reader(session, stored, &vault, guardian, &key)?;
                }
            }
            Ok(())
        })
    }

    /// Erases a vault and everything in it, for everybody. Whoever manages
    /// it may.
    pub async fn health_delete_vault(
        &self,
        person: String,
        area: HealthArea,
    ) -> Result<(), CoreError> {
        let id = self.unlocked(|session, stored| {
            let handle = find_vault(session, stored, &person, area)?;
            if !handle.can_write {
                return Err(problem(HealthProblem::NotAllowed));
            }
            Ok(handle.id)
        })?;
        self.call_empty("DELETE", &vault_path(&id, "")).await?;
        // Edits that were not sent have nothing left to go to.
        self.local.forget_space(&id)?;
        self.fetch_health().await
    }

    /// Adds somebody without a phone of their own to a household: a child
    /// whose health records the household's grown-ups manage. An admin may.
    pub async fn add_managed_member(
        &self,
        household: String,
        name: String,
    ) -> Result<(), CoreError> {
        let path = format!(
            "{}{}",
            crate::family::household_path(&household)?,
            family_paths::MEMBERS_SUFFIX
        );
        let _: Member = self
            .call("POST", &path, Some(&NewManagedMember { name }))
            .await?;
        self.refresh_households().await?;
        Ok(())
    }
}

impl Core {
    /// Whether two people are in one household of this phone's person.
    fn shares_household(&self, a: &str, b: &str) -> Result<bool, CoreError> {
        Ok(self.households()?.iter().any(|household| {
            let has = |id: &str| household.members.iter().any(|m| m.person_id == id);
            has(a) && has(b)
        }))
    }
}
