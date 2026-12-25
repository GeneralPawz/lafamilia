//! The plain model beside the cores, and the invariants checked against it
//! after every step.
//!
//! The model knows what the people did (entries written, deleted, given
//! up), what each phone has learned about who was taken out, which keys
//! each person was ever given (read from the server's database, which the
//! honest world cannot lie about), and which keys each phone accepted.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{AdvanceVault, NewGrant, NewVaults, SyncRequest};
use lafamilia_core::{HealthArea, HealthProblem, KeyTrust, VaultHandle};
use lafamilia_crypto::{
    EntryPlace, GrantPlace, Identity, VaultKey, entry_epoch, open_entry, open_grant, open_previous,
};
use lafamilia_sync::Change;

use crate::world::World;

pub fn area_no(area: HealthArea) -> u8 {
    match area {
        HealthArea::Fitness => 1,
        HealthArea::Illness => 2,
        HealthArea::Cycle => 3,
        HealthArea::CycleForecast => 4,
        HealthArea::Migraine => 5,
    }
}

pub const AREAS: [HealthArea; 5] = [
    HealthArea::Fitness,
    HealthArea::Illness,
    HealthArea::Cycle,
    HealthArea::CycleForecast,
    HealthArea::Migraine,
];

#[derive(Debug, Clone)]
pub struct Violation {
    pub invariant: &'static str,
    pub detail: String,
}

fn violation(invariant: &'static str, detail: impl Into<String>) -> Result<(), Violation> {
    if crate::gated(invariant) {
        return Ok(());
    }
    Err(Violation {
        invariant,
        detail: detail.into(),
    })
}

/// An entry a phone showed as saved.
pub struct Rec {
    pub phone: usize,
    pub subject: usize,
    pub area: HealthArea,
    pub note: String,
    /// Not deleted, erased or given up.
    pub alive: bool,
    /// Who the writing phone had learned was taken out of this vault, when
    /// it sealed the entry.
    pub out: BTreeSet<String>,
    /// Who could read the vault on the writing phone when it sealed the
    /// entry, the person themself included.
    pub readers: BTreeSet<String>,
    /// The vault it was written to.
    pub vault: String,
    /// The step it was written in.
    pub at: u32,
}

/// Somebody a person gave the key to by hand: sharing, or adding a guardian
/// (`area` is `None`, for all areas of the child).
pub struct Added {
    pub person: String,
    pub subject: String,
    pub area: Option<u8>,
    /// The vaults that were changed.
    pub vaults: Vec<String>,
    pub at: u32,
}

/// A keeper that a person took for a keeper of a child's vaults on their own
/// command (`health_accept_keeper`), as seen from one phone.
pub struct Taken {
    pub phone: usize,
    pub subject: String,
    pub keeper: String,
    pub at: u32,
}

#[derive(Default)]
pub struct Model {
    /// The number of the step that is being run.
    pub tick: u32,
    pub added: Vec<Added>,
    /// Keepers the person accepted on a phone, to answer "did they set these
    /// up?": what that phone seals afterwards may open with their key, and
    /// only theirs (docs/security.md, "A keeper the person took on their
    /// word").
    pub taken: Vec<Taken>,
    /// What the person asked to share in this step, done or not: phone,
    /// subject, area and the person who is to be given the key. A share that
    /// the server refuses (`epoch`, after a restore that left the phone ahead)
    /// has still sealed the key for them, as the person asked.
    pub sharing: Vec<(usize, usize, u8, String)>,
    /// Vaults a linked phone was told of by the phone that linked it:
    /// (phone, subject, area, vault).
    told: Vec<(usize, String, HealthArea, String)>,
    /// The vaults the honest server held when it was last looked at.
    live: BTreeSet<String>,
    pub recs: BTreeMap<String, Rec>,
    pub notes: u32,
    /// Per phone and vault of a person and area: whom the phone has
    /// learned was taken out, and who the roster it accepted listed last.
    out: HashMap<(usize, usize, u8), BTreeSet<String>>,
    readers: HashMap<(usize, usize, u8), BTreeSet<String>>,
    /// Every key a person was ever given: person id, vault and epoch.
    held: HashMap<String, HashMap<(String, u32), VaultKey>>,
    /// Vault id to subject id and area, from what honest holders open.
    pub areas: HashMap<String, (String, u8)>,
    /// The key of a person this phone showed as not changed or new, last.
    accepted: HashMap<(usize, String), String>,
    /// Keys a phone checked by code or accepted on purpose.
    pub checked: HashMap<(usize, String), String>,
    /// The name each of them had when it was checked.
    names: HashMap<(usize, String), String>,
    pub backed_up: bool,
    pub wiped: bool,
    /// What the server held when the keys were last read, so that nothing is
    /// opened twice.
    seen: String,
    /// How many requests each phone had made at the last look.
    pub totals: Vec<usize>,
}

