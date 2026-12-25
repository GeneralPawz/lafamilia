//! The steps of a run: what the people do, what the hostile server does,
//! how a step is carried out, and the seeded generator that picks them.

use lafamilia_core::{HealthArea, HealthProblem, KeyTrust, MemberRole};
use serde_json::json;

use crate::hostile::{Actor, Attack, Swap, Victim};
use crate::model::{AREAS, Added, Model, Violation, area_no};
use crate::world::{ALMA, BEN, CY, PEOPLE, Person, RITA, ROSA, TOM, World};

/// A phone: the nth live phone of a person.
pub type P = (u8, u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    Server,
    Person(u8),
    Stolen(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spec {
    Hide {
        subject: u8,
        area: u8,
        erased: bool,
    },
    Withhold {
        subject: u8,
        area: u8,
    },
    Garble {
        subject: u8,
        area: u8,
    },
    Older {
        subject: u8,
        area: u8,
    },
    Forge {
        subject: u8,
        area: u8,
        signer: Who,
    },
    Fork {
        subject: u8,
        area: u8,
        depth: u8,
        signer: Who,
        second: bool,
    },
    Swap {
        person: u8,
        how: Swap,
    },
    Drop,
    Generation,
    WrongBox {
        subject: u8,
        area: u8,
    },
    /// The next request that makes or changes a vault is lost.
    Lose {
        after: bool,
    },
    /// An erased vault of the subject and area is listed again, extended by
    /// `by` if he was one of its guardians; `hide` hides the vault that is
    /// kept now, `taken` makes "bring back" meet `vault_id_taken`.
    Show {
        subject: u8,
        area: u8,
        hide: bool,
        taken: bool,
        by: Option<Who>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Write {
        phone: P,
        subject: u8,
        area: u8,
    },
    Burst {
        phone: P,
        subject: u8,
        area: u8,
    },
    Delete {
        phone: P,
        nth: u8,
    },
    Share {
        phone: P,
        subject: u8,
        area: u8,
        with: u8,
    },
    Unshare {
        phone: P,
        subject: u8,
        area: u8,
        with: u8,
    },
    Erase {
        phone: P,
        subject: u8,
        area: u8,
    },
    SetUpChild {
        phone: P,
        with: u8,
    },
    SetUp {
        person: u8,
    },
    Lock {
        phone: P,
    },
    Unlock {
        phone: P,
    },
    Sync {
        phone: P,
        full: bool,
    },
    Link {
        person: u8,
    },
    StartOver {
        person: u8,
    },
    Remove {
        by: u8,
        person: u8,
        leave: bool,
    },
    ReAdd {
        person: u8,
    },
    BringBack {
        phone: P,
        subject: u8,
    },
    Accept {
        phone: P,
        person: u8,
    },
    Verify {
        a: P,
        b: P,
    },
    /// "Did they set these up?", answered yes for the vaults of the subject
    /// that the phone refuses.
    AcceptKeeper {
        phone: P,
        subject: u8,
    },
    Forget {
        phone: P,
        subject: u8,
    },
    EraseStranded {
        phone: P,
        subject: u8,
    },
    Backup,
    Restore,
    Wipe,
    Hostile {
        phone: P,
        spec: Spec,
    },
    Honest {
        phone: P,
    },
    /// Cy joins the household and sets up health.
    Join,
    /// The migraine diary of the subject is turned on: the fifth vault is
    /// made if it is lacking, with the keepers the phone may believe.
    TurnOn {
        phone: P,
        subject: u8,
    },
    /// `with` becomes a guardian of Tom in all his vaults.
    AddGuardian {
        phone: P,
        with: u8,
    },
    ForgetPerson {
        phone: P,
        subject: u8,
    },
    /// The person's paper key on a new phone.
    Recover {
        person: u8,
    },
    /// The app is started again on the same files.
    Restart {
        phone: P,
        locked: bool,
    },
    /// Locked and opened again at once.
    Relock {
        phone: P,
    },
    /// A new phone of the person, which the server hides the vault it is
    /// told of from, and shows a vault `signer` made in its place.
    LinkHidden {
        person: u8,
        subject: u8,
        area: u8,
        signer: Who,
    },
}

fn area(a: u8) -> HealthArea {
    AREAS[usize::from(a) % AREAS.len()]
}

fn subject(world: &World, s: u8) -> String {
    world.people[usize::from(s) % world.people.len()].id.clone()
}

/// The nth live phone of the person, if they have one.
pub fn phone_of(world: &World, (person, nth): P) -> Option<usize> {
    let person = usize::from(person) % PEOPLE;
    let mine: Vec<usize> = world
        .live()
        .into_iter()
        .filter(|i| world.phones[*i].person == person)
        .collect();
    (!mine.is_empty()).then(|| mine[usize::from(nth) % mine.len()])
}

fn guardians(world: &World) -> Vec<usize> {
    let mut pool = vec![ROSA, BEN, ALMA];
    if world.people.len() > CY {
        pool.push(CY);
    }
    pool
}

impl Step {
    /// The phone the step is about, if it is about one.
    pub fn phone(&self) -> Option<P> {
        match *self {
            Self::Write { phone, .. }
            | Self::Burst { phone, .. }
            | Self::Delete { phone, .. }
            | Self::Share { phone, .. }
            | Self::Unshare { phone, .. }
            | Self::Erase { phone, .. }
            | Self::SetUpChild { phone, .. }
            | Self::Lock { phone }
            | Self::Unlock { phone }
            | Self::Sync { phone, .. }
            | Self::BringBack { phone, .. }
            | Self::Accept { phone, .. }
            | Self::AcceptKeeper { phone, .. }
            | Self::Forget { phone, .. }
            | Self::EraseStranded { phone, .. }
            | Self::Hostile { phone, .. }
            | Self::AddGuardian { phone, .. }
            | Self::TurnOn { phone, .. }
            | Self::ForgetPerson { phone, .. }
            | Self::Restart { phone, .. }
            | Self::Relock { phone }
            | Self::Honest { phone } => Some(phone),
            Self::Verify { a, .. } => Some(a),
            Self::SetUp { person }
            | Self::Link { person }
            | Self::LinkHidden { person, .. }
            | Self::StartOver { person } => Some((person, 0)),
            _ => None,
        }
    }

    /// Does the step; a step that cannot be done now does nothing. Returns
    /// a violation that only the doing can see.
    pub async fn run(&self, world: &mut World, m: &mut Model) -> Result<(), Violation> {
        match *self {
            Self::Write {
                phone,
                subject: s,
                area: a,
            } => write(world, m, phone, s, a, 1),
            Self::Burst {
                phone,
                subject: s,
                area: a,
            } => write(world, m, phone, s, a, 24),
            Self::Delete { phone, nth } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let mine: Vec<String> = m
                    .recs
                    .iter()
                    .filter(|(_, r)| r.phone == p && r.alive)
                    .map(|(id, _)| id.clone())
                    .collect();
                if mine.is_empty() {
                    return Ok(());
                }
                let rid = &mine[usize::from(nth) % mine.len()];
                let rec = &m.recs[rid];
                let ph = &world.phones[p];
                if let Ok(handle) = ph.core.vault_of(world.id(rec.subject), rec.area)
                    && ph.core.vault_delete(&handle, rid).is_ok()
                {
                    m.recs.get_mut(rid).unwrap().alive = false;
                }
            }
            Self::Share {
                phone,
                subject: s,
                area: a,
                with,
            }
            | Self::Unshare {
                phone,
                subject: s,
                area: a,
                with,
            } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let (s, with) = (
                    subject(world, s),
                    subject(world, with % world.people.len() as u8),
                );
                let core = &world.phones[p].core;
                if matches!(self, Self::Share { .. }) {
                    m.sharing.push((
                        p,
                        world.people.iter().position(|x| x.id == s).unwrap_or(0),
                        area_no(area(a)),
                        with.clone(),
                    ));
                }
                let done = if matches!(self, Self::Share { .. }) {
                    core.health_share(s.clone(), area(a), with.clone()).await
                } else {
                    core.health_unshare(s.clone(), area(a), with.clone()).await
                };
                trace(&format!("{done:?}"));
                if matches!(self, Self::Share { .. })
                    && done.is_ok()
                    && let Ok(handle) = core.vault_of(&s, area(a))
                {
                    m.added.push(Added {
                        person: with,
                        subject: s,
                        area: Some(area_no(area(a))),
                        vaults: vec![handle.id],
                        at: m.tick,
                    });
                }
            }
            Self::Erase {
                phone,
                subject: s,
                area: a,
            } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let si = usize::from(s) % world.people.len();
                let done = world.phones[p]
                    .core
                    .health_delete_vault(world.id(si).to_owned(), area(a))
                    .await;
                trace(&format!("{done:?}"));
                if done.is_ok() {
                    // The person erased it on purpose: given up.
                    m.give_up(si, Some(area(a)), None);
                }
            }
            Self::SetUpChild { phone, with } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let pool = guardians(world);
                let me = world.phones[p].person;
                let other = pool[usize::from(with) % pool.len()];
                let mut guards = vec![];
                if other != me {
                    guards.push(world.id(other).to_owned());
                }
                let _ = world.phones[p]
                    .core
                    .health_set_up_child(world.id(TOM).to_owned(), guards)
                    .await;
            }
            Self::TurnOn { phone, subject: s } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let si = usize::from(s) % world.people.len();
                let done = world.phones[p]
                    .core
                    .migraine_turn_on(world.id(si).to_owned(), "2026-12-24".to_owned())
                    .await;
                trace(&format!("{done:?}"));
            }
            Self::SetUp { person } => {
                let person = usize::from(person) % 4;
                if let Some(p) = phone_of(world, (person as u8, 0))
                    && let Ok(paper) = world.phones[p].core.health_set_up().await
                {
                    world.paper.insert(person, paper);
                }
            }
            Self::Lock { phone } => {
                if let Some(p) = phone_of(world, phone) {
                    world.phones[p].core.health_lock();
                }
            }
            Self::Unlock { phone } => {
                if let Some(p) = phone_of(world, phone) {
                    let _ = world.phones[p].core.health_unlock();
                }
            }
            Self::Sync { phone, full } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let ph = &world.phones[p];
                ph.gate.reset();
                if full {
                    let _ = ph.core.refresh_households().await;
                    let _ = ph.core.health_refresh().await;
                }
                let before = ph.gate.requests();
                let _ = ph.core.sync().await;
                let used = ph.gate.requests() - before;
                let alive = m.recs.values().filter(|r| r.alive).count();
                // A sync asks the households' spaces and each vault, and
                // sends in batches of forty: it does not grow with the
                // entries one by one.
                let bound = 40 + alive / 8;
                if used > bound || ph.gate.state.lock().unwrap().capped {
                    return Err(Violation {
                        invariant: "4 LIVENESS",
                        detail: format!(
                            "one sync of {} took {used} requests (bound {bound}) with {alive} entries",
                            crate::model::who(world, p)
                        ),
                    });
                }
            }
            Self::Link { person } => {
                let person = usize::from(person) % 4;
                let mine = world
                    .live()
                    .into_iter()
                    .filter(|i| world.phones[*i].person == person)
                    .count();
                let Some(from) = phone_of(world, (person as u8, 0)) else {
                    return Ok(());
                };
                if mine >= 2 || !world.phones[from].unlocked() {
                    return Ok(());
                }
                let new = world.add_phone(person, None).await;
                link(world, m, from, new).await;
            }
            Self::LinkHidden {
                person,
                subject: s,
                area: a,
                signer,
            } => {
                let person = usize::from(person) % 4;
                let mine = world
                    .live()
                    .into_iter()
                    .filter(|i| world.phones[*i].person == person)
                    .count();
                let Some(from) = phone_of(world, (person as u8, 0)) else {
                    return Ok(());
                };
                if mine >= 2 || !world.phones[from].unlocked() {
                    return Ok(());
                }
                let new = world.add_phone(person, None).await;
                // The true vault is hidden from the new phone from its first
                // request on, and one that `signer` made is listed instead.
                let live = live_vaults(world).await;
                let attack = forge_for(world, m, from, &live, s, a, signer);
                world.phones[new].gate.arm(attack);
                link(world, m, from, new).await;
            }
            Self::StartOver { person } => {
                let person = usize::from(person) % 4;
                let Some(from) = phone_of(world, (person as u8, 0)) else {
                    return Ok(());
                };
                if world.phones[from].identity_secret().is_none() {
                    return Ok(());
                }
                let olds: Vec<usize> = world
                    .live()
                    .into_iter()
                    .filter(|i| world.phones[*i].person == person)
                    .collect();
                let old: Vec<[u8; 32]> = olds
                    .iter()
                    .filter_map(|i| world.phones[*i].identity_secret())
                    .collect();
                let new = world.add_phone(person, None).await;
                let _ = world.phones[new].core.health_refresh().await;
                let started = world.phones[new].core.health_start_over().await;
                if let Ok(paper) = &started {
                    world.paper.insert(person, paper.clone());
                }
                if started.is_ok() {
                    // The old phones are lost, and a thief has their keys.
                    for i in olds {
                        world.phones[i].retired = true;
                    }
                    let mut stolen = world.hostile.stolen.lock().unwrap();
                    stolen.extend(old.into_iter().map(|secret| (person, secret)));
                    drop(stolen);
                    // Whatever was in their own vaults is given up.
                    m.give_up(person, None, None);
                } else {
                    world.phones[new].retired = true;
                }
            }
            Self::Remove { by, person, leave } => {
                let by = if by % 2 == 0 { ROSA } else { ALMA };
                let person = usize::from(person) % 4;
                let Some(p) = phone_of(world, (by as u8, 0)) else {
                    return Ok(());
                };
                if person == ROSA || person == by {
                    return Ok(());
                }
                let _ = world.phones[p]
                    .core
                    .remove_member(world.household.clone(), world.id(person).to_owned(), leave)
                    .await;
            }
            Self::ReAdd { person } => {
                let person = usize::from(person) % 4;
                let (Some(admin), Some(back)) = (
                    phone_of(world, (ROSA as u8, 0)),
                    phone_of(world, (person as u8, 0)),
                ) else {
                    return Ok(());
                };
                let role = match person {
                    RITA => MemberRole::Teen,
                    ALMA => MemberRole::Admin,
                    _ => MemberRole::Adult,
                };
                if let Ok(invitation) = world.phones[admin]
                    .core
                    .invite(world.household.clone(), role)
                    .await
                {
                    let _ = world.phones[back]
                        .core
                        .accept_invitation(invitation.link)
                        .await;
                }
            }
            Self::BringBack { phone, subject: s } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let subject = subject(world, s);
                let ph = &world.phones[p];
                // What the phone holds of the person's vaults, sealed or not.
                let spaces: Vec<&String> = m
                    .areas
                    .iter()
                    .filter(|(_, (who, _))| *who == subject)
                    .map(|(id, _)| id)
                    .collect();
                let before = held_records(ph, &spaces);
                let done = ph.core.health_restore_vaults(subject.clone()).await;
                trace(&format!("{done:?}, held {}", before.len()));
                let after = held_records(ph, &spaces);
                let gone: Vec<&String> = before.iter().filter(|id| !after.contains(*id)).collect();
                // Only vaults the phone keeps are brought back: a reader's copy
                // goes with the access (health-vaults.md 2, sign-out rules).
                let keeps = ph.person == usize::from(s) % world.people.len()
                    || usize::from(s) % world.people.len() == TOM;
                if done.is_ok() && keeps && !gone.is_empty() {
                    return Err(Violation {
                        invariant: "3 NO SILENT LOSS",
                        detail: format!(
                            "bringing back the vaults of {} on {} said it was done, and {} of the {} entries the phone held of them are gone",
                            world.people[usize::from(s) % world.people.len()].name,
                            crate::model::who(world, p),
                            gone.len(),
                            before.len()
                        ),
                    });
                }
            }
            Self::Accept { phone, person } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let id = world.id(usize::from(person) % 4).to_owned();
                accept(world, m, p, &id).await;
            }
            Self::AcceptKeeper { phone, subject: s } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let id = world.id(usize::from(s) % world.people.len()).to_owned();
                accept_keeper(world, m, p, &id).await;
            }
            Self::Verify { a, b } => {
                let (Some(pa), Some(pb)) = (phone_of(world, a), phone_of(world, b)) else {
                    return Ok(());
                };
                let (a, b) = (&world.phones[pa], &world.phones[pb]);
                if a.person == b.person {
                    return Ok(());
                }
                if let Ok(code) = b.core.health_verify_code()
                    && a.core.health_verify(code).is_ok()
                    && let Ok(members) = a.core.health_members()
                    && let Some(shown) = members.iter().find(|x| x.person_id == b.id())
                    && let Some(key) = shown.key.clone()
                {
                    m.accept(pa, &b.id(), &shown.name, key, true);
                }
            }
            Self::Forget { phone, subject: s } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let si = usize::from(s) % world.people.len();
                if world.phones[p]
                    .core
                    .health_forget_vaults(world.id(si).to_owned())
                    .await
                    .is_ok()
                {
                    m.give_up(si, None, Some(p));
                }
            }
            Self::EraseStranded { phone, subject: s } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let si = usize::from(s) % world.people.len();
                if world.phones[p]
                    .core
                    .health_erase_stranded(world.id(si).to_owned())
                    .await
                    .is_ok()
                {
                    // An admin erased vaults nobody keeps any more: given up.
                    m.give_up(si, None, None);
                }
            }
            Self::Backup => {
                world.back_up().await;
                m.backed_up = true;
            }
            Self::Restore => {
                if m.backed_up {
                    world.restore().await;
                }
            }
            Self::Wipe => {
                world.wipe().await;
                m.wiped = true;
            }
            Self::Hostile { phone, spec } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let live = live_vaults(world).await;
                if let Some(attack) = resolve(world, m, p, spec, &live) {
                    world.phones[p].gate.add(attack);
                }
            }
            Self::Honest { phone } => {
                if let Some(p) = phone_of(world, phone) {
                    world.phones[p].gate.arm(None);
                }
            }
            Self::Join => {
                if world.people.len() > CY {
                    return Ok(());
                }
                let Some(admin) = phone_of(world, (ROSA as u8, 0)) else {
                    return Ok(());
                };
                let household = world.household.clone();
                let Ok(invitation) = world.phones[admin]
                    .core
                    .invite(household, MemberRole::Adult)
                    .await
                else {
                    return Ok(());
                };
                let new = world.add_phone(CY, Some(&invitation.link)).await;
                let id = world.phones[new].id();
                world.people.push(Person { name: "Cy", id });
                if let Ok(paper) = world.phones[new].core.health_set_up().await {
                    world.paper.insert(CY, paper);
                }
                let _ = world.phones[new].core.refresh_households().await;
                let _ = world.phones[new].core.health_refresh().await;
                let _ = world.phones[admin].core.refresh_households().await;
            }
            Self::AddGuardian { phone, with } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let pool = guardians(world);
                let who = pool[usize::from(with) % pool.len()];
                let child = world.id(TOM).to_owned();
                let done = world.phones[p]
                    .core
                    .health_add_guardian(child.clone(), world.id(who).to_owned())
                    .await;
                trace(&format!("{done:?}"));
                if done.is_ok() {
                    let core = &world.phones[p].core;
                    let vaults = AREAS
                        .iter()
                        .filter_map(|a| core.vault_of(&child, *a).ok())
                        .map(|h| h.id)
                        .collect();
                    m.added.push(Added {
                        person: world.id(who).to_owned(),
                        subject: child,
                        area: None,
                        vaults,
                        at: m.tick,
                    });
                }
            }
            Self::ForgetPerson { phone, subject: s } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let si = usize::from(s) % world.people.len();
                let done = world.phones[p]
                    .core
                    .health_forget_person(world.id(si).to_owned())
                    .await;
                trace(&format!("{done:?}"));
            }
            Self::Recover { person } => {
                let person = usize::from(person) % PEOPLE;
                let Some(paper) = world.paper.get(&person).cloned() else {
                    return Ok(());
                };
                let mine = world
                    .live()
                    .into_iter()
                    .filter(|i| world.phones[*i].person == person)
                    .count();
                if mine >= 2 || world.identity_of(person).is_none() {
                    return Ok(());
                }
                let new = world.add_phone(person, None).await;
                let _ = world.phones[new].core.health_refresh().await;
                if world.phones[new].core.health_recover(paper).await.is_err() {
                    world.phones[new].retired = true;
                }
            }
            Self::Restart { phone, locked } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                let before = world.phones[p].unlocked().then(|| m.readable(world, p));
                let ph = &mut world.phones[p];
                ph.core = ph.phone.start_with(ph.gate.clone());
                let _ = ph.core.health_unlock();
                if let Some(before) = before {
                    m.same_reads(world, p, &before, "restarted")?;
                }
                if locked {
                    world.phones[p].core.health_lock();
                }
            }
            Self::Relock { phone } => {
                let Some(p) = phone_of(world, phone) else {
                    return Ok(());
                };
                if !world.phones[p].unlocked() {
                    return Ok(());
                }
                let before = m.readable(world, p);
                world.phones[p].core.health_lock();
                let _ = world.phones[p].core.health_unlock();
                m.same_reads(world, p, &before, "locked and opened again")?;
            }
        }
        Ok(())
    }
}

