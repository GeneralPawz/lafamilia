//! Vaults: records sealed per device, changing who may open a vault, and the
//! sync.
//!
//! The server keeps, for each record of a vault, one ciphertext per device
//! (a "slot"). Inside a slot is the device's whole view of the record as a
//! `lafamilia_sync::Record`, with the stamps that decide a merge. Reading
//! opens every live slot and merges them; writing merges, applies the change
//! with one new stamp, and seals the result into this device's own slot.
//!
//! Who may open a vault is its newest signed roster. Every change of members
//! is a new roster, a new key, and a grant for each member who is given it
//! (`change_members`); what is sent is also what the phone then believes,
//! once the server has said yes.

use std::collections::{BTreeMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AdvanceVault, Keys, Member, NewGrant, NewManagedMember, NewVault, NewVaults, Vault, VaultEpoch,
    Vaults, family_paths, health_paths,
};
use lafamilia_crypto::{
    EntryPlace, GrantPlace, Identity, PublicKey, Roster, RosterMember, VaultKey, Zeroizing,
    entry_epoch, key_check, open_entry, roster_digest, seal_entry, seal_grant, seal_previous,
};
use lafamilia_sync::{Change, Record, Stamp};
use serde_json::Value;

use super::trust::{self, Effect, is_id};
use super::{
    HealthArea, HealthProblem, HealthVault, KEY_KEYS, Kept, KeyTrust, Listing, Opened,
    REPAIRS_PER_DAY, Repairs, Session, Stored, VaultReader, VaultSigner, crypto, problem,
};
use crate::family::{SEALED, now_millis};
use crate::local::Resealing;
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
        let keys = &self.opened_raw(vault)?.keys;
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

    /// The key to write a vault with, and its epoch: the newest this phone
    /// knows. Refused when the vault is not this person's to write or cannot
    /// be opened. A vault the server shows in an older state is still
    /// written to; what is written waits.
    pub(crate) fn writable(
        &self,
        stored: &Stored,
        vault: &str,
    ) -> Result<(VaultKey, u32), CoreError> {
        stored
            .entry(vault)
            .ok_or_else(|| problem(HealthProblem::NotAllowed))?;
        let opened = self.opened(vault).map_err(problem)?;
        if !opened.can_write {
            return Err(problem(HealthProblem::NotAllowed));
        }
        let key = opened
            .keys
            .get(&opened.epoch)
            .ok_or_else(|| problem(HealthProblem::Unreadable))?;
        Ok((key.clone(), opened.epoch))
    }
}

/// The vault of a person and an area among those the session opened. One
/// this person may write comes first, then one with nothing wrong.
pub(super) fn find_vault(
    session: &Session,
    stored: &Stored,
    person: &str,
    area: HealthArea,
) -> Result<VaultHandle, CoreError> {
    stored
        .kept
        .iter()
        .filter(|kept| kept.vault.person_id == person)
        .filter_map(|kept| {
            let opened = session.opened(&kept.vault.id).ok()?;
            (opened.area == area).then_some((kept, opened))
        })
        .max_by_key(|(kept, opened)| (opened.can_write, kept.problem.is_none()))
        .map(|(kept, opened)| VaultHandle {
            id: kept.vault.id.clone(),
            person: person.to_owned(),
            area,
            epoch: opened.epoch,
            can_write: opened.can_write,
        })
        .ok_or_else(|| problem(HealthProblem::NotAllowed))
}

fn vault_path(vault: &str, suffix: &str) -> String {
    format!("{}/{vault}{suffix}", health_paths::VAULTS)
}

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// What to do to the members of a vault's newest roster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Members {
    /// Give somebody the key. Somebody who keeps the vault already goes on
    /// keeping it.
    Share(String),
    /// Take the key from somebody.
    Unshare(String),
    /// Somebody looks after the vault, too.
    AddKeeper(String),
    /// Nothing: a new key, and the epochs the server lost.
    Repair,
}

/// A change of members, ready to send, and what this phone believes once
/// the server has taken it.
struct Advance {
    body: AdvanceVault,
    entry: Vault,
    epoch: u32,
    digest: String,
    /// The server has lost the vault: the change is kept on the phone and
    /// goes with the chain when the vault is made again.
    local: bool,
}

/// The roster of a first epoch or the next one, signed, with the grants of
/// its given members.
struct Signed {
    epoch: VaultEpoch,
    digest: String,
    grants: Vec<NewGrant>,
}

fn sign_epoch(
    identity: &Identity,
    roster: &Roster,
    key: &VaultKey,
    area: HealthArea,
    before: Option<Vec<u8>>,
) -> Result<Signed, CoreError> {
    let (text, signature) = roster.sign(identity).map_err(crypto)?;
    let digest = roster_digest(&text).map_err(crypto)?;
    let mut grants = Vec::new();
    for member in roster.members.iter().filter(|member| member.given) {
        let place = GrantPlace {
            vault: &roster.vault,
            epoch: roster.epoch,
            recipient: &member.person,
        };
        let to = PublicKey::from_text(&member.key).map_err(crypto)?;
        let sealed = seal_grant(key, area.code(), &place, &to).map_err(crypto)?;
        grants.push(NewGrant {
            person_id: member.person.clone(),
            sealed: b64(&sealed),
        });
    }
    Ok(Signed {
        epoch: VaultEpoch {
            roster: text,
            signature,
            previous: before.map(|bytes| b64(&bytes)),
        },
        digest,
        grants,
    })
}

impl Core {
    // --- the server's listing ------------------------------------------------

    /// Reads the server's keys and vaults and keeps them.
    pub(crate) async fn fetch_health(&self, _listing: &Listing<'_>) -> Result<(), CoreError> {
        let keys = self.fetch_keys().await?;
        let vaults: Vaults = self.call("GET", health_paths::VAULTS, None::<&()>).await?;
        self.store_listing(keys, vaults)
    }

    /// Keeps a listing: what the phone accepts of it replaces what it held
    /// (see `trust::take_listing`).
    fn store_listing(&self, keys: Keys, vaults: Vaults) -> Result<(), CoreError> {
        // A hostile server could name a household's space as a vault.
        let spaces: HashSet<String> = self
            .local
            .get::<Vec<lafamilia_api::Household>>(crate::family::KEY_HOUSEHOLDS)?
            .unwrap_or_default()
            .into_iter()
            .flat_map(|household| household.spaces)
            .map(|space| space.id)
            .collect();
        self.health_step(|_, stored| {
            stored.keys = Some(keys);
            // Without the phone's own key nothing can be judged yet.
            if !stored.pins.key.is_empty() {
                let effects = trust::take_listing(stored, vaults.vaults, &spaces);
                self.apply(effects)?;
            }
            Ok(())
        })
    }

    pub(crate) fn apply(&self, effects: Vec<Effect>) -> Result<(), CoreError> {
        for effect in effects {
            match effect {
                Effect::Forget(space) => self.local.forget_space(&space)?,
                Effect::ResetCursor(space) => self.local.reset_cursor(&space)?,
            }
        }
        Ok(())
    }

    // --- making vaults ------------------------------------------------------

    /// Makes the vaults of `subject` for `areas`, in random order, each with
    /// a first roster signed by the person that names them and every one of
    /// `guardians` as keepers, and a grant for each. The vaults count on
    /// this phone once the server has said yes. Returns their ids.
    pub(crate) async fn vault_create(
        &self,
        listing: &Listing<'_>,
        subject: &str,
        guardians: &[String],
        areas: &[HealthArea],
    ) -> Result<Vec<String>, CoreError> {
        let own = subject == self.me()? && !self.is_child()?;
        let (body, entries) = self.unlocked(|session, stored| {
            self.build_vaults(session, stored, subject, guardians, areas, own)
        })?;
        self.post_empty(health_paths::VAULTS, &body).await?;
        let made = entries.iter().map(|(entry, _)| entry.id.clone()).collect();
        self.health_step(|_, stored| {
            for (entry, area) in entries {
                trust::judge(&entry, &mut stored.pins).map_err(problem)?;
                stored.kept.retain(|kept| kept.vault.id != entry.id);
                stored.kept.push(Kept::made(entry, Some(area)));
            }
            Ok(())
        })?;
        self.fetch_health(listing).await?;
        Ok(made)
    }

    fn build_vaults(
        &self,
        session: &Session,
        stored: &mut Stored,
        subject: &str,
        guardians: &[String],
        areas: &[HealthArea],
        own: bool,
    ) -> Result<(NewVaults, Vec<(Vault, HealthArea)>), CoreError> {
        let me = stored.person.clone();
        let known = known_count(self, stored, subject, own);
        let mut keepers = vec![(me.clone(), *session.identity.public())];
        for guardian in guardians {
            if keepers.iter().all(|(person, _)| person != guardian) {
                keepers.push((guardian.clone(), share_key(stored, guardian)?));
            }
        }
        let members: Vec<RosterMember> = keepers
            .iter()
            .map(|(person, key)| RosterMember {
                person: person.clone(),
                key: key.to_text(),
                manages: true,
                given: true,
            })
            .collect();
        let mut areas = areas.to_vec();
        shuffle(&mut areas)?;
        let (mut made, mut entries) = (Vec::new(), Vec::new());
        for area in areas {
            let id = self.new_record_id()?;
            let key = VaultKey::generate().map_err(crypto)?;
            let roster = Roster {
                v: 1,
                vault: id.clone(),
                subject: subject.to_owned(),
                epoch: 1,
                previous: String::new(),
                key_check: key_check(&key, area.code(), &id, 1).map_err(crypto)?,
                signer: me.clone(),
                members: members.clone(),
            };
            let signed = sign_epoch(&session.identity, &roster, &key, area, None)?;
            entries.push((
                Vault {
                    id: id.clone(),
                    person_id: subject.to_owned(),
                    epochs: vec![signed.epoch.clone()],
                    grant: signed
                        .grants
                        .iter()
                        .find(|grant| grant.person_id == me)
                        .map(|grant| grant.sealed.clone()),
                },
                area,
            ));
            made.push(NewVault {
                id,
                epochs: vec![signed.epoch],
                grants: signed.grants,
            });
        }
        let body = NewVaults {
            person_id: subject.to_owned(),
            known,
            vaults: made,
        };
        Ok((body, entries))
    }