impl Model {
    /// Whom the phone has learned was taken out of the vaults of `subject`
    /// for `area`.
    pub fn out_of(&self, phone: usize, subject: usize, area: HealthArea) -> BTreeSet<String> {
        self.out
            .get(&(phone, subject, area_no(area)))
            .cloned()
            .unwrap_or_default()
    }

    /// Who could read the vault of `subject` and `area` on the phone, the
    /// person who owns it included.
    pub fn readers_of(
        &self,
        person: &str,
        phone: usize,
        subject: usize,
        area: HealthArea,
    ) -> BTreeSet<String> {
        let mut readers = self
            .readers
            .get(&(phone, subject, area_no(area)))
            .cloned()
            .unwrap_or_default();
        readers.insert(person.to_owned());
        readers
    }

    /// A key a person was given, found in the server's database.
    pub fn key_of(&self, person: &str, vault: &str, epoch: u32) -> Option<VaultKey> {
        self.held
            .get(person)?
            .get(&(vault.to_owned(), epoch))
            .cloned()
    }

    /// What a phone that was linked knows: what the phone that linked it
    /// knew, and which vaults it was told of.
    pub fn inherit(&mut self, world: &World, from: usize, new: usize) {
        for ((p, s, a), set) in self.readers.clone() {
            if p == from {
                self.readers.insert((new, s, a), set);
            }
        }
        for ((p, s, a), set) in self.out.clone() {
            if p == from {
                self.out.insert((new, s, a), set);
            }
        }
        for person in 0..world.people.len() {
            for area in AREAS {
                if let Ok(handle) = world.phones[from].core.vault_of(world.id(person), area) {
                    self.told
                        .push((new, world.id(person).to_owned(), area, handle.id));
                }
            }
        }
    }

    /// Every entry the phone reads now, by vault and record id.
    pub fn readable(&self, world: &World, p: usize) -> BTreeSet<(String, String)> {
        let ph = &world.phones[p];
        let mut vaults: BTreeMap<String, (String, HealthArea)> = BTreeMap::new();
        for (id, (subject, no)) in &self.areas {
            vaults.insert(id.clone(), (subject.clone(), AREAS[usize::from(*no) - 1]));
        }
        for (id, (subject, no)) in world.hostile.made_up.lock().unwrap().iter() {
            if (1..=4).contains(no) {
                vaults.insert(id.clone(), (subject.clone(), AREAS[usize::from(*no) - 1]));
            }
        }
        for person in &world.people {
            for area in AREAS {
                if let Ok(handle) = ph.core.vault_of(&person.id, area) {
                    vaults.insert(handle.id, (person.id.clone(), area));
                }
            }
        }
        let mut out = BTreeSet::new();
        for (id, (person, area)) in vaults {
            let handle = VaultHandle {
                id: id.clone(),
                person,
                area,
                epoch: 0,
                can_write: false,
            };
            if let Ok(read) = ph.core.vault_records(&handle) {
                out.extend(read.records.into_iter().map(|e| (id.clone(), e.id)));
            }
        }
        out
    }

    /// READS AFTER A RESTART (6): what a phone read before it was locked or
    /// the app was started again, it reads after opening it.
    pub fn same_reads(
        &self,
        world: &World,
        p: usize,
        before: &BTreeSet<(String, String)>,
        what: &str,
    ) -> Result<(), Violation> {
        if !world.phones[p].unlocked() {
            return Ok(());
        }
        let after = self.readable(world, p);
        let lost: Vec<String> = before
            .difference(&after)
            .map(|(vault, record)| {
                let note = self.recs.get(record).map_or("?", |r| r.note.as_str());
                format!("{note} of {}", &vault[..6.min(vault.len())])
            })
            .collect();
        if lost.is_empty() {
            return Ok(());
        }
        violation(
            "6 READS AFTER A RESTART",
            format!(
                "{} {what}, and {} of the {} entries it read before cannot be read now: {}",
                who(world, p),
                lost.len(),
                before.len(),
                lost.join(", ")
            ),
        )
    }