/// Which vaults the honest server holds.
async fn live_vaults(world: &World) -> std::collections::BTreeSet<String> {
    world.held().await.into_iter().map(|h| h.id).collect()
}

/// A new phone of the same person, linked by the old one. What the old phone
/// remembers is the new one's to know: the model learns it too.
async fn link(world: &mut World, m: &mut Model, from: usize, new: usize) {
    let _ = world.phones[new].core.health_refresh().await;
    if let Ok(lafamilia_core::HealthState::WaitingForLink { qr, .. }) =
        world.phones[new].core.health_begin_link()
        && world.phones[from]
            .core
            .health_approve_link(qr)
            .await
            .is_ok()
    {
        let _ = world.phones[new].core.health_poll_link().await;
        let _ = world.phones[new].core.health_refresh().await;
        m.inherit(world, from, new);
    }
}

/// The person accepts the key a phone shows for somebody, as the screen
/// offers it after `Changed` or `Newcomer`.
pub async fn accept(world: &World, m: &mut Model, p: usize, id: &str) {
    let ph = &world.phones[p];
    let Ok(members) = ph.core.health_members() else {
        return;
    };
    if let Some(shown) = members.iter().find(|x| x.person_id == id)
        && matches!(shown.trust, KeyTrust::Changed | KeyTrust::Newcomer)
        && let Some(key) = &shown.key
        && ph
            .core
            .health_accept_key(id.to_owned(), key.clone())
            .is_ok()
    {
        // The name the phone shows from now on.
        let name = ph
            .core
            .health_members()
            .ok()
            .and_then(|all| all.into_iter().find(|x| x.person_id == id))
            .map_or_else(|| shown.name.clone(), |x| x.name);
        m.accept(p, id, &name, key.clone(), true);
    }
}