    /// Makes the areas the person lacks, for themself: all of them if they
    /// have no vault of their own (set-up can be cut off between the keys
    /// and the vaults), and the one that was erased on screen. A vault that
    /// went missing counts, or the server would answer 409. Nothing is made
    /// while a vault of theirs does not open: its area is not known.
    pub(crate) async fn make_missing_vaults(&self, listing: &Listing<'_>) -> Result<(), CoreError> {
        if self.is_child()? {
            return Ok(());
        }
        let areas = self.unlocked(|session, stored| {
            let mut lacking = HealthArea::ALL.to_vec();
            for kept in stored.kept.iter().filter(|kept| {
                kept.vault.person_id == stored.person
                    && (keeps(&kept.vault, &stored.person) || kept.is_remembered())
            }) {
                // A vault only remembered has no copy here, but its area is
                // known and counts, as for one that went missing.
                match (session.opened(&kept.vault.id), kept.area) {
                    (Ok(opened), _) => lacking.retain(|area| *area != opened.area),
                    (Err(_), Some(area)) if kept.is_remembered() => {
                        lacking.retain(|other| *other != area);
                    }
                    (Err(_), _) => return Ok(Vec::new()),
                }
            }
            Ok(lacking)
        })?;
        if areas.is_empty() {
            return Ok(());
        }
        let person = self.me()?;
        match self.vault_create(listing, &person, &[], &areas).await {
            // Another phone was quicker.
            Err(CoreError::Server {
                status: 409, code, ..
            }) if code == "vaults_exist" => self.fetch_health(listing).await,
            other => other.map(drop),
        }
    }

    // --- changing who may open a vault --------------------------------------

    /// Changes the members of a vault: a new key, a signed roster one epoch
    /// on, and a grant for each member who is given it. Allowed while
    /// nothing is wrong with the vault, or the server shows an older state
    /// of it than this phone has: the epochs it lost are sent first.
    ///
    /// Once the server has said yes, the new state counts on this phone; if
    /// the listing then does not show it, the problem is returned. If the
    /// answer was lost, the listing says whether the change was taken.
    pub(crate) async fn change_members(
        &self,
        listing: &Listing<'_>,
        vault: &str,
        change: Members,
    ) -> Result<(), CoreError> {
        let advance =
            self.unlocked(|session, stored| self.build_advance(session, stored, vault, &change))?;
        if advance.local {
            return self.health_step(|_, stored| {
                trust::judge(&advance.entry, &mut stored.pins).map_err(problem)?;
                if let Some(held) = stored.kept.iter_mut().find(|k| k.vault.id == vault) {
                    held.vault = advance.entry.clone();
                }
                Ok(())
            });
        }
        let path = vault_path(vault, health_paths::EPOCHS_SUFFIX);
        if let Err(error) = self.post_empty(&path, &advance.body).await {
            let listed = self.fetch_health(listing).await;
            if listed.is_ok() && self.has_epoch(vault, advance.epoch, &advance.digest)? {
                return Ok(());
            }
            return Err(error);
        }
        self.health_step(|_, stored| {
            trust::judge(&advance.entry, &mut stored.pins).map_err(problem)?;
            match stored.kept.iter_mut().find(|k| k.vault.id == vault) {
                // What the phone made opens: its area stays.
                Some(held) => {
                    *held = Kept::made(advance.entry.clone(), held.area);
                }
                None => stored.kept.push(Kept::accepted(advance.entry.clone())),
            }
            Ok(())
        })?;
        // That the server cannot be asked now does not undo the change.
        if self.fetch_health(listing).await.is_err() {
            return Ok(());
        }
        match self.peek()?.entry(vault).and_then(|kept| kept.problem) {
            Some(found) => Err(problem(found)),
            None => Ok(()),
        }
    }

    /// Whether the phone has seen this epoch of the vault with this digest.
    fn has_epoch(&self, vault: &str, epoch: u32, digest: &str) -> Result<bool, CoreError> {
        Ok(self
            .peek()?
            .pins
            .vaults
            .get(vault)
            .is_some_and(|memory| memory.epoch >= epoch && memory.digest == digest))
    }

    fn build_advance(
        &self,
        session: &Session,
        stored: &mut Stored,
        id: &str,
        change: &Members,
    ) -> Result<Advance, CoreError> {
        let me = stored.person.clone();
        let kept = stored
            .entry(id)
            .ok_or_else(|| problem(HealthProblem::NotAllowed))?
            .clone();
        match kept.problem {
            None => {}
            Some(HealthProblem::WentBack) if kept.behind.is_some() => {}
            // Nothing is sent for a vault the server lost: the epoch waits
            // with the rest until it is made again.
            Some(HealthProblem::Missing) => {}
            Some(found) => return Err(problem(found)),
        }
        // Taking somebody out is safe also in a second vault of an area.
        let opened = if matches!(change, Members::Unshare(_)) {
            session.opened_raw(id)
        } else {
            session.opened(id)
        }
        .map_err(problem)?;
        if !opened.can_write {
            return Err(problem(HealthProblem::NotAllowed));
        }
        // Never sign on from an older state than the phone has seen: a newer
        // one waits to open, or the memory is ahead of what opened.
        if kept.listed.is_some()
            || stored
                .pins
                .vaults
                .get(id)
                .is_some_and(|memory| memory.epoch != opened.epoch)
        {
            return Err(problem(kept.problem.unwrap_or(HealthProblem::WentBack)));
        }
        let chain = trust::read(&kept.vault).map_err(problem)?;
        let (Some(last), Some(digest)) = (chain.rosters.last(), chain.digests.last()) else {
            return Err(problem(HealthProblem::Unreadable));
        };
        let epoch = opened.epoch + 1;
        if epoch as usize > lafamilia_api::MAX_VAULT_EPOCHS {
            return Err(CoreError::Invalid {
                reason: "the vault's key cannot change again".to_owned(),
            });
        }
        let old = opened
            .keys
            .get(&opened.epoch)
            .ok_or_else(|| problem(HealthProblem::Unreadable))?;
        let mut members = last.members.clone();
        match change {
            Members::Share(who) | Members::AddKeeper(who) => {
                if *who == me {
                    return Err(CoreError::Invalid {
                        reason: "a vault is shared with somebody else".to_owned(),
                    });
                }
                let key = share_key(stored, who)?.to_text();
                let keeper = matches!(change, Members::AddKeeper(_));
                match members.iter_mut().find(|member| member.person == *who) {
                    Some(member) => {
                        member.key = key;
                        member.manages |= keeper;
                    }
                    None => members.push(RosterMember {
                        person: who.clone(),
                        key,
                        manages: keeper,
                        given: false,
                    }),
                }
            }
            Members::Unshare(who) => {
                if *who == me {
                    return Err(CoreError::Invalid {
                        reason: "a vault is taken from somebody else".to_owned(),
                    });
                }
                members.retain(|member| member.person != *who);
            }
            Members::Repair => {}
        }
        for member in &mut members {
            // A keeper whose key is not the one this phone believes any more
            // (they started over) keeps no longer: the old key may be in
            // other hands. They are added again, under the new one.
            if member.person != me
                && stored
                    .pins
                    .pins
                    .get(&member.person)
                    .is_some_and(|pin| pin.key != member.key)
            {
                member.manages = false;
            }
            member.given = member.person == me
                || self.is_given(stored, &kept.vault.person_id, &member.person, &member.key)?;
            // Who is not given the new key keeps nothing: the roster must not
            // let somebody who left the household, or whose key is not
            // believed, sign the next one. They are added again once they
            // are given keys.
            if member.person != me && !member.given {
                member.manages = false;
            }
        }
        let key = VaultKey::generate().map_err(crypto)?;
        let boxed = seal_previous(&key, old, id, epoch).map_err(crypto)?;
        let roster = Roster {
            v: 1,
            vault: id.to_owned(),
            subject: kept.vault.person_id.clone(),
            epoch,
            previous: digest.clone(),
            key_check: key_check(&key, opened.area.code(), id, epoch).map_err(crypto)?,
            signer: me.clone(),
            members,
        };
        let signed = sign_epoch(&session.identity, &roster, &key, opened.area, Some(boxed))?;
        // What the server has: all of it, or the part it still shows.
        let server_has = kept.behind.unwrap_or(opened.epoch);
        let mut send = kept.vault.epochs[server_has as usize..].to_vec();
        send.push(signed.epoch.clone());
        let mut entry = kept.vault.clone();
        entry.epochs.push(signed.epoch);
        entry.grant = signed
            .grants
            .iter()
            .find(|grant| grant.person_id == me)
            .map(|grant| grant.sealed.clone());
        Ok(Advance {
            body: AdvanceVault {
                epoch: server_has + 1,
                epochs: send,
                grants: signed.grants,
            },
            entry,
            epoch,
            digest: signed.digest,
            local: kept.problem == Some(HealthProblem::Missing),
        })
    }

    /// Whether `person` is given the key of a new epoch of the vault of
    /// `subject`: the key the roster has is the one the server shows and the
    /// one this phone remembers, and they share a household with the
    /// subject. A keeper vouched for a key this phone has no pin for yet.
    fn is_given(
        &self,
        stored: &mut Stored,
        subject: &str,
        person: &str,
        key: &str,
    ) -> Result<bool, CoreError> {
        if !stored.pins.pins.contains_key(person) {
            // Not pinned if the household does not list them: not given.
            stored.pins.pin(person, key, false);
        }
        let pinned = stored
            .pins
            .pins
            .get(person)
            .is_some_and(|pin| pin.key == key);
        Ok(pinned
            && stored.server_key(person) == Some(key)
            && (person == subject || self.shares_household(subject, person)?))
    }