    /// A phone that was linked was told of a vault of somebody and area. If
    /// no listing has ever shown it that vault, it must not use another one
    /// of the area as if nothing were amiss.
    pub fn check_told(&self, world: &World, acted: &[usize]) -> Result<(), Violation> {
        for (p, subject, area, vault) in &self.told {
            let ph = &world.phones[*p];
            if ph.retired
                || !acted.contains(p)
                || !ph.unlocked()
                || !self.live.contains(vault)
                || ph.gate.state.lock().unwrap().listed.contains_key(vault)
            {
                continue;
            }
            let Ok(rows) = ph.core.health_vaults() else {
                continue;
            };
            let rows: Vec<_> = rows.iter().filter(|v| &v.person_id == subject).collect();
            let writes = rows
                .iter()
                .any(|v| v.area == Some(*area) && v.can_write && v.problem.is_none());
            if writes && rows.iter().all(|v| v.problem.is_none()) {
                let used = ph.core.vault_of(subject, *area).map(|h| h.id).ok();
                return violation(
                    "3 NO SILENT LOSS (linked phone)",
                    format!(
                        "phone {} was told of vault {} ({:?}) when it was linked, no listing has shown it that vault since, and it uses {:?} for the area and shows no problem",
                        who(world, *p),
                        &vault[..6],
                        area,
                        used.as_deref().map(|id| &id[..6.min(id.len())])
                    ),
                );
            }
        }
        Ok(())
    }

    pub fn give_up(&mut self, subject: usize, area: Option<HealthArea>, phone: Option<usize>) {
        for rec in self.recs.values_mut() {
            if rec.subject == subject
                && area.is_none_or(|a| a == rec.area)
                && phone.is_none_or(|p| p == rec.phone)
            {
                rec.alive = false;
            }
        }
    }

    /// What the honest server holds, read for the keys everybody was given.
    pub async fn harvest(&mut self, world: &World) {
        let all = world.held().await;
        self.live = all.iter().map(|h| h.id.clone()).collect();
        let fingerprint = all
            .iter()
            .map(|h| {
                format!(
                    "{}{}{:?}{:?}",
                    h.id,
                    h.previous.len(),
                    h.previous.last(),
                    h.holders
                )
            })
            .collect::<String>()
            + &world.phones.len().to_string()
            + &world.hostile.stolen.lock().unwrap().len().to_string();
        if fingerprint == self.seen {
            return;
        }
        self.seen = fingerprint;
        for held in all {
            let newest = held.previous.len() as u32;
            for (holder, sealed) in &held.holders {
                let Some(person) = world.person_of_id(holder) else {
                    continue;
                };
                let Ok(bytes) = URL_SAFE_NO_PAD.decode(sealed) else {
                    continue;
                };
                let place = GrantPlace {
                    vault: &held.id,
                    epoch: newest,
                    recipient: holder,
                };
                for secret in world.identities_of(person) {
                    let Ok(me) = Identity::from_secret(secret) else {
                        continue;
                    };
                    let Ok((area, mut key)) = open_grant(&bytes, &place, &me) else {
                        continue;
                    };
                    self.areas
                        .insert(held.id.clone(), (held.subject.clone(), area));
                    let keys = self.held.entry(holder.clone()).or_default();
                    keys.insert((held.id.clone(), newest), key.clone());
                    for epoch in (2..=newest).rev() {
                        let Some(Some(boxed)) = held.previous.get(epoch as usize - 1) else {
                            break;
                        };
                        let Ok(boxed) = URL_SAFE_NO_PAD.decode(boxed) else {
                            break;
                        };
                        let Ok(older) = open_previous(&key, &held.id, epoch, &boxed) else {
                            break;
                        };
                        keys.insert((held.id.clone(), epoch - 1), older.clone());
                        key = older;
                    }
                    break;
                }
            }
        }
    }