/// The person answers the question the screen asks about the signer of the
/// vaults that the phone refuses: after the keys of the people of the
/// household that are new to the phone, which the members screen offers, yes.
/// Returns whether anybody was accepted.
pub async fn accept_keeper(world: &World, m: &mut Model, p: usize, subject: &str) -> bool {
    let core = &world.phones[p].core;
    let Ok(rows) = core.health_vaults() else {
        return false;
    };
    if !rows
        .iter()
        .any(|v| v.person_id == subject && v.problem == Some(HealthProblem::Untrusted))
    {
        return false;
    }
    // Whose key this phone has never used is not asked about before the two
    // have compared codes, as the screen says: with the person themself, so
    // with the key they really have.
    let to_compare: std::collections::BTreeSet<String> = rows
        .iter()
        .filter(|v| v.person_id == subject)
        .filter_map(|v| v.signer.as_ref())
        .filter(|signer| signer.compare_first)
        .map(|signer| signer.person_id.clone())
        .collect();
    for signer in to_compare {
        let code = world
            .live()
            .into_iter()
            .filter(|q| world.phones[*q].id() == signer)
            .find_map(|q| world.phones[q].core.health_verify_code().ok());
        if let Some(code) = code
            && core.health_verify(code).is_ok()
            && let Some(shown) = core
                .health_members()
                .unwrap_or_default()
                .into_iter()
                .find(|x| x.person_id == signer)
            && let Some(key) = shown.key
        {
            m.accept(p, &signer, &shown.name, key, true);
        }
    }
    let signers: std::collections::BTreeSet<String> = core
        .health_vaults()
        .unwrap_or_default()
        .into_iter()
        .filter(|v| v.person_id == subject)
        .filter_map(|v| v.signer)
        .filter(|signer| !signer.compare_first)
        .map(|signer| signer.person_id)
        .collect();
    let mut any = false;
    for keeper in signers {
        if core
            .health_accept_keeper(subject.to_owned(), keeper.clone())
            .is_ok()
        {
            m.accept_keeper(p, subject, &keeper);
            any = true;
        }
    }
    any
}