    /// Makes up for what a restored server lost and for people who left: a
    /// keeper's unlocked phone sends the rosters the server lacks and a new
    /// one, once for each state the server shows, and makes a new key
    /// without those given the key who share no household with the person
    /// any more, once for each roster. No vault is repaired more than
    /// [`REPAIRS_PER_DAY`] times a day, or a server that always shows the
    /// same old state would use up its epochs. What the server refuses is
    /// of no concern here.
    async fn repair(&self, listing: &Listing<'_>) -> Result<(), CoreError> {
        let today = now_millis() / 86_400_000;
        let households = !self.households()?.is_empty();
        let ids = self.unlocked(|session, stored| {
            let mut ids = Vec::new();
            for index in 0..stored.kept.len() {
                let kept = &stored.kept[index];
                let id = kept.vault.id.clone();
                let behind = kept.behind.filter(|behind| {
                    kept.trusted
                        && kept.problem == Some(HealthProblem::WentBack)
                        && kept.tried != Some(*behind)
                });
                let left = households
                    && kept.trusted
                    && kept.problem.is_none()
                    && session.opened(&id).is_ok_and(|opened| opened.can_write)
                    && trust::read(&kept.vault).is_ok_and(|chain| {
                        chain.rosters.last().is_some_and(|last| {
                            last.members.iter().any(|member| {
                                member.given
                                    && member.person != stored.person
                                    && !self
                                        .shares_household(&kept.vault.person_id, &member.person)
                                        .unwrap_or(true)
                            })
                        })
                    });
                if behind.is_none() && !left {
                    continue;
                }
                let count = stored.pins.repairs.entry(id.clone()).or_insert(Repairs {
                    day: today,
                    count: 0,
                });
                if count.day != today {
                    *count = Repairs {
                        day: today,
                        count: 0,
                    };
                }
                if count.count >= REPAIRS_PER_DAY {
                    continue;
                }
                count.count += 1;
                if let Some(behind) = behind {
                    stored.kept[index].tried = Some(behind);
                }
                ids.push(id);
            }
            Ok(ids)
        })?;
        for id in ids {
            let done = self.change_members(listing, &id, Members::Repair).await;
            let lost = match &done {
                Err(CoreError::Offline { .. } | CoreError::SignInRequired) => true,
                Err(CoreError::Server { status, .. }) => *status >= 500,
                _ => false,
            };
            if lost {
                // The request did not get through: that was no try, and the
                // next listing makes it again, also after the app was
                // started anew.
                self.health_step(|_, stored| {
                    if let Some(kept) = stored.kept.iter_mut().find(|k| k.vault.id == id) {
                        kept.tried = None;
                    }
                    if let Some(repairs) = stored.pins.repairs.get_mut(&id) {
                        repairs.count = repairs.count.saturating_sub(1);
                    }
                    Ok(())
                })?;
            }
        }
        Ok(())
    }