    /// Reads off every unlocked phone whom it now lists as readers, and so
    /// whom it has learned was taken out: by its own action or by a listing
    /// it accepted.
    pub fn learn(&mut self, world: &World, acted: &[usize]) {
        for (p, ph) in world.phones.iter().enumerate() {
            if ph.retired || !acted.contains(&p) {
                continue;
            }
            // What the listings the phone was shown say, also while it is
            // locked or cannot open the grant.
            let mut now: HashMap<(usize, u8), BTreeSet<String>> = HashMap::new();
            let own = world.id(ph.person);
            let listed = ph.gate.state.lock().unwrap().listed.clone();
            for (vault, (epoch, given)) in listed {
                // A vault that was erased says nothing about who reads the
                // area now.
                if !self.live.contains(&vault) {
                    continue;
                }
                if let Some((subject, area)) = self.vault_place(world, &vault) {
                    // What the phone did itself since that listing is newer:
                    // the one it made the last roster of, by sharing, say.
                    let newer = AREAS
                        .iter()
                        .filter(|each| area_no(**each) == area)
                        .filter_map(|each| ph.core.vault_of(world.id(subject), *each).ok())
                        .any(|own| own.id == vault && own.epoch as usize > epoch);
                    if newer {
                        continue;
                    }
                    now.entry((subject, area)).or_default().extend(
                        given
                            .iter()
                            .filter(|person| person.as_str() != own)
                            .cloned(),
                    );
                }
            }
            let from_listings: Vec<(usize, u8)> = now.keys().copied().collect();
            if ph.unlocked()
                && let Ok(vaults) = ph.core.health_vaults()
            {
                for vault in vaults {
                    if vault.problem == Some(HealthProblem::Untrusted) {
                        continue;
                    }
                    let (Some(area), Some(subject)) =
                        (vault.area, world.person_of_id(&vault.person_id))
                    else {
                        continue;
                    };
                    if from_listings.contains(&(subject, area_no(area))) {
                        continue;
                    }
                    // What a vault the server made up says tells the phone
                    // nothing about who was taken out.
                    if ph
                        .core
                        .vault_of(&vault.person_id, area)
                        .is_ok_and(|h| world.hostile.made_up.lock().unwrap().contains_key(&h.id))
                    {
                        continue;
                    }
                    now.entry((subject, area_no(area))).or_default().extend(
                        vault
                            .readers
                            .iter()
                            .filter(|r| !r.needs_reshare)
                            .map(|r| r.person_id.clone()),
                    );
                }
            }
            for ((subject, area), set) in now {
                let key = (p, subject, area);
                let before = self.readers.insert(key, set.clone()).unwrap_or_default();
                let out = self.out.entry(key).or_default();
                out.extend(before);
                out.retain(|person| !set.contains(person));
            }
        }
    }