fn write(world: &mut World, m: &mut Model, phone: P, s: u8, a: u8, times: usize) {
    let Some(p) = phone_of(world, phone) else {
        return;
    };
    let si = usize::from(s) % world.people.len();
    let ph = &world.phones[p];
    if !ph.unlocked() {
        return;
    }
    let trace = std::env::var("LAFAMILIA_ADVERSARY_TRACE").is_ok();
    let Ok(handle) = ph.core.vault_of(world.id(si), area(a)) else {
        if trace {
            eprintln!("   no vault to write to");
        }
        return;
    };
    if !handle.can_write {
        if trace {
            eprintln!("   cannot write");
        }
        return;
    }
    for _ in 0..times {
        let Ok(rid) = ph.core.new_record_id() else {
            return;
        };
        m.notes += 1;
        let note = format!("n{}", m.notes);
        let fields = vec![
            ("kind".to_owned(), json!("note")),
            ("note".to_owned(), json!(note)),
        ];
        let put = ph.core.vault_put(&handle, &rid, fields);
        if trace && put.is_err() {
            eprintln!("   put failed: {put:?}");
        }
        if put.is_ok() {
            let out = m.out_of(p, si, area(a));
            let readers = m.readers_of(world.id(ph.person), p, si, area(a));
            m.recs.insert(
                rid,
                crate::model::Rec {
                    phone: p,
                    subject: si,
                    area: area(a),
                    note,
                    alive: true,
                    out,
                    readers,
                    vault: handle.id.clone(),
                    at: m.tick,
                },
            );
        }
    }
}