    /// What an unlocked phone does after reading the listing: makes up for
    /// what a restored server lost, and makes the vaults it lacks.
    pub(crate) async fn repair_and_make(&self, listing: &Listing<'_>) -> Result<(), CoreError> {
        self.repair(listing).await?;
        self.make_missing_vaults(listing).await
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

    // --- the sync --------------------------------------------------------------

    /// Puts stamps of now on the edits of this device that wait with ones
    /// from the future (its clock ran ahead once): their stamps are sealed
    /// inside, so only an unlocked phone can. Nothing happens while locked.
    pub(crate) fn reseal_waiting(&self) -> Result<(), CoreError> {
        if self.live().session.is_none() {
            return Ok(());
        }
        self.unlocked(|session, _| {
            self.local
                .reseal_waiting(now_millis(), |slot| reseal_slot(session, slot))
                .map(drop)
        })
    }

    /// Seals what waits in a vault under an older key again with the newest
    /// one. Says whether it may be sent: a locked phone cannot do that, so
    /// there such edits wait until it is unlocked. What does not open, when
    /// unlocked, waits too, and the vault shows `Unreadable`: whether the
    /// server has it already cannot be told, and under an older key it may
    /// reach somebody who was taken out since.
    fn sealed_anew(&self, vault: &str) -> Result<bool, CoreError> {
        let epoch = self
            .peek()?
            .kept
            .iter()
            .find(|kept| kept.vault.id == vault)
            .map_or(0, |kept| kept.vault.epochs.len() as u32);
        let old = |sealed: &str| {
            URL_SAFE_NO_PAD
                .decode(sealed)
                .ok()
                .and_then(|bytes| entry_epoch(&bytes).ok())
                .is_some_and(|sealed| sealed < epoch)
        };
        if !self.local.waits_sealed(vault, old)? {
            return Ok(true);
        }
        if self.live().session.is_none() {
            return Ok(false);
        }
        self.unlocked(|session, stored| {
            let Ok(opened) = session.opened_raw(vault) else {
                return Ok(false);
            };
            self.local.rekey_waiting(vault, |record, slot, sealed| {
                if old(sealed) {
                    rekey_slot(opened, opened, vault, record, slot, sealed)
                } else {
                    Ok(None)
                }
            })?;
            if self.local.waits_sealed(vault, old)? {
                if let Some(kept) = stored.kept.iter_mut().find(|kept| kept.vault.id == vault) {
                    kept.problem = kept.problem.or(Some(HealthProblem::Unreadable));
                }
                return Ok(false);
            }
            Ok(true)
        })
    }

    /// Syncs every vault the person holds a grant to and that has nothing
    /// wrong with it. One vault's error does not stop the others; the first
    /// is returned at the end.
    pub(crate) async fn sync_vaults(&self, summary: &mut SyncSummary) -> Result<(), CoreError> {
        let known = self
            .local
            .get::<Keys>(KEY_KEYS)?
            .is_some_and(|keys| keys.mine.is_some());
        if !known {
            return Ok(());
        }
        {
            let listing = self.hold_listing().await;
            self.fetch_health(&listing).await?;
        }
        self.reseal_waiting()?;
        // A vault whose newer state this phone cannot open only receives:
        // what is sent goes out under the key of the older one, which
        // somebody taken out in the newer one may still hold.
        let held: Vec<(String, bool)> = self
            .peek()?
            .kept
            .into_iter()
            .filter(|kept| {
                kept.trusted
                    && kept.vault.grant.is_some()
                    && (kept.problem.is_none()
                        || (kept.listed.is_some()
                            && matches!(
                                kept.problem,
                                Some(HealthProblem::NotAllowed | HealthProblem::Unreadable)
                            )))
            })
            .map(|kept| (kept.vault.id, kept.listed.is_some()))
            .collect();
        let mut first = None;
        for (vault, waits) in held {
            // An edit made before this phone learned of the newest key must
            // not go out under an older one, which somebody taken out since
            // may hold.
            let done = if waits || !self.sealed_anew(&vault)? {
                self.take_in_only(&vault, summary).await
            } else {
                self.sync_space(&vault, summary, SEALED).await
            };
            if let Err(error) = done {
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

/// A slot that `from` opens, sealed with the newest key of `into` (the same
/// state, when a key is replaced by a newer one of the same vault). What is
/// inside, its stamps too, stays. `None` if it does not open.
fn rekey_slot(
    from: &Opened,
    into: &Opened,
    vault: &str,
    record: &str,
    slot: &str,
    sealed: &str,
) -> Result<Option<String>, CoreError> {
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(sealed) else {
        return Ok(None);
    };
    let Ok(epoch) = entry_epoch(&bytes) else {
        return Ok(None);
    };
    let place = |epoch| EntryPlace {
        vault,
        record,
        slot,
        epoch,
    };
    let (Some(key), Some(newest)) = (from.keys.get(&epoch), into.keys.get(&into.epoch)) else {
        return Ok(None);
    };
    let Ok(plain) = open_entry(key, &place(epoch), &bytes) else {
        return Ok(None);
    };
    let sealed = seal_entry(newest, &place(into.epoch), &plain).map_err(crypto)?;
    Ok(Some(b64(&sealed)))
}

/// Whether a slot opens with the keys of `opened`.
fn opens_with(opened: &Opened, vault: &str, record: &str, slot: &str, sealed: &str) -> bool {
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(sealed) else {
        return false;
    };
    let Ok(epoch) = entry_epoch(&bytes) else {
        return false;
    };
    let place = EntryPlace {
        vault,
        record,
        slot,
        epoch,
    };
    opened
        .keys
        .get(&epoch)
        .is_some_and(|key| open_entry(key, &place, &bytes).is_ok())
}

/// A slot sealed again with the stamps of its edit moved to now: the stamps
/// inside are mapped the same way, so that the slot still opens, with its
/// latest stamp equal to the outer one.
fn reseal_slot(session: &Session, slot: Resealing<'_>) -> Result<Option<String>, CoreError> {
    let Ok(opened) = session.opened(slot.space) else {
        return Ok(None);
    };
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(slot.sealed) else {
        return Ok(None);
    };
    let Ok(epoch) = entry_epoch(&bytes) else {
        return Ok(None);
    };
    let Some(key) = opened.keys.get(&epoch) else {
        return Ok(None);
    };
    let place = EntryPlace {
        vault: slot.space,
        record: slot.record,
        slot: slot.slot,
        epoch,
    };
    let Ok(plain) = open_entry(key, &place, &bytes) else {
        return Ok(None);
    };
    let Ok(mut inner) = serde_json::from_slice::<Record>(&plain) else {
        return Ok(None);
    };
    for (_, stamp) in inner.versions() {
        if stamp.millis > slot.limit {
            inner.restamp(stamp, (slot.map)(stamp));
        }
    }
    if inner.latest() != Some(slot.new) {
        return Ok(None);
    }
    let plain = Zeroizing::new(serde_json::to_vec(&inner).map_err(|_| CoreError::Invalid {
        reason: "the record cannot be sealed".to_owned(),
    })?);
    let sealed = seal_entry(key, &place, &plain).map_err(crypto)?;
    Ok(Some(b64(&sealed)))
}

/// The key to give somebody: refused when the server's key is not the one
/// remembered or there is none; remembered now if it is the first seen.
pub(super) fn share_key(stored: &mut Stored, person: &str) -> Result<PublicKey, CoreError> {
    let server = match stored.trust(person) {
        KeyTrust::NoKeys => return Err(problem(HealthProblem::NoKeys)),
        KeyTrust::Changed | KeyTrust::Newcomer => {
            return Err(problem(HealthProblem::KeyChanged));
        }
        KeyTrust::New => {
            let key = stored
                .server_key(person)
                .ok_or_else(|| problem(HealthProblem::NoKeys))?
                .to_owned();
            if !stored.pins.pin(person, &key, false) {
                return Err(problem(HealthProblem::NotAllowed));
            }
            key
        }
        KeyTrust::Unverified | KeyTrust::Verified => stored
            .server_key(person)
            .ok_or_else(|| problem(HealthProblem::NoKeys))?
            .to_owned(),
    };
    PublicKey::from_text(&server).map_err(|_| problem(HealthProblem::Unreadable))
}

/// Whether the newest roster of a vault lists `person` as one who keeps it.
fn keeps(vault: &Vault, person: &str) -> bool {
    trust::read(vault)
        .ok()
        .and_then(|chain| {
            chain
                .rosters
                .last()?
                .member(person)
                .map(|member| member.manages)
        })
        .unwrap_or(false)
}

/// Whether no keeper of the vault who holds its key is the subject or shares
/// a household with them: nobody reaches it any more. The server's own test;
/// what this phone cannot tell counts as reached.
pub(super) fn stranded(core: &Core, vault: &Vault) -> bool {
    let Ok(chain) = trust::read(vault) else {
        return false;
    };
    chain.rosters.last().is_some_and(|last| {
        !last.members.iter().any(|member| {
            member.manages
                && member.given
                && (member.person == vault.person_id
                    || core
                        .shares_household(&vault.person_id, &member.person)
                        .unwrap_or(true))
        })
    })
}

/// How many vaults of `subject` the server has that this phone knows of: a
/// vault that went missing is not among them, nor one that nobody reaches
/// (see [`stranded`]), which the server does not count either. For a person's own vaults
/// (`own`: not a child) only those they keep count; others were made in
/// their name by a guardian, and never block them.
fn known_count(core: &Core, stored: &Stored, subject: &str, own: bool) -> u32 {
    stored
        .kept
        .iter()
        .filter(|kept| {
            kept.vault.person_id == subject
                && kept.problem != Some(HealthProblem::Missing)
                && !stranded(core, &kept.vault)
                && (!own || keeps(&kept.vault, subject))
        })
        .count() as u32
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
    /// Whatever of the child's areas has no vault yet: all of them at first,
    /// and the one that was erased later. A vault the server lost counts, or
    /// it would be made twice; one that does not open has an area this phone
    /// does not know, so nothing is made beside it (`None`). One that nobody
    /// reaches any more counts for nothing, as on the server: an admin
    /// erases it (`health_erase_stranded`).
    fn child_lacking(&self, child: &str) -> Result<Option<Vec<HealthArea>>, CoreError> {
        self.unlocked(|session, stored| {
            let mut lacking = HealthArea::ALL.to_vec();
            for kept in stored
                .kept
                .iter()
                .filter(|kept| kept.vault.person_id == child && !stranded(self, &kept.vault))
            {
                let area = session
                    .opened_raw(&kept.vault.id)
                    .map(|opened| opened.area)
                    .ok()
                    .or(kept.area);
                match area {
                    Some(area) => lacking.retain(|other| *other != area),
                    None => return Ok(None),
                }
            }
            Ok(Some(lacking))
        })
    }

    /// Who would keep a vault made now for `child`, besides this person:
    /// see `make_child_vaults`. The problem that would stop it, if any.
    pub(super) fn child_keepers(
        &self,
        session: &mut Session,
        stored: &mut Stored,
        child: &str,
    ) -> Result<Vec<String>, CoreError> {
        let me = stored.person.clone();
        // Each keeper with the key the rosters give them.
        let mut keepers: Option<Vec<(String, String)>> = None;
        for kept in stored
            .kept
            .clone()
            .iter()
            .filter(|kept| kept.vault.person_id == child && !stranded(self, &kept.vault))
        {
            match kept.problem {
                None => {}
                // The server lost it: what it lists no longer counts.
                Some(HealthProblem::Missing) => continue,
                Some(found) => return Err(problem(found)),
            }
            let opened = session.opened(&kept.vault.id).map_err(problem)?;
            if kept.listed.is_some()
                || stored
                    .pins
                    .vaults
                    .get(&kept.vault.id)
                    .is_some_and(|memory| memory.epoch != opened.epoch)
            {
                return Err(problem(HealthProblem::WentBack));
            }
            let roster = trust::read(&kept.vault)
                .map_err(problem)?
                .rosters
                .last()
                .cloned()
                .ok_or_else(|| problem(HealthProblem::Unreadable))?;
            let listed: Vec<(String, String)> = roster
                .members
                .iter()
                .filter(|member| member.manages && member.given && member.person != me)
                .map(|member| (member.person.clone(), member.key.clone()))
                .collect();
            keepers = Some(match keepers {
                None => listed,
                Some(so_far) => so_far
                    .into_iter()
                    .filter(|person| listed.contains(person))
                    .collect(),
            });
        }
        let Some(mut keepers) = keepers else {
            return Err(problem(HealthProblem::NotSetUp));
        };
        keepers.sort();
        keepers.dedup();
        let mut kept = Vec::new();
        for (person, key) in keepers {
            if self.is_given(stored, child, &person, &key)?
                && self.is_guardian_of(child, &person)?
            {
                kept.push(person);
            }
        }
        Ok(kept)
    }

    /// Makes the Migraine vault of a child who was set up before the area
    /// existed, for a guardian who turns on the diary. Its keepers are those
    /// of the child's vaults that open without a problem, and only those
    /// whom every one of them lists as given a key, whose key this phone
    /// believes and who still look after the child. The others are left out
    /// and can be added later, as any guardian can; one keeper's changed key
    /// must not stop the diary.
    ///
    /// The same rule as for changing who keeps a vault holds: a vault of the
    /// child that has a problem, or a newer state waiting that this phone
    /// cannot open yet, stops it with that problem, since the roster here may
    /// still name somebody who was taken out. A child with no vault that
    /// opens was never set up (`NotSetUp`). Does nothing if the vault is
    /// there, or if a vault of the child does not open here.
    pub(crate) async fn make_child_vaults(
        &self,
        listing: &Listing<'_>,
        child: &str,
    ) -> Result<(), CoreError> {
        let Some(lacking) = self.child_lacking(child)? else {
            return Ok(());
        };
        if !lacking.contains(&HealthArea::Migraine) {
            return Ok(());
        }
        let keepers =
            self.unlocked(|session, stored| self.child_keepers(session, stored, child))?;
        match self
            .vault_create(listing, child, &keepers, &[HealthArea::Migraine])
            .await
        {
            // Another guardian was quicker.
            Err(CoreError::Server {
                status: 409, code, ..
            }) if code == "vaults_exist" => self.fetch_health(listing).await,
            other => other.map(drop),
        }
    }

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

    /// Whether anybody besides this person holds the key of a vault: its
    /// newest roster says.
    pub(crate) fn vault_has_readers(&self, vault: &str) -> Result<bool, CoreError> {
        self.unlocked(|session, stored| {
            let kept = stored
                .entry(vault)
                .ok_or_else(|| problem(HealthProblem::NotAllowed))?;
            session.opened(vault).map_err(problem)?;
            let chain = trust::read(&kept.vault).map_err(problem)?;
            Ok(chain.rosters.last().is_some_and(|roster| {
                roster
                    .members
                    .iter()
                    .any(|member| member.given && member.person != stored.person)
            }))
        })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The vaults this phone knows of, with whom they are shared. Needs the
    /// phone unlocked: what a vault is for is inside its grant.
    pub fn health_vaults(&self) -> Result<Vec<HealthVault>, CoreError> {
        self.unlocked(|session, stored| {
            let mut out = Vec::new();
            for kept in stored.kept.clone() {
                let listed = &kept.vault;
                let opened = session
                    .opened(&listed.id)
                    .map(|opened| (opened.area, opened.can_write));
                let mut found = kept.problem;
                let (mut unreadable, mut readers) = (0, Vec::new());
                match opened {
                    Ok(_) => {
                        unreadable = self.read_all(session, &listed.id)?.unreadable;
                        readers = self.readers_of(stored, listed)?;
                    }
                    Err(error) => found = found.or(Some(error)),
                }
                if found.is_none() && unreadable > 0 {
                    found = Some(HealthProblem::Unreadable);
                }
                let rings = opened.as_ref().is_ok_and(|(area, _)| {
                    matches!(*area, HealthArea::Illness | HealthArea::Migraine)
                }) && kept.trusted
                    && trust::accepted_by_self(&stored.pins, listed);
                out.push(HealthVault {
                    person_id: listed.person_id.clone(),
                    name: stored.pins.display_name(&listed.person_id),
                    area: opened.as_ref().ok().map(|(area, _)| *area),
                    can_write: opened.as_ref().is_ok_and(|(_, can_write)| *can_write),
                    readers,
                    problem: found,
                    unreadable,
                    rings,
                    stranded: found != Some(HealthProblem::Missing) && stranded(self, listed),
                    erasable: self.erasable(session, stored, &kept),
                    signer: self.acceptable_signer(session, stored, &kept).map(
                        |(person, _, compare)| VaultSigner {
                            name: stored.pins.display_name(&person),
                            person_id: person,
                            compare_first: compare,
                        },
                    ),
                });
            }
            Ok(out)
        })
    }

    /// Gives somebody the key to a vault: a new key, one epoch on, with a
    /// signed roster that lists them. Refused when their key is not the one
    /// remembered (`KeyChanged`) or there is none (`NoKeys`).
    pub async fn health_share(
        &self,
        person: String,
        area: HealthArea,
        with: String,
    ) -> Result<(), CoreError> {
        let listing = self.hold_listing().await;
        let id = self.writable_vault(&person, area)?;
        self.change_members(&listing, &id, Members::Share(with))
            .await?;
        if area == HealthArea::CycleForecast {
            // What a partner is shared exists from the first moment.
            self.publish_forecast(&person)?;
        }
        Ok(())
    }

    /// Takes the key from somebody: a new key, one epoch on, goes to
    /// everybody the roster lists whose key is the one remembered and the
    /// server's. `409 epoch` means another phone changed the vault: the
    /// listing is read again and the person may try again.
    pub async fn health_unshare(
        &self,
        person: String,
        area: HealthArea,
        with: String,
    ) -> Result<(), CoreError> {
        let listing = self.hold_listing().await;
        let id = self.writable_vault(&person, area)?;
        // While a vault of the area is lost beside a listed one, both are
        // the person's: taking somebody out of one only would leave them in
        // the other, which the lost one may be copied into. Every vault of
        // the person and area that this phone keeps is changed, or none.
        let others = self.unlocked(|session, stored| {
            let keeping = super::keeping(&stored.kept, &stored.pins);
            let mut others = Vec::new();
            for kept in stored.kept.iter().filter(|kept| {
                kept.vault.person_id == person
                    && kept.vault.id != id
                    && kept.area == Some(area)
                    && keeping.contains(&kept.vault.id)
                    && trust::read(&kept.vault).is_ok_and(|chain| {
                        chain
                            .rosters
                            .last()
                            .is_some_and(|last| last.member(&with).is_some())
                    })
            }) {
                let changeable = session
                    .opened_raw(&kept.vault.id)
                    .is_ok_and(|opened| opened.can_write)
                    && matches!(kept.problem, None | Some(HealthProblem::Missing));
                if !changeable {
                    return Err(problem(HealthProblem::Missing));
                }
                others.push(kept.vault.id.clone());
            }
            Ok(others)
        })?;
        self.change_members(&listing, &id, Members::Unshare(with.clone()))
            .await?;
        for other in others {
            self.change_members(&listing, &other, Members::Unshare(with.clone()))
                .await?;
        }
        Ok(())
    }

    /// Makes a grown-up of the child's households a guardian too, in every
    /// vault of the child this phone may change: they may then give and take
    /// keys, and write.
    pub async fn health_add_guardian(&self, child: String, with: String) -> Result<(), CoreError> {
        if !self.is_guardian_of(&child, &with)? {
            return Err(problem(HealthProblem::NotAllowed));
        }
        let listing = self.hold_listing().await;
        let ids = self.unlocked(|session, stored| {
            Ok(stored
                .kept
                .iter()
                .filter(|kept| kept.vault.person_id == child)
                .filter(|kept| session.opened(&kept.vault.id).is_ok_and(|o| o.can_write))
                .map(|kept| kept.vault.id.clone())
                .collect::<Vec<_>>())
        })?;
        if ids.is_empty() {
            return Err(problem(HealthProblem::NotAllowed));
        }
        for id in ids {
            self.change_members(&listing, &id, Members::AddKeeper(with.clone()))
                .await?;
        }
        Ok(())
    }

    /// Makes the vaults of a child, who has no phone or is not yet old
    /// enough to have their own: the person and the other `guardians` are
    /// the ones who look after them, and get the keys.
    pub async fn health_set_up_child(
        &self,
        child: String,
        guardians: Vec<String>,
    ) -> Result<(), CoreError> {
        let me = self.me()?;
        for guardian in std::iter::once(&me).chain(&guardians) {
            if !self.is_guardian_of(&child, guardian)? {
                return Err(problem(HealthProblem::NotAllowed));
            }
        }
        let listing = self.hold_listing().await;
        self.fetch_health(&listing).await?;
        let areas = match self.child_lacking(&child)? {
            Some(areas) if !areas.is_empty() => areas,
            _ => return Err(problem(HealthProblem::AlreadySetUp)),
        };
        match self
            .vault_create(&listing, &child, &guardians, &areas)
            .await
        {
            Err(CoreError::Server {
                status: 409, code, ..
            }) if code == "vaults_exist" => Err(problem(HealthProblem::AlreadySetUp)),
            other => other.map(drop),
        }
    }

    /// Erases a vault and everything in it, for everybody. Whoever manages
    /// it may.
    pub async fn health_delete_vault(
        &self,
        person: String,
        area: HealthArea,
    ) -> Result<(), CoreError> {
        let listing = self.hold_listing().await;
        let id = self.writable_vault(&person, area)?;
        self.call_empty("DELETE", &vault_path(&id, "")).await?;
        // Edits that were not sent have nothing left to go to.
        self.health_step(|_, stored| {
            stored.pins.vaults.remove(&id);
            stored.pins.gone.insert(id.clone());
            stored.pins.erased.insert(id.clone());
            stored.kept.retain(|kept| kept.vault.id != id);
            self.local.forget_space(&id)
        })?;
        self.fetch_health(&listing).await
    }

    /// Erases the vaults of a person that nobody reaches any more: no keeper
    /// who holds the key is them or shares a household with them (an admin
    /// removed the only keeper, and left the vaults). Only an admin of a
    /// household of the person may; the server decides the same, and its
    /// answer is the last word. What the vaults held is gone for everybody.
    ///
    /// Also the vaults of a child that this phone does not believe while the
    /// roster lists this person as a keeper (`HealthVault::erasable`): who
    /// signed them has a new key since, and no phone that remembers who kept
    /// the child's vaults will take them. Such a vault blocks the child's
    /// new set-up on the server for good; a keeper who looks after the child
    /// erases it, on their command, and the server decides here too. Not
    /// what somebody signed whom the person could take for a keeper
    /// (`HealthVault::signer`, `health_accept_keeper`) until they have said no
    /// (`health_decline_keeper`).
    pub async fn health_erase_stranded(&self, person: String) -> Result<(), CoreError> {
        let is_admin = self.households()?.iter().any(|household| {
            let role = |id: &str| {
                household
                    .members
                    .iter()
                    .find(|member| member.person_id == id)
                    .map(|member| member.role)
            };
            role(&person).is_some()
                && role(&self.me().unwrap_or_default()) == Some(MemberRole::Admin)
        });
        if !is_admin && !self.is_guardian_of(&person, &self.me()?)? {
            return Err(problem(HealthProblem::NotAllowed));
        }
        let listing = self.hold_listing().await;
        self.fetch_health(&listing).await?;
        let ids: Vec<String> = self.unlocked(|session, stored| {
            Ok(stored
                .kept
                .iter()
                .filter(|kept| kept.vault.person_id == person)
                .filter(|kept| {
                    self.erasable(session, stored, kept)
                        || (is_admin
                            && kept.trusted
                            && kept.problem != Some(HealthProblem::Missing)
                            && stranded(self, &kept.vault))
                })
                .map(|kept| kept.vault.id.clone())
                .collect())
        })?;
        // A guardian who is no admin has only what the phone refuses to erase.
        if ids.is_empty() && !is_admin {
            return Err(problem(HealthProblem::NotAllowed));
        }
        let mut first = None;
        for id in ids {
            match self.call_empty("DELETE", &vault_path(&id, "")).await {
                Ok(()) => self.health_step(|_, stored| {
                    stored.pins.erased.insert(id.clone());
                    self.let_go(stored, &id)
                })?,
                Err(error) => {
                    let stop =
                        matches!(error, CoreError::Offline { .. } | CoreError::SignInRequired);
                    first.get_or_insert(error);
                    if stop {
                        break;
                    }
                }
            }
        }
        self.fetch_health(&listing).await?;
        first.map_or(Ok(()), Err)
    }

    /// Lets go of what this phone still holds of vaults of a person that
    /// are gone from the server, or that it does not believe: the copies
    /// and what was never sent are deleted, and none of those vaults is
    /// taken again, whatever the server lists. What the phone remembers of
    /// who kept the person's vaults stays, so that a vault nobody it knows
    /// signed is still refused; [`Core::health_forget_person`] lets go of
    /// that too.
    ///
    /// One exception: of a vault that two keepers made anew apart after the
    /// server lost it (a fork), only this phone's version goes, and what the
    /// server lists is taken instead; barred by its id, the area would be
    /// dead on this phone. Only if somebody signed it who keeps the version
    /// that goes, with the key it lists: somebody taken out could otherwise
    /// put their own in its place.
    pub async fn health_forget_vaults(&self, person: String) -> Result<(), CoreError> {
        let listing = self.hold_listing().await;
        self.fetch_health(&listing).await?;
        self.health_step(|_, stored| {
            let forgotten: Vec<(String, bool)> = stored
                .kept
                .iter()
                .filter(|kept| kept.vault.person_id == person)
                // What a keeper of a child refuses stays, shown, until they
                // erase it for everybody: the server lists it still, and
                // letting go of it on the phone would only hide it.
                .filter(|kept| {
                    !self.refused_keeping(stored, kept) && !self.foreign_fork(stored, kept)
                })
                .filter(|kept| {
                    kept.problem == Some(HealthProblem::Missing)
                        || !kept.trusted
                        || (kept.problem == Some(HealthProblem::WentBack) && kept.behind.is_none())
                        // Only read, and nobody left who can vouch for it:
                        // its signer has gone, or has another key.
                        || (kept.problem == Some(HealthProblem::KeyChanged)
                            && !keeps(&kept.vault, &stored.person))
                })
                .map(|kept| (kept.vault.id.clone(), kept.fork_by_keeper == Some(true)))
                .collect();
            for (id, take_listed) in forgotten {
                if !take_listed {
                    stored.pins.gone.insert(id.clone());
                }
                stored.pins.vaults.remove(&id);
                stored.kept.retain(|kept| kept.vault.id != id);
                self.local.forget_space(&id)?;
            }
            let held: HashSet<String> = stored.kept.iter().map(|k| k.vault.id.clone()).collect();
            stored
                .pins
                .vaults
                .retain(|id, memory| memory.subject != person || held.contains(id));
            Ok(())
        })?;
        self.fetch_health(&listing).await
    }

    /// Lets go of what the phone remembers of who kept the vaults of a
    /// person: after this the next vault of theirs that the server lists is
    /// a first contact again, believed on the server's word, and what was
    /// refused for want of it is judged again. The person does this on
    /// purpose, when they know that the vaults were made anew, and before
    /// [`Core::health_forget_vaults`], which would bar what is refused for
    /// ever.
    ///
    /// The vaults of the person that others kept, and that this phone only
    /// reads, are let go of when something of theirs is refused: they are
    /// what the new ones replace, and they are the memory that refuses them.
    /// What this person keeps stays, with its memory.
    pub async fn health_forget_person(&self, person: String) -> Result<(), CoreError> {
        let listing = self.hold_listing().await;
        self.health_step(|_, stored| {
            let mine = super::keeping(&stored.kept, &stored.pins);
            let refused = stored
                .kept
                .iter()
                .any(|kept| kept.vault.person_id == person && !kept.trusted);
            if refused {
                let read_only: Vec<String> = stored
                    .kept
                    .iter()
                    .filter(|kept| {
                        kept.vault.person_id == person
                            && kept.trusted
                            && !mine.contains(&kept.vault.id)
                    })
                    .map(|kept| kept.vault.id.clone())
                    .collect();
                for id in read_only {
                    self.let_go(stored, &id)?;
                }
            }
            stored.pins.keepers_of.remove(&person);
            stored.pins.accepted.remove(&person);
            stored.pins.declined.remove(&person);
            // What is lost stays on the phone, but its memory does not
            // refuse the new vaults.
            let lost: HashSet<String> = stored
                .kept
                .iter()
                .filter(|kept| kept.problem == Some(HealthProblem::Missing))
                .map(|kept| kept.vault.id.clone())
                .collect();
            stored.pins.vaults.retain(|id, memory| {
                memory.subject != person || (mine.contains(id) && !lost.contains(id))
            });
            let effects = trust::rejudge(stored);
            self.apply(effects)
        })?;
        self.fetch_health(&listing).await
    }

    /// The person says that `keeper` set the vaults of the child `person` up
    /// with them: this phone takes `keeper` for a keeper of the child's
    /// vaults, and judges again what it refused, which is taken in as far as
    /// it is now believed. For the vaults that `HealthVault::signer` names,
    /// after the screen asked with the name in front of the person, and
    /// never by itself.
    ///
    /// Only for a child this person looks after, and only for somebody who
    /// signed a vault of the child that this phone refuses and whose key is
    /// believed (pinned, not `Changed`, no `Newcomer`; for one that is `New`
    /// the codes are compared first, see `VaultSigner::compare_first`) and
    /// who looks after the child by the household; else `NotAllowed`. Nothing is copied and
    /// nothing replaced: of two vaults of one area the first stays the vault.
    pub fn health_accept_keeper(&self, person: String, keeper: String) -> Result<(), CoreError> {
        self.keeper_answer(&person, &keeper, true)
    }

    /// The person says that they do not want `keeper` for a keeper of the
    /// child's vaults. Nothing else changes, but the vaults that `keeper`
    /// signed and this phone refuses are `erasable` from now on, as for a
    /// signer who cannot be taken. Under the same conditions as
    /// `health_accept_keeper`.
    pub fn health_decline_keeper(&self, person: String, keeper: String) -> Result<(), CoreError> {
        self.keeper_answer(&person, &keeper, false)
    }

    /// Brings back the vaults of `person` that this person keeps and that
    /// the server lost, each area by itself, on the person's command only
    /// (another keeper may have erased a vault on purpose). A vault this
    /// phone let go of is not made again.
    ///
    /// - For an area of which the server lists another vault of the person,
    ///   nothing is made: two vaults of one area would split the people who
    ///   use them for good. What the lost one holds is copied into the listed
    ///   one, and it is let go of.
    /// - Otherwise the vault is made again under the same id, with the
    ///   whole chain this phone holds, a grant for each member who was given
    ///   the key, and what this phone holds of it is sent again. A reader who
    ///   has left, or has another key now, gets one more roster without
    ///   them first, so that the server accepts the grants.
    /// - A vault that the server shows as a fork of what this phone holds (it
    ///   went back, and is no true prefix), whose newest roster this person
    ///   signed on another phone: what this phone holds is sealed anew with
    ///   its keys and sent, and the listed chain is taken over.
    ///
    /// Where the vault to bring back into has readers that the lost one did
    /// not have, the problem is `MoreReaders`: take them out first.
    ///
    /// The first error is returned at the end; the other areas are done.
    pub async fn health_restore_vaults(&self, person: String) -> Result<(), CoreError> {
        let listing = self.hold_listing().await;
        self.fetch_health(&listing).await?;
        let own = person == self.me()? && !self.is_child()?;
        let (ids, forked): (Vec<String>, Vec<String>) = self.unlocked(|_, stored| {
            let (kept, gone) = (&stored.kept, &stored.pins.gone);
            let of = |wanted: HealthProblem| {
                kept.iter()
                    .filter(|kept| {
                        kept.vault.person_id == person
                            && kept.trusted
                            && kept.problem == Some(wanted)
                            && !gone.contains(&kept.vault.id)
                    })
                    .map(|kept| kept.vault.id.clone())
                    .collect::<Vec<_>>()
            };
            // A vault that went back, and is no true prefix of what is held:
            // a fork (see `take_over_fork`).
            let forked = of(HealthProblem::WentBack)
                .into_iter()
                .filter(|id| stored.entry(id).is_some_and(|kept| kept.behind.is_none()))
                .collect();
            Ok((of(HealthProblem::Missing), forked))
        })?;
        // A server restored from before lists again what this phone erased
        // on purpose, and the server counts it: a vault made since could not
        // be brought back beside it. Erased once more, first; if that is
        // refused, nothing else is done.
        if !ids.is_empty() {
            self.erase_again(&person).await?;
        }
        let mut first = None;
        if !forked.is_empty() {
            let shown: Vaults = self.call("GET", health_paths::VAULTS, None::<&()>).await?;
            for id in forked {
                let Some(listed) = shown.vaults.iter().find(|vault| vault.id == id) else {
                    continue;
                };
                if let Err(error) = self.take_over_fork(&listing, own, listed.clone()).await {
                    if matches!(error, CoreError::Offline { .. } | CoreError::SignInRequired) {
                        return Err(error);
                    }
                    first.get_or_insert(error);
                }
            }
        }
        for id in ids {
            let mut done = self.restore_one(&listing, &person, own, &id).await;
            // The server has a vault of the person that this phone let go of,
            // and no longer knows: another phone of theirs made it anew.
            if matches!(&done, Err(CoreError::Server { status: 409, code, .. }) if code == "vaults_exist")
                && self.take_back_own(&listing, &person, own).await?
            {
                done = self.restore_one(&listing, &person, own, &id).await;
            }
            if let Err(error) = done {
                let stop = matches!(error, CoreError::Offline { .. } | CoreError::SignInRequired);
                first.get_or_insert(error);
                if stop {
                    break;
                }
            }
        }
        first.map_or(Ok(()), Err)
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
    /// A vault of a child that this phone does not believe at all
    /// (`Untrusted`, or `KeyChanged` of somebody who signed it, and never
    /// trusted) while it holds a grant to it and its
    /// roster lists this person as a keeper, and they look after the child
    /// by the household. The server counts such a vault, and the phone can
    /// use none of it: a keeper erases it for everybody
    /// (`health_erase_stranded`) so that the child can be set up anew.
    fn refused_keeping(&self, stored: &Stored, kept: &Kept) -> bool {
        let vault = &kept.vault;
        !kept.trusted
            && matches!(
                kept.problem,
                Some(HealthProblem::Untrusted | HealthProblem::KeyChanged)
            )
            && vault.grant.is_some()
            && vault.person_id != stored.person
            && keeps(vault, &stored.person)
            && self
                .is_guardian_of(&vault.person_id, &stored.person)
                .unwrap_or(false)
    }

    /// A vault of a child that this person keeps, of which the server shows a
    /// version that somebody signed who is no keeper in the one held here:
    /// they were taken out of it, and it is not taken on their word. Neither
    /// version leads anywhere on this phone, so a keeper who looks after the
    /// child may erase the vault for everybody and set the area up anew.
    fn foreign_fork(&self, stored: &Stored, kept: &Kept) -> bool {
        let vault = &kept.vault;
        kept.trusted
            && kept.problem == Some(HealthProblem::WentBack)
            && kept.fork_by_keeper == Some(false)
            && vault.person_id != stored.person
            && keeps(vault, &stored.person)
            && self
                .is_guardian_of(&vault.person_id, &stored.person)
                .unwrap_or(false)
    }

    /// A refused vault of a child that the person may erase for everybody
    /// (`health_erase_stranded`): this phone refuses it as in
    /// [`Core::refused_keeping`], and it was not signed by somebody whom the
    /// person could be asked about, or they said no to that.
    fn erasable(&self, session: &Session, stored: &Stored, kept: &Kept) -> bool {
        if self.foreign_fork(stored, kept) {
            return true;
        }
        self.refused_keeping(stored, kept)
            && self
                .acceptable_signer(session, stored, kept)
                .is_none_or(|(keeper, key, _)| {
                    stored
                        .pins
                        .declined
                        .get(&kept.vault.person_id)
                        .and_then(|declined| declined.get(&keeper))
                        == Some(&key)
                })
    }

    /// Who signed the newest roster of a refused vault of a child
    /// (`refused_keeping`), if the person may be asked about them: they keep
    /// the vault in that roster, their key is the one pinned here and the
    /// server shows it still (`Unverified` or `Verified`), they look after
    /// the child by the household,
    /// and taking them in gives every vault of theirs that this phone
    /// refuses an area of its own (see [`Core::areas_are_free`]): a yes that
    /// would only make second vaults of areas the phone has, or two vaults
    /// of one area, leads nowhere and takes the erasing away.
    ///
    /// The person, their key, and whether the codes have to be compared
    /// first: a phone that has never used their key (`New`) has it on the
    /// server's word alone, and a yes to a name would then be a yes to
    /// whatever key the server put beside it. `Changed` and `Newcomer` are
    /// not asked about: their own question comes first.
    fn acceptable_signer(
        &self,
        session: &Session,
        stored: &Stored,
        kept: &Kept,
    ) -> Option<(String, String, bool)> {
        if !self.refused_keeping(stored, kept) {
            return None;
        }
        let (signer, key) = trust::newest_signer(&kept.vault)?;
        let (believed, compare) = match stored.trust(&signer) {
            KeyTrust::Unverified | KeyTrust::Verified => (
                stored
                    .pins
                    .pins
                    .get(&signer)
                    .is_some_and(|pin| pin.key == key),
                false,
            ),
            KeyTrust::New => (stored.server_key(&signer) == Some(key.as_str()), true),
            _ => (false, false),
        };
        (signer != stored.person
            && believed
            && self.is_guardian_of(&kept.vault.person_id, &signer).ok()?
            && Self::areas_are_free(session, stored, &kept.vault.person_id, &signer))
        .then_some((signer, key, compare))
    }

    /// Whether the vaults of `child` that `signer` signed and this phone
    /// refuses are for areas that nothing else of the child on this phone has
    /// (a vault it holds, also a lost one) and that no two of them share. A
    /// grant that does not open says nothing: such a vault cannot be used
    /// anyway.
    fn areas_are_free(session: &Session, stored: &Stored, child: &str, signer: &str) -> bool {
        let held: HashSet<HealthArea> = stored
            .kept
            .iter()
            .filter(|kept| kept.vault.person_id == child)
            .filter_map(|kept| kept.area)
            .collect();
        let mut claimed = HashSet::new();
        stored
            .kept
            .iter()
            .filter(|kept| kept.vault.person_id == child && !kept.trusted)
            .filter(|kept| {
                trust::newest_signer(&kept.vault).is_some_and(|(person, _)| person == signer)
            })
            .filter_map(|kept| session.area_of(&kept.vault, &stored.person))
            .all(|area| !held.contains(&area) && claimed.insert(area))
    }

    /// The answer to "did `keeper` set these up?": yes takes them for a
    /// keeper of the child's vaults, no lets the vaults they signed be
    /// erased.
    fn keeper_answer(&self, child: &str, keeper: &str, yes: bool) -> Result<(), CoreError> {
        let me = self.me()?;
        if child == me
            || keeper == me
            || !self.is_guardian_of(child, &me)?
            || !self.is_guardian_of(child, keeper)?
        {
            return Err(problem(HealthProblem::NotAllowed));
        }
        self.unlocked(|session, stored| {
            // The key of the vaults that this keeper signed and that are
            // refused: nothing else is taken on their word.
            let key = stored
                .kept
                .iter()
                .filter(|kept| kept.vault.person_id == child)
                .filter_map(|kept| self.acceptable_signer(session, stored, kept))
                // A no needs no proof, a yes does.
                .find(|(signer, _, compare)| signer == keeper && !(yes && *compare))
                .map(|(_, key, _)| key)
                .ok_or_else(|| problem(HealthProblem::NotAllowed))?;
            if yes {
                stored
                    .pins
                    .accepted
                    .entry(child.to_owned())
                    .or_default()
                    .insert(keeper.to_owned(), key);
                if let Some(declined) = stored.pins.declined.get_mut(child) {
                    declined.remove(keeper);
                }
                let effects = trust::rejudge(stored);
                self.apply(effects)
            } else {
                stored
                    .pins
                    .declined
                    .entry(child.to_owned())
                    .or_default()
                    .insert(keeper.to_owned(), key);
                Ok(())
            }
        })
    }

    /// Erases on the server the vaults of `person` that this phone erased on
    /// purpose and that it lists again: the server was restored from before.
    /// Only ids of this phone's own erasing: what another keeper erased, or
    /// what this phone only let go of, is not touched. The server decides
    /// whether this person may still erase it, and its refusal is returned.
    async fn erase_again(&self, person: &str) -> Result<(), CoreError> {
        let erased = self.unlocked(|_, stored| Ok(stored.pins.erased.clone()))?;
        if erased.is_empty() {
            return Ok(());
        }
        let shown: Vaults = self.call("GET", health_paths::VAULTS, None::<&()>).await?;
        for vault in shown
            .vaults
            .iter()
            .filter(|vault| vault.person_id == person && erased.contains(&vault.id))
        {
            self.call_empty("DELETE", &vault_path(&vault.id, ""))
                .await?;
        }
        Ok(())
    }

    /// Takes back the person's own vaults that the server lists, that this
    /// phone let go of (but did not erase: `erased`), and that they signed
    /// themself with this key: another phone of theirs brought the area back
    /// under an id this phone had let go of after copying it into another
    /// vault, which that phone erased since. Only for a person's own vaults,
    /// and only after the server refused to make a vault beside them
    /// (`vaults_exist`). Whether anything was taken back.
    async fn take_back_own(
        &self,
        listing: &Listing<'_>,
        person: &str,
        own: bool,
    ) -> Result<bool, CoreError> {
        if !own {
            return Ok(false);
        }
        let shown: Vaults = self.call("GET", health_paths::VAULTS, None::<&()>).await?;
        let back = self.health_step(|_, stored| {
            let ids: Vec<String> = shown
                .vaults
                .iter()
                .filter(|vault| {
                    vault.person_id == person
                        && vault.grant.is_some()
                        && stored.pins.gone.contains(&vault.id)
                        && !stored.pins.erased.contains(&vault.id)
                        && trust::read(vault).is_ok_and(|chain| {
                            trust::signed_by(&chain, &stored.pins.person, &stored.pins.key)
                        })
                })
                .map(|vault| vault.id.clone())
                .collect();
            for id in &ids {
                stored.pins.gone.remove(id);
            }
            Ok(!ids.is_empty())
        })?;
        if back {
            self.fetch_health(listing).await?;
        }
        Ok(back)
    }

    /// One lost vault: copied into the vault that took its place, or made
    /// again.
    async fn restore_one(
        &self,
        listing: &Listing<'_>,
        person: &str,
        own: bool,
        id: &str,
    ) -> Result<(), CoreError> {
        enum Plan {
            Merged,
            Make { repair: bool },
        }
        let plan = self.unlocked(|session, stored| {
            let kept = stored
                .entry(id)
                .filter(|kept| kept.problem == Some(HealthProblem::Missing))
                .ok_or_else(|| problem(HealthProblem::NotAllowed))?
                .clone();
            let opened = session.opened_raw(id).map_err(problem)?;
            if !opened.can_write {
                return Err(problem(HealthProblem::NotAllowed));
            }
            let area = opened.area;
            let mut beside = stored.kept.iter().filter(|other| {
                other.vault.id != id && other.vault.person_id == person && other.area == Some(area)
            });
            if beside.next().is_some() {
                // Only a vault that is the vault of its area now, and whose
                // newest roster somebody signed who keeps the lost one, and
                // that nobody reads who could not read the lost one:
                // otherwise the server could list one of its own making and
                // have the entries sealed under a key it holds, or what was
                // written since would go to a reader of the old one.
                let mut near = stored.kept.iter().filter(|other| {
                    other.vault.id != id
                        && other.vault.person_id == person
                        && other.trusted
                        && other.problem.is_none()
                        && other.area == Some(area)
                });
                let target = near
                    .clone()
                    .find(|other| session.opened(&other.vault.id).is_ok());
                let Some(target) = target else {
                    // A listed vault that is not used because of its readers
                    // says so.
                    return Err(problem(
                        if near.any(|other| {
                            matches!(
                                session.opened(&other.vault.id),
                                Err(HealthProblem::MoreReaders)
                            )
                        }) {
                            HealthProblem::MoreReaders
                        } else {
                            HealthProblem::Untrusted
                        },
                    ));
                };
                trust::vouches(&target.vault, &kept.vault, &stored.pins, own).map_err(problem)?;
                let target = target.vault.id.clone();
                self.copy_entries(session, id, &target)?;
                self.let_go(stored, id)?;
                return Ok(Plan::Merged);
            }
            let chain = trust::read(&kept.vault).map_err(problem)?;
            let last = chain
                .rosters
                .last()
                .ok_or_else(|| problem(HealthProblem::Unreadable))?;
            let mut repair = false;
            for member in last.members.iter().filter(|member| member.given) {
                if member.person != stored.person
                    && !self.is_given(stored, person, &member.person, &member.key)?
                {
                    repair = true;
                }
            }
            Ok(Plan::Make { repair })
        })?;
        let Plan::Make { repair } = plan else {
            return Ok(());
        };
        if repair {
            self.change_members(listing, id, Members::Repair).await?;
        }
        let body = self.unlocked(|session, stored| {
            let kept = stored
                .entry(id)
                .ok_or_else(|| problem(HealthProblem::NotAllowed))?
                .clone();
            let opened = session.opened_raw(id).map_err(problem)?;
            let key = opened
                .keys
                .get(&opened.epoch)
                .ok_or_else(|| problem(HealthProblem::Unreadable))?;
            let chain = trust::read(&kept.vault).map_err(problem)?;
            let last = chain
                .rosters
                .last()
                .ok_or_else(|| problem(HealthProblem::Unreadable))?;
            let mut grants = Vec::new();
            for member in last.members.iter().filter(|member| member.given) {
                let place = GrantPlace {
                    vault: id,
                    epoch: last.epoch,
                    recipient: &member.person,
                };
                let to = PublicKey::from_text(&member.key).map_err(crypto)?;
                let sealed = seal_grant(key, opened.area.code(), &place, &to).map_err(crypto)?;
                grants.push(NewGrant {
                    person_id: member.person.clone(),
                    sealed: b64(&sealed),
                });
            }
            Ok(NewVaults {
                person_id: person.to_owned(),
                known: known_count(self, stored, person, own),
                vaults: vec![NewVault {
                    id: id.to_owned(),
                    epochs: kept.vault.epochs.clone(),
                    grants,
                }],
            })
        })?;
        // The server starts the vault empty: what this phone holds of it is
        // queued to be sent again, and it is read again from the start. That
        // comes first, in one step: an answer that is lost must not leave
        // the vault on the server empty and nothing waiting to fill it.
        self.local.restart_vault(id)?;
        match self.post_empty(health_paths::VAULTS, &body).await {
            // Another person's vault holds the id: this person's is made
            // under a new one.
            Err(CoreError::Server {
                status: 409, code, ..
            }) if code == "vault_id_taken" => {
                return self.restore_under_new_id(listing, person, id).await;
            }
            // A keeper erased it on purpose, or somebody says so: the copy
            // stays, and the vault stays lost. The person may let go of it.
            other => other?,
        }
        self.fetch_health(listing).await
    }

    /// A lost vault whose id another person's vault holds: a new vault of
    /// the area is made (its entries are sealed under its id, so they cannot
    /// move), and what the lost one holds is copied into it. The new one
    /// has the keepers who were given the key and are believed; readers are
    /// not carried over, and the person shares with them again.
    async fn restore_under_new_id(
        &self,
        listing: &Listing<'_>,
        person: &str,
        id: &str,
    ) -> Result<(), CoreError> {
        let (area, keepers) = self.unlocked(|session, stored| {
            let kept = stored
                .entry(id)
                .ok_or_else(|| problem(HealthProblem::NotAllowed))?
                .clone();
            let area = session.opened_raw(id).map_err(problem)?.area;
            let chain = trust::read(&kept.vault).map_err(problem)?;
            let last = chain
                .rosters
                .last()
                .ok_or_else(|| problem(HealthProblem::Unreadable))?;
            let (mut keepers, me) = (Vec::new(), stored.person.clone());
            for member in last
                .members
                .iter()
                .filter(|member| member.manages && member.given && member.person != me)
            {
                if self.is_given(stored, person, &member.person, &member.key)? {
                    keepers.push(member.person.clone());
                }
            }
            Ok((area, keepers))
        })?;
        let new = self
            .vault_create(listing, person, &keepers, &[area])
            .await?;
        self.unlocked(|session, stored| {
            // Only the vault just made: a server that hides it and lists
            // another of the area would have the entries sealed under a key
            // it holds.
            let made = stored
                .kept
                .iter()
                .find(|other| {
                    new.contains(&other.vault.id)
                        && other.trusted
                        && other.problem.is_none()
                        && other.area == Some(area)
                })
                .map(|other| other.vault.id.clone())
                .ok_or_else(|| problem(HealthProblem::Untrusted))?;
            self.copy_entries(session, id, &made)?;
            self.let_go(stored, id)
        })
    }

    /// A vault whose listed state is no step back from what this phone holds
    /// but a fork of it: another phone of this person went on from an older
    /// state, and the newest roster listed is this person's own. What this
    /// phone holds is sealed anew with the keys of the listed state and
    /// queued to be sent, and only then is the listed chain taken over. The
    /// same rule as for a lost vault applies to its readers (`MoreReaders`).
    /// Anything else is left as it is.
    async fn take_over_fork(
        &self,
        listing: &Listing<'_>,
        own: bool,
        listed: Vault,
    ) -> Result<(), CoreError> {
        let id = listed.id.clone();
        self.unlocked(|session, stored| {
            let Some(held) = stored
                .entry(&id)
                .filter(|kept| {
                    kept.trusted
                        && kept.problem == Some(HealthProblem::WentBack)
                        && kept.behind.is_none()
                        && kept.listed.is_none()
                })
                .cloned()
            else {
                return Ok(());
            };
            let mine = trust::read(&listed).is_ok_and(|chain| {
                trust::newest_signed_by(&chain, &stored.person, &stored.pins.key)
            });
            if !mine {
                return Ok(());
            }
            trust::vouches(&listed, &held.vault, &stored.pins, own).map_err(problem)?;
            let theirs = session
                .open_vault(&listed, &stored.person)
                .map_err(problem)?;
            // Judged on a copy first: once the entries are sealed anew, the
            // listed chain must be what this phone goes on with.
            let mut pins = stored.pins.clone();
            pins.vaults.remove(&id);
            trust::judge(&listed, &mut pins).map_err(problem)?;
            let ours = session.opened_raw(&id).map_err(problem)?;
            if ours.area != theirs.area {
                return Err(problem(HealthProblem::Unreadable));
            }
            let carry = |record: &str, slot: &str, sealed: &str| {
                if opens_with(&theirs, &id, record, slot, sealed) {
                    return Ok(None);
                }
                rekey_slot(ours, &theirs, &id, record, slot, sealed)
            };
            self.local.rekey_waiting(&id, carry)?;
            self.local.rekey_records(&id, carry)?;
            self.local.restart_vault(&id)?;
            let area = ours.area;
            stored.pins = pins;
            if let Some(kept) = stored.kept.iter_mut().find(|kept| kept.vault.id == id) {
                *kept = Kept::made(listed.clone(), Some(area));
            }
            Ok(())
        })?;
        self.fetch_health(listing).await
    }

    /// Lets go of a vault: its memory, the copy and what was not sent, and
    /// it is never taken again.
    fn let_go(&self, stored: &mut Stored, id: &str) -> Result<(), CoreError> {
        stored.pins.vaults.remove(id);
        stored.pins.gone.insert(id.to_owned());
        stored.kept.retain(|other| other.vault.id != id);
        self.local.forget_space(id)
    }

    /// Copies what the vault `from` holds into `into`, two vaults of one
    /// person and area, both open here. The records are merged as ever, and
    /// the stamps inside and out stay as they are where the slot allows it,
    /// so that copying twice changes nothing: a record that `into` has read
    /// already adds nothing, and one that differs is written as the slot of
    /// the device of its newest edit. Where that slot is `into`'s newest
    /// already, what is new is stamped with a new edit of this device.
    fn copy_entries(&self, session: &mut Session, from: &str, into: &str) -> Result<(), CoreError> {
        let (key, epoch) = {
            let opened = session.opened_raw(into).map_err(problem)?;
            if !opened.can_write {
                return Err(problem(HealthProblem::NotAllowed));
            }
            let key = opened
                .keys
                .get(&opened.epoch)
                .ok_or_else(|| problem(HealthProblem::Unreadable))?
                .clone();
            (key, opened.epoch)
        };
        let seal = |record: &str, slot: &str, inner: &Record| -> Result<Value, CoreError> {
            let plain =
                Zeroizing::new(serde_json::to_vec(inner).map_err(|_| CoreError::Invalid {
                    reason: "the record cannot be sealed".to_owned(),
                })?);
            let place = EntryPlace {
                vault: into,
                record,
                slot,
                epoch,
            };
            let sealed = seal_entry(&key, &place, &plain).map_err(crypto)?;
            Ok(Value::String(URL_SAFE_NO_PAD.encode(sealed)))
        };
        let held: std::collections::HashMap<String, Record> =
            self.local.all_records(into)?.into_iter().collect();
        for (id, outer_from) in self.local.all_records(from)? {
            let outer_into = held.get(&id).cloned().unwrap_or_default();
            let deleted = |outer: &Record| {
                outer
                    .versions()
                    .into_iter()
                    .find(|(name, _)| name.is_empty())
                    .map(|(_, stamp)| stamp)
            };
            if let Some(stamp) = deleted(&outer_from)
                && deleted(&outer_into).is_none_or(|held| held < stamp)
            {
                self.local
                    .queue_vault_op(into, &id, stamp, Change::Delete)?;
            }
            let (theirs, closed) = session.read(from, &id, &outer_from).map_err(problem)?;
            if closed > 0 {
                // What cannot be read here is never dropped: the lost vault
                // stays until it can.
                return Err(problem(HealthProblem::Unreadable));
            }
            let (ours, unreadable) = session.read(into, &id, &outer_into).map_err(problem)?;
            let mut merged = ours.clone();
            merged.merge(&theirs);
            if merged == ours {
                continue;
            }
            if unreadable > 0 {
                // What cannot be read is never overwritten.
                return Err(problem(HealthProblem::Unreadable));
            }
            let Some(latest) = merged.latest() else {
                continue;
            };
            let slot = format!("{:016x}", latest.device);
            let at = outer_into
                .live_at()
                .find(|(name, _, _)| *name == slot)
                .map(|(_, _, stamp)| stamp);
            if at.is_none_or(|at| at < latest) {
                let change = Change::Set {
                    field: slot.clone(),
                    value: seal(&id, &slot, &merged)?,
                };
                self.local.queue_vault_op(into, &id, latest, change)?;
                continue;
            }
            // The newest edit of `into` is the newest of all, so what is new
            // gets an edit of its own, made now.
            self.local
                .edit_with(into, &id, now_millis(), |stamp, outer| {
                    let slot = format!("{:016x}", stamp.device);
                    if !session.own_slot_opens(into, &id, &slot, outer) {
                        return Err(problem(HealthProblem::Unreadable));
                    }
                    let (mut now, _) = session.read(into, &id, outer).map_err(problem)?;
                    for (before, change) in theirs.all_ops() {
                        let mut probe = now.clone();
                        if probe.apply(before, &change)
                            && let Change::Set { field, value } = change
                        {
                            now.apply(stamp, &Change::Set { field, value });
                        }
                    }
                    Ok(Change::Set {
                        field: slot.clone(),
                        value: seal(&id, &slot, &now)?,
                    })
                })?;
        }
        Ok(())
    }

    /// The id of the vault of `person` for `area` that this phone may
    /// change.
    fn writable_vault(&self, person: &str, area: HealthArea) -> Result<String, CoreError> {
        self.unlocked(|session, stored| {
            let handle = find_vault(session, stored, person, area)?;
            if !handle.can_write {
                return Err(problem(HealthProblem::NotAllowed));
            }
            Ok(handle.id)
        })
    }

    /// The members of a roster other than this person, as the app shows
    /// them: all of them, also those the server does not list in the
    /// household, who may still hold the key.
    fn readers_of(&self, stored: &Stored, vault: &Vault) -> Result<Vec<VaultReader>, CoreError> {
        let Ok(chain) = trust::read(vault) else {
            return Ok(Vec::new());
        };
        let Some(last) = chain.rosters.last() else {
            return Ok(Vec::new());
        };
        let mut readers = Vec::new();
        for member in last.members.iter().filter(|m| m.person != stored.person) {
            let pinned = stored
                .pins
                .pins
                .get(&member.person)
                .map(|pin| pin.key.as_str());
            let server = stored.server_key(&member.person);
            readers.push(VaultReader {
                name: stored.pins.display_name(&member.person),
                known: self.shares_household(&vault.person_id, &member.person)?,
                trust: stored.trust(&member.person),
                person_id: member.person.clone(),
                needs_reshare: !member.given
                    || server != Some(member.key.as_str())
                    || pinned != Some(member.key.as_str()),
                manages: member.manages,
            });
        }
        Ok(readers)
    }

    /// Whether two people are in one household of this phone's person.
    pub(crate) fn shares_household(&self, a: &str, b: &str) -> Result<bool, CoreError> {
        Ok(a == b
            || self.households()?.iter().any(|household| {
                let has = |id: &str| household.members.iter().any(|m| m.person_id == id);
                has(a) && has(b)
            }))
    }

    /// Whether `person` is an admin or adult of a household that the child
    /// is a child in: somebody who may look after the child's vaults.
    pub(super) fn is_guardian_of(&self, child: &str, person: &str) -> Result<bool, CoreError> {
        Ok(self.households()?.iter().any(|household| {
            let role = |id: &str| {
                household
                    .members
                    .iter()
                    .find(|member| member.person_id == id)
                    .map(|member| member.role)
            };
            role(child) == Some(MemberRole::Child)
                && matches!(role(person), Some(MemberRole::Admin | MemberRole::Adult))
        }))
    }
}
