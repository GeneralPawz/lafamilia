//! The plain model beside the cores, and the four invariants checked
//! against it after every step.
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

use crate::world::{PEOPLE, World};

pub fn area_no(area: HealthArea) -> u8 {
    match area {
        HealthArea::Fitness => 1,
        HealthArea::Illness => 2,
        HealthArea::Cycle => 3,
        HealthArea::CycleForecast => 4,
    }
}

pub const AREAS: [HealthArea; 4] = [
    HealthArea::Fitness,
    HealthArea::Illness,
    HealthArea::Cycle,
    HealthArea::CycleForecast,
];

#[derive(Debug, Clone)]
pub struct Violation {
    pub invariant: &'static str,
    pub detail: String,
}

fn violation(invariant: &'static str, detail: impl Into<String>) -> Result<(), Violation> {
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
}

#[derive(Default)]
pub struct Model {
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
            for (vault, (_, given)) in listed {
                if let Some((subject, area)) = self.vault_place(world, &vault) {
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
            if rec.out.is_empty() {
                continue;
            }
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
                if vault == &request.space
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
        }
        Ok(())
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
            for person in 0..PEOPLE {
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
                        all.iter().any(|v| {
                            v.person_id == subject
                                && v.area == Some(rec.area)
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