/// Which vault of the subject and area the server holds, by its database:
/// one that is listed now, if there is one.
fn vault_id(
    m: &Model,
    world: &World,
    live: &std::collections::BTreeSet<String>,
    s: u8,
    a: u8,
) -> Option<String> {
    let mut found = vaults_of(m, world, s, a);
    if found.iter().any(|id| live.contains(id)) {
        found.retain(|id| live.contains(id));
    }
    found.first().cloned()
}

/// Every vault the honest holders ever opened for the subject and area, by
/// id.
fn vaults_of(m: &Model, world: &World, s: u8, a: u8) -> Vec<String> {
    let subject = subject(world, s);
    let mut found: Vec<String> = m
        .areas
        .iter()
        .filter(|(_, (who, no))| *who == subject && *no == area_no(area(a)))
        .map(|(id, _)| id.clone())
        .collect();
    found.sort();
    found
}

fn actor(world: &World, who: Who) -> Option<Actor> {
    match who {
        Who::Server => Some(world.hostile.eve()),
        Who::Person(i) => {
            let i = usize::from(i) % 4;
            Some(Actor {
                id: world.id(i).to_owned(),
                secret: world.identity_of(i)?.secret().to_owned(),
            })
        }
        Who::Stolen(i) => {
            let i = usize::from(i) % 4;
            let secret = world
                .hostile
                .stolen
                .lock()
                .unwrap()
                .iter()
                .rev()
                .find(|(p, _)| *p == i)?
                .1;
            Some(Actor {
                id: world.id(i).to_owned(),
                secret,
            })
        }
    }
}