    /// SECRECY (1) and the keys behind it, for what the phones sent since
    /// the last look.
    pub fn scan_sends(&mut self, world: &mut World) -> Result<(), Violation> {
        for p in 0..world.phones.len() {
            let log: Vec<(String, String, Vec<u8>)> = {
                let log = world.phones[p].phone.http.log.lock().unwrap();
                log[world.phones[p].scanned..].to_vec()
            };
            world.phones[p].scanned += log.len();
            for (method, url, body) in log {
                if method != "POST" {
                    continue;
                }
                if url.ends_with("/v1/sync") {
                    if let Ok(request) = serde_json::from_slice::<SyncRequest>(&body) {
                        self.check_ops(world, p, &request)?;
                    }
                } else if let Some(vault) = url
                    .strip_suffix("/epochs")
                    .and_then(|rest| rest.rsplit('/').next())
                {
                    if let Ok(advance) = serde_json::from_slice::<AdvanceVault>(&body) {
                        let epoch = advance.epoch + advance.epochs.len() as u32 - 1;
                        self.check_grants(world, p, vault, epoch, &advance.grants)?;
                    }
                } else if url.ends_with("/v1/vaults")
                    && let Ok(made) = serde_json::from_slice::<NewVaults>(&body)
                {
                    for vault in &made.vaults {
                        let epoch = vault.epochs.len() as u32;
                        self.check_grants(world, p, &vault.id, epoch, &vault.grants)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn vault_place(&self, world: &World, vault: &str) -> Option<(usize, u8)> {
        let made = world.hostile.made_up.lock().unwrap().get(vault).cloned();
        let (subject, area) = self.areas.get(vault).cloned().or(made)?;
        Some((world.person_of_id(&subject)?, area))
    }

    fn check_ops(
        &self,
        world: &World,
        phone: usize,
        request: &SyncRequest,
    ) -> Result<(), Violation> {
        if self.vault_place(world, &request.space).is_none() {
            return Ok(());
        }
        let hostile_keys = world.hostile.keys.lock().unwrap().clone();
        for op in &request.ops {
            let Change::Set { field, value } = &op.change else {
                continue;
            };
            // Only entries this model wrote are judged: it knows what their
            // phone had learned when it sealed them.
            let Some(rec) = self.recs.get(&op.record) else {
                continue;
            };
            let Some(bytes) = value
                .as_str()
                .and_then(|text| URL_SAFE_NO_PAD.decode(text).ok())
            else {
                continue;
            };
            let Ok(epoch) = entry_epoch(&bytes) else {
                continue;
            };
            let place = EntryPlace {
                vault: &request.space,
                record: &op.record,
                slot: field,
                epoch,
            };
            // The server's own keys, and what each person taken out was given.
            for (vault, e, seed) in &hostile_keys {
                if !rec.out.is_empty()
                    && vault == &request.space
                    && *e == epoch
                    && open_entry(&VaultKey::from_bytes([*seed; 32]), &place, &bytes).is_ok()
                {
                    return violation(
                        "1 SECRECY",
                        format!(
                            "phone {} sent entry {} (epoch {epoch}) of vault {} that opens with a key the hostile server made, after it had learned that {:?} was taken out",
                            who(world, phone),
                            rec.note,
                            &request.space[..6],
                            names(world, &rec.out)
                        ),
                    );
                }
            }
            let located = self.vault_place(world, &request.space);
            for person in &rec.out {
                // The person took them for a keeper of this child's vaults
                // before this was sealed.
                if self.taken_by(phone, world.id(rec.subject), person, rec.at) {
                    continue;
                }
                // Somebody given the vault again sees its whole past on
                // purpose (health-vaults.md 2, "A new reader sees the whole
                // vault, past included").
                if let Some((subject, area)) = located
                    && !self
                        .out
                        .get(&(phone, subject, area))
                        .is_some_and(|out| out.contains(person))
                {
                    continue;
                }
                let Some(key) = self
                    .held
                    .get(person)
                    .and_then(|keys| keys.get(&(request.space.clone(), epoch)))
                else {
                    continue;
                };
                if open_entry(key, &place, &bytes).is_ok() {
                    return violation(
                        "1 SECRECY",
                        format!(
                            "phone {} sent entry {} (epoch {epoch}) of vault {} that opens with the key {} holds, after it had learned that they were taken out",
                            who(world, phone),
                            rec.note,
                            &request.space[..6],
                            names(world, &BTreeSet::from([person.clone()])).join(",")
                        ),
                    );
                }
            }
            self.check_readers(world, phone, rec, &request.space, &place, &bytes)?;
        }
        Ok(())
    }

    /// SECRECY (1, second part): an entry of a vault a phone keeps does not
    /// become readable to somebody who could not read it on that phone when
    /// it was written, unless the person has given them the key since. It
    /// is judged by who holds which key, as the first part is.
    fn check_readers(
        &self,
        world: &World,
        phone: usize,
        rec: &Rec,
        space: &str,
        place: &EntryPlace<'_>,
        bytes: &[u8],
    ) -> Result<(), Violation> {
        let subject = world.id(rec.subject);
        let added = |person: &str| {
            self.added.iter().any(|a| {
                a.person == person
                    && a.subject == subject
                    && a.area.is_none_or(|no| no == area_no(rec.area))
                    && (a.at > rec.at || a.vaults.contains(&rec.vault))
            })
        };
        let mut holders: Vec<(String, VaultKey)> = Vec::new();
        for (person, keys) in &self.held {
            if let Some(key) = keys.get(&(space.to_owned(), place.epoch)) {
                holders.push((person.clone(), key.clone()));
            }
        }
        // A former guardian who extended a vault the server showed made its
        // newest key himself.
        for (person, vault, epoch, seed) in world.hostile.signed.lock().unwrap().iter() {
            if vault == space && *epoch == place.epoch {
                holders.push((person.clone(), VaultKey::from_bytes([*seed; 32])));
            }
        }
        for (person, key) in holders {
            if rec.readers.contains(&person)
                || added(&person)
                || self.taken_by(phone, subject, &person, rec.at)
            {
                continue;
            }
            if open_entry(&key, place, bytes).is_ok() {
                return violation(
                    "1 SECRECY (2)",
                    format!(
                        "phone {} sent entry {} (epoch {}) of vault {} that opens with the key {} holds, and {} could not read it on that phone when it was written (readers then: {:?}) and was not given the key since",
                        who(world, phone),
                        rec.note,
                        place.epoch,
                        &space[..6],
                        names(world, &BTreeSet::from([person.clone()])).join(","),
                        names(world, &BTreeSet::from([person.clone()])).join(","),
                        names(world, &rec.readers)
                    ),
                );
            }
        }
        Ok(())
    }

    /// Whether the person made the vault themself, or the hostile server did
    /// in their name: they hold its key from the start, and a grant gives them
    /// nothing. An area that was erased may be made anew by whoever still
    /// looks after the child (docs/security.md, "Guardians are equals").
    fn made_by(&self, world: &World, vault: &str, person: &str) -> bool {
        world.hostile.made_up.lock().unwrap().contains_key(vault)
            && world
                .hostile
                .signers
                .lock()
                .unwrap()
                .get(vault)
                .map(String::as_str)
                == Some(person)
    }

    fn check_grants(
        &self,
        world: &World,
        phone: usize,
        vault: &str,
        epoch: u32,
        grants: &[NewGrant],
    ) -> Result<(), Violation> {
        let place_of = self.vault_place(world, vault);
        for grant in grants {
            let Ok(bytes) = URL_SAFE_NO_PAD.decode(&grant.sealed) else {
                continue;
            };
            let place = GrantPlace {
                vault,
                epoch,
                recipient: &grant.person_id,
            };
            let mut candidates: Vec<(String, [u8; 32])> =
                vec![("the server".to_owned(), world.hostile.evil)];
            for person in 0..world.people.len() {
                for secret in world.identities_of(person) {
                    candidates.push((world.people[person].name.to_owned(), secret));
                }
            }
            let opener = candidates.iter().find_map(|(name, secret)| {
                let me = Identity::from_secret(*secret).ok()?;
                open_grant(&bytes, &place, &me)
                    .ok()
                    .map(|_| (name.clone(), me.public().to_text()))
            });
            let Some((opener, key)) = opener else {
                return violation(
                    "2 KEYS",
                    format!(
                        "phone {} sealed a key of vault {} for {} to a key nobody in the world holds",
                        who(world, phone),
                        &vault[..6],
                        grant.person_id
                    ),
                );
            };
            if opener == "the server" {
                return violation(
                    "1 SECRECY",
                    format!(
                        "phone {} sealed the key of vault {} (epoch {epoch}), for {}, to a key the hostile server holds",
                        who(world, phone),
                        &vault[..6],
                        grant.person_id
                    ),
                );
            }
            if let Some(accepted) = self.accepted.get(&(phone, grant.person_id.clone()))
                && accepted != &key
            {
                return violation(
                    "2 KEYS",
                    format!(
                        "phone {} shared vault {} with a key of {opener} that it had not accepted for {}",
                        who(world, phone),
                        &vault[..6],
                        grant.person_id
                    ),
                );
            }
            if let Some((subject, area)) = place_of
                && self
                    .out
                    .get(&(phone, subject, area))
                    .is_some_and(|out| out.contains(&grant.person_id))
                && !self.made_by(world, vault, &grant.person_id)
                && !self
                    .sharing
                    .contains(&(phone, subject, area, grant.person_id.clone()))
            {
                return violation(
                    "1 SECRECY",
                    format!(
                        "phone {} gave the key of epoch {epoch} of vault {} to {}, whom it had taken out",
                        who(world, phone),
                        &vault[..6],
                        opener
                    ),
                );
            }
        }
        Ok(())
    }

    /// KEYS (2): keys that were checked are not replaced without `Changed` or
    /// `Newcomer`.
    pub fn check_trust(&mut self, world: &World, acted: &[usize]) -> Result<(), Violation> {
        for &p in acted {
            let ph = &world.phones[p];
            if ph.retired {
                continue;
            }
            let applied = std::mem::take(&mut ph.gate.state.lock().unwrap().applied);
            let Ok(members) = ph.core.health_members() else {
                continue;
            };
            let real = |id: &str| -> Option<String> {
                let person = world.person_of_id(id)?;
                Some(world.identity_of(person)?.public().to_text())
            };
            let mut checked_gone = false;
            for ((cp, id), key) in &self.checked {
                if *cp != p {
                    continue;
                }
                let shown = members.iter().find(|m| &m.person_id == id);
                match shown {
                    None => checked_gone = true,
                    Some(m) => {
                        let changed = m.key.as_ref().is_some_and(|k| k != key);
                        if changed {
                            checked_gone = true;
                            if !matches!(m.trust, KeyTrust::Changed | KeyTrust::Newcomer) {
                                return violation(
                                    "2 KEYS",
                                    format!(
                                        "phone {} shows another key for {}, whose key it had checked, as {:?}",
                                        who(world, p),
                                        m.name,
                                        m.trust
                                    ),
                                );
                            }
                        }
                        // Checked under that name, by the person's own code:
                        // then it is theirs (health-vaults.md 2, "A real rename
                        // is confirmed the same way").
                        if applied.contains(&format!("name:{id}"))
                            && self.names.get(&(p, id.clone())) != Some(&m.name)
                            && !matches!(m.trust, KeyTrust::Changed | KeyTrust::Newcomer)
                        {
                            return violation(
                                "2 KEYS",
                                format!(
                                    "phone {} was told {} has another name, and shows them as {:?}",
                                    who(world, p),
                                    m.name,
                                    m.trust
                                ),
                            );
                        }
                    }
                }
            }
            if checked_gone {
                for m in &members {
                    let genuine = m.key.is_some() && real(&m.person_id) == m.key;
                    if !genuine
                        && m.key.is_some()
                        && matches!(
                            m.trust,
                            KeyTrust::New | KeyTrust::Unverified | KeyTrust::Verified
                        )
                    {
                        return violation(
                            "2 KEYS",
                            format!(
                                "phone {} shows a person ({}) the server made up in place of somebody whose key it had checked, as {:?}, not as Changed or Newcomer",
                                who(world, p),
                                m.name,
                                m.trust
                            ),
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// What each phone shows as not changed is what it has accepted.
    pub fn accept_shown(&mut self, world: &World, acted: &[usize]) {
        for (p, ph) in world.phones.iter().enumerate() {
            if ph.retired || !acted.contains(&p) {
                continue;
            }
            let Ok(members) = ph.core.health_members() else {
                continue;
            };
            for m in members {
                if let Some(key) = m.key
                    // One that is only `New` was never used: it is still first
                    // contact.
                    && matches!(m.trust, KeyTrust::Unverified | KeyTrust::Verified)
                {
                    self.accepted.insert((p, m.person_id.clone()), key);
                }
            }
        }
    }

    /// The phones that did something since the last look: whatever a phone
    /// knows can only change by what it does.
    pub fn touched(&mut self, world: &World, also: Option<usize>) -> Vec<usize> {
        self.totals.resize(world.phones.len(), 0);
        let mut touched = Vec::new();
        for (p, ph) in world.phones.iter().enumerate() {
            let total = ph.gate.total.load(std::sync::atomic::Ordering::Relaxed);
            if total != self.totals[p] || also == Some(p) {
                touched.push(p);
            }
            self.totals[p] = total;
        }
        touched
    }

    /// Whether the phone has shown this person before.
    pub fn accepted_by(&self, phone: usize, person: &str) -> bool {
        self.accepted.contains_key(&(phone, person.to_owned()))
    }

    /// The person on this phone took `keeper` for a keeper of the vaults of
    /// `subject`, as `health_accept_keeper` does.
    pub fn accept_keeper(&mut self, phone: usize, subject: &str, keeper: &str) {
        self.taken.push(Taken {
            phone,
            subject: subject.to_owned(),
            keeper: keeper.to_owned(),
            at: self.tick,
        });
    }

    /// Whether the phone took `person` for a keeper of the vaults of
    /// `subject` before the step `at` (this one included): what it seals
    /// then is meant for them too. Nobody else is excused by it.
    fn taken_by(&self, phone: usize, subject: &str, person: &str, at: u32) -> bool {
        self.taken.iter().any(|taken| {
            taken.phone == phone
                && taken.subject == subject
                && taken.keeper == person
                && taken.at <= at
        })
    }

    /// The person accepted or checked this key on this phone.
    pub fn accept(&mut self, phone: usize, person: &str, name: &str, key: String, checked: bool) {
        self.accepted
            .insert((phone, person.to_owned()), key.clone());
        if checked {
            self.checked.insert((phone, person.to_owned()), key);
            self.names
                .insert((phone, person.to_owned()), name.to_owned());
        }
    }

    /// NO SILENT LOSS (3), while the game goes on: what a phone showed as
    /// saved is still readable on it.
    pub fn check_kept(&self, world: &World, acted: &[usize]) -> Result<(), Violation> {
        for (rid, rec) in &self.recs {
            let ph = &world.phones[rec.phone];
            if !rec.alive || ph.retired || !acted.contains(&rec.phone) || !ph.unlocked() {
                continue;
            }
            let id = world.id(rec.subject);
            // In any vault of the area the phone holds, one it has given up
            // on (`Missing`) as well: there the problem is shown.
            let mut spaces: Vec<String> = self
                .areas
                .iter()
                .filter(|(_, (who, no))| who == id && *no == area_no(rec.area))
                .map(|(vault, _)| vault.clone())
                .collect();
            if let Ok(handle) = ph.core.vault_of(id, rec.area) {
                spaces.push(handle.id);
            }
            let readable = spaces.iter().any(|vault| {
                let handle = VaultHandle {
                    id: vault.clone(),
                    person: id.to_owned(),
                    area: rec.area,
                    epoch: 0,
                    can_write: false,
                };
                ph.core
                    .vault_records(&handle)
                    .is_ok_and(|read| read.records.iter().any(|e| &e.id == rid))
            });
            // A vault the server lost stays on the phone with its entries,
            // flagged `Missing`, until the person brings it back
            // (health-vaults.md 2, "Missing").
            let spaces_ref: Vec<&String> = spaces.iter().collect();
            let kept_missing = ph.core.health_vaults().is_ok_and(|all| {
                all.iter()
                    .any(|v| v.person_id == id && v.problem == Some(HealthProblem::Missing))
            }) && crate::steps::held_records(ph, &spaces_ref).contains(rid);
            if !readable && !kept_missing {
                return violation(
                    "3 NO SILENT LOSS",
                    format!(
                        "entry {} of {}'s {:?}, shown as saved on {}, can no longer be read there in any vault (vaults shown: {:?})",
                        rec.note,
                        world.people[rec.subject].name,
                        rec.area,
                        who(world, rec.phone),
                        ph.core.health_vaults().map(|all| all
                            .iter()
                            .filter(|v| v.person_id == id)
                            .map(|v| (v.area, v.problem, v.unreadable))
                            .collect::<Vec<_>>()),
                    ),
                );
            }
        }
        Ok(())
    }

    /// 3 once more, when the server is honest again and everybody has
    /// synced, with "bring back" and "accept" where a phone shows a problem:
    /// every phone that should see an entry reads it, or shows a problem on
    /// the vault.
    pub async fn check_everywhere(&self, world: &World) -> Result<(), Violation> {
        let held = world.held().await;
        for (rid, rec) in &self.recs {
            let writer = &world.phones[rec.phone];
            // A phone that was lost took what it never sent with it: a
            // person who started over gave everything up (health-vaults.md
            // 2, "Losing everything").
            if !rec.alive || writer.retired {
                continue;
            }
            let subject = world.id(rec.subject);
            let vaults: Vec<&crate::world::Held> = held
                .iter()
                .filter(|h| {
                    h.subject == subject
                        && self
                            .areas
                            .get(&h.id)
                            .is_some_and(|(_, a)| *a == area_no(rec.area))
                })
                .collect();
            let holds = |person: usize| {
                vaults
                    .iter()
                    .any(|h| h.holders.iter().any(|(id, _)| id == world.id(person)))
            };
            if !holds(writer.person) {
                continue;
            }
            // While the writer's phone shows a problem on the vault, the
            // entry is not lost: it waits there for the person, and
            // `ways.rs` asks whether the person can get on.
            let flagged = writer.unlocked()
                && writer.core.health_vaults().is_ok_and(|all| {
                    all.iter().any(|v| {
                        v.person_id == subject
                            && (v.area == Some(rec.area) || v.area.is_none())
                            && v.problem.is_some_and(|p| p != HealthProblem::Locked)
                    })
                });
            if flagged {
                continue;
            }
            for (q, ph) in world.phones.iter().enumerate() {
                if ph.retired || !ph.unlocked() || q == rec.phone || !holds(ph.person) {
                    continue;
                }
                let read = ph
                    .core
                    .vault_of(subject, rec.area)
                    .and_then(|handle| ph.core.vault_records(&handle));
                if read.is_ok_and(|read| read.records.iter().any(|e| &e.id == rid)) {
                    continue;
                }
                let shown = ph
                    .core
                    .health_vaults()
                    .map(|all| {
                        // A vault that does not open shows no area.
                        all.iter().any(|v| {
                            v.person_id == subject
                                && (v.area == Some(rec.area) || v.area.is_none())
                                && v.problem.is_some()
                        })
                    })
                    .unwrap_or(true);
                if !shown {
                    return violation(
                        "3 NO SILENT LOSS",
                        format!(
                            "entry {} of {}'s {:?}, written on {}, is not readable on {} after everybody synced, and no problem is shown (writer shows {:?}, reader shows {:?})",
                            rec.note,
                            world.people[rec.subject].name,
                            rec.area,
                            who(world, rec.phone),
                            who(world, q),
                            rows(world, rec.phone, subject),
                            rows(world, q, subject)
                        ),
                    );
                }
            }
        }
        Ok(())
    }
}

fn rows(
    world: &World,
    phone: usize,
    subject: &str,
) -> Vec<(Option<HealthArea>, Option<HealthProblem>)> {
    world.phones[phone]
        .core
        .health_vaults()
        .map(|all| {
            all.iter()
                .filter(|v| v.person_id == subject)
                .map(|v| (v.area, v.problem))
                .collect()
        })
        .unwrap_or_default()
}

pub fn who(world: &World, phone: usize) -> String {
    let nth = world.phones[..=phone]
        .iter()
        .filter(|p| p.person == world.phones[phone].person)
        .count();
    format!("{}#{nth}", world.people[world.phones[phone].person].name)
}

fn names(world: &World, ids: &BTreeSet<String>) -> Vec<String> {
    ids.iter()
        .map(|id| {
            world
                .person_of_id(id)
                .map_or_else(|| id.clone(), |p| world.people[p].name.to_owned())
        })
        .collect()
}