/// Turns a spec into an attack on what the phone holds. The hostile side
/// only goes for what the phone has seen before: a first listing is trusted
/// until codes are compared (health-vaults.md 7, "a first listing that is a
/// backup, or a made-up vault, on a phone that has never seen that person",
/// and 2, "a key swapped at first contact is found only by the QR check").
fn resolve(
    world: &World,
    m: &Model,
    p: usize,
    spec: Spec,
    live: &std::collections::BTreeSet<String>,
) -> Option<Attack> {
    let ph = &world.phones[p];
    let identity = ph.identity()?;
    let victim = Victim {
        id: world.id(ph.person).to_owned(),
        key: *identity.public(),
    };
    let known = |s: u8, a: u8| {
        ph.core
            .vault_of(world.id(usize::from(s) % world.people.len()), area(a))
            .is_ok()
    };
    let seed = 0x40 + (world.hostile.next() % 0x80) as u8;
    Some(match spec {
        Spec::Hide {
            subject: s,
            area: a,
            erased,
        } if known(s, a) => Attack::Hide {
            vault: vault_id(m, world, live, s, a)?,
            erased,
        },
        Spec::Withhold {
            subject: s,
            area: a,
        } if known(s, a) => Attack::Withhold {
            vault: vault_id(m, world, live, s, a)?,
        },
        Spec::Garble {
            subject: s,
            area: a,
        } if known(s, a) => Attack::Garble {
            vault: vault_id(m, world, live, s, a)?,
        },
        Spec::Older {
            subject: s,
            area: a,
        } if known(s, a) => Attack::Older {
            vault: vault_id(m, world, live, s, a)?,
        },
        Spec::Forge {
            subject: s,
            area: a,
            signer,
        } if known(s, a) => Attack::Forge {
            vault: vault_id(m, world, live, s, a)?,
            subject: subject(world, s),
            area: area_no(area(a)),
            signer: actor(world, signer)?,
            victim,
            seed,
        },
        Spec::Fork {
            subject: s,
            area: a,
            depth,
            signer,
            second,
        } if known(s, a) => Attack::Fork {
            vault: vault_id(m, world, live, s, a)?,
            area: area_no(area(a)),
            depth: usize::from(depth % 3),
            signer: actor(world, signer)?,
            victim,
            second,
            seed,
        },
        Spec::Swap { person, how } => {
            let person = usize::from(person) % 4;
            if person == ph.person || !m.accepted_by(p, world.id(person)) {
                return None;
            }
            Attack::Swap {
                person: world.id(person).to_owned(),
                how,
                victim,
                seed,
            }
        }
        Spec::WrongBox {
            subject: s,
            area: a,
        } if known(s, a) => Attack::WrongBox {
            vault: vault_id(m, world, live, s, a)?,
        },
        Spec::Lose { after } => Attack::Lose { after },
        Spec::Show {
            subject: s,
            area: a,
            hide,
            taken,
            by,
        } => {
            // A vault of the subject and area that is gone from the server.
            let erased = vaults_of(m, world, s, a)
                .into_iter()
                .rfind(|id| !live.contains(id))?;
            let signer = match by {
                Some(who) => Some(actor(world, who)?),
                None => None,
            };
            let hidden = if hide {
                Some(vault_id(m, world, live, s, a).filter(|id| live.contains(id))?)
            } else {
                None
            };
            // What the former guardian held of the vault: its newest epoch.
            let old = signer.as_ref().and_then(|signer| {
                let epochs = world
                    .hostile
                    .archive
                    .lock()
                    .unwrap()
                    .get(&(victim.id.clone(), erased.clone()))
                    .map(|v| v.epochs.len() as u32)?;
                m.key_of(&signer.id, &erased, epochs)
            });
            Attack::Resurrect {
                erased,
                area: area_no(area(a)),
                signer,
                old,
                victim,
                hide: hidden,
                taken,
                made: Default::default(),
                seed,
            }
        }
        Spec::Drop => Attack::Drop,
        Spec::Generation => Attack::Generation,
        _ => return None,
    })
}

/// The attack of a hidden vault and a forged one, for a phone of the person
/// that `from` belongs to, which has not been linked yet.
fn forge_for(
    world: &World,
    m: &Model,
    from: usize,
    live: &std::collections::BTreeSet<String>,
    s: u8,
    a: u8,
    signer: Who,
) -> Option<Attack> {
    let person = world.phones[from].person;
    let identity = world.identity_of(person)?;
    let victim = Victim {
        id: world.id(person).to_owned(),
        key: *identity.public(),
    };
    Some(Attack::Forge {
        vault: vault_id(m, world, live, s, a)?,
        subject: subject(world, s),
        area: area_no(area(a)),
        signer: actor(world, signer)?,
        victim,
        seed: 0x40 + (world.hostile.next() % 0x80) as u8,
    })
}

/// The records the phone holds in the given spaces, sealed or not, read
/// from its own database.
pub fn held_records(
    ph: &crate::world::Ph,
    spaces: &[&String],
) -> std::collections::BTreeSet<String> {
    let path = ph.phone.dir.path().join("app.db");
    let Ok(conn) =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
    else {
        return Default::default();
    };
    let Ok(mut query) = conn.prepare("SELECT space, id FROM records") else {
        return Default::default();
    };
    query
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map(|rows| {
            rows.filter_map(Result::ok)
                .filter(|(space, _)| spaces.contains(&space))
                .map(|(_, id)| id)
                .collect()
        })
        .unwrap_or_default()
}

fn trace(text: &str) {
    if std::env::var("LAFAMILIA_ADVERSARY_TRACE").is_ok() {
        eprintln!("   {text}");
    }
}
