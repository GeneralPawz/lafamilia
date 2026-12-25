//! NO DEAD END (5): with an honest server, a vault that shows a problem on a
//! phone has a way out among the ones the app offers
//! (`ui/health/Privacy.kt`): bring back, compare codes or accept the key,
//! say yes to "did they set these up?" (`health_accept_keeper`), take
//! somebody out, set the child up, erase what is stranded, delete from this
//! phone. After a few rounds the area has no problem on that phone,
//! and the entries are still there. Deleting from this phone may lose what
//! only that phone had, but the area must be usable afterwards.

use lafamilia_core::{HealthArea, HealthProblem, KeyTrust};

use crate::model::{Model, Violation};
use crate::world::{ALMA, BEN, ROSA, TOM, World};

/// The problems the app has a button for. The others (`Unreadable`, a key
/// that is only on its way) wait for somebody else.
const SHOWN: [HealthProblem; 5] = [
    HealthProblem::MoreReaders,
    HealthProblem::Missing,
    HealthProblem::Untrusted,
    HealthProblem::WentBack,
    HealthProblem::KeyChanged,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    BringBack,
    Accept,
    AcceptKeeper,
    TakeOut,
    SetUpChild,
    EraseStranded,
    /// "Delete the entries of this area", on the sheet of who sees it, and
    /// the area made anew after it.
    EraseArea,
    Forget,
    ForgetWithPerson,
}

// The harmless question comes before every way that deletes.
const WAYS: [Way; 9] = [
    Way::BringBack,
    Way::Accept,
    Way::AcceptKeeper,
    Way::TakeOut,
    Way::SetUpChild,
    Way::ForgetWithPerson,
    Way::Forget,
    // For everybody, so last of all.
    Way::EraseStranded,
    Way::EraseArea,
];

/// A vault the person may bring back: lost, or gone back with a roster they
/// signed.
fn lost(v: &lafamilia_core::HealthVault) -> bool {
    v.can_write
        && matches!(
            v.problem,
            Some(HealthProblem::Missing | HealthProblem::WentBack)
        )
}

type Rows = Vec<(Option<HealthArea>, HealthProblem, bool)>;

/// What the phone shows for the person's vaults: area, problem, may write.
fn problems(world: &World, p: usize, subject: &str) -> Rows {
    world.phones[p]
        .core
        .health_vaults()
        .map(|all| {
            all.into_iter()
                .filter(|v| v.person_id == subject)
                .filter_map(|v| {
                    Some((
                        v.area,
                        v.problem.filter(|p| SHOWN.contains(p))?,
                        v.can_write,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Opening the page and syncing, on every phone, a few times.
async fn settle(world: &World) {
    for _ in 0..3 {
        for p in world.live() {
            let ph = &world.phones[p];
            ph.gate.reset();
            let _ = ph.core.health_unlock();
            let _ = ph.core.refresh_households().await;
            let _ = ph.core.health_refresh().await;
            let _ = ph.core.sync().await;
        }
    }
}

/// Does the way apply, as the app offers it? Then does it.
async fn apply(world: &World, m: &mut Model, p: usize, subject: &str, way: Way) -> Option<String> {
    let ph = &world.phones[p];
    let core = &ph.core;
    let rows = core.health_vaults().ok()?;
    let mine: Vec<_> = rows.iter().filter(|v| v.person_id == subject).collect();
    let done = match way {
        Way::BringBack => {
            if !mine.iter().any(|v| lost(v)) {
                return None;
            }
            core.health_restore_vaults(subject.to_owned()).await
        }
        Way::Accept => {
            let members = core.health_members().ok()?;
            let mut any = false;
            for member in members {
                if matches!(member.trust, KeyTrust::Changed | KeyTrust::Newcomer)
                    && let Some(key) = member.key
                {
                    any |= core.health_accept_key(member.person_id, key).is_ok();
                }
            }
            if !any
                || !mine
                    .iter()
                    .any(|v| v.problem == Some(HealthProblem::KeyChanged))
            {
                return None;
            }
            Ok(())
        }
        Way::AcceptKeeper => {
            if !crate::steps::accept_keeper(world, m, p, subject).await {
                return None;
            }
            Ok(())
        }
        Way::TakeOut => {
            // Only where the app asks for it: somebody reads along who could
            // not read what was lost. Tried anywhere else it would take a
            // keeper out who has done nothing, and leave them without a way.
            let along = mine
                .iter()
                .any(|v| v.problem == Some(HealthProblem::MoreReaders))
                || (mine.iter().any(|v| lost(v))
                    && matches!(
                        core.health_restore_vaults(subject.to_owned()).await,
                        Err(lafamilia_core::CoreError::Health {
                            problem: HealthProblem::MoreReaders
                        })
                    ));
            if !along {
                return None;
            }
            // Whoever reads along is taken out of every area one may change,
            // on this phone or on another phone of the person, which may
            // show readers that this one does not; then what is lost is
            // brought back.
            let mut any = false;
            let own = ph.person;
            let phones: Vec<usize> = world
                .live()
                .into_iter()
                .filter(|q| world.phones[*q].person == own && world.phones[*q].unlocked())
                .collect();
            for q in phones {
                let Ok(rows) = world.phones[q].core.health_vaults() else {
                    continue;
                };
                for v in rows.iter().filter(|v| v.person_id == subject) {
                    let Some(area) = v.area else { continue };
                    if !(v.can_write || v.problem == Some(HealthProblem::MoreReaders)) {
                        continue;
                    }
                    for reader in &v.readers {
                        any |= world.phones[q]
                            .core
                            .health_unshare(subject.to_owned(), area, reader.person_id.clone())
                            .await
                            .is_ok();
                    }
                }
            }
            if !any {
                return None;
            }
            for q in world.live() {
                if world.phones[q].person == own {
                    let _ = world.phones[q].core.sync().await;
                    let _ = world.phones[q].core.health_refresh().await;
                }
            }
            let rows = core.health_vaults().ok()?;
            if rows.iter().any(|v| v.person_id == subject && lost(v)) {
                core.health_restore_vaults(subject.to_owned()).await
            } else {
                Ok(())
            }
        }
        Way::SetUpChild => {
            let begin = subject == world.id(TOM)
                && matches!(ph.person, ROSA | BEN | ALMA)
                && !mine.is_empty()
                && mine.iter().all(|v| v.stranded);
            if !begin {
                return None;
            }
            core.health_set_up_child(subject.to_owned(), Vec::new())
                .await
        }
        Way::EraseStranded => {
            // Every guardian is offered what the phone refuses (`erasable`);
            // vaults that nobody keeps any more only to an admin.
            let admin = matches!(ph.person, ROSA | ALMA);
            if !mine.iter().any(|v| v.erasable || (admin && v.stranded)) {
                return None;
            }
            let erased = core.health_erase_stranded(subject.to_owned()).await;
            if erased.is_ok() {
                // What is lacking is made anew, as the page offers next.
                let _ = core
                    .health_set_up_child(subject.to_owned(), Vec::new())
                    .await;
            }
            erased
        }
        Way::EraseArea => {
            let areas: Vec<HealthArea> = mine
                .iter()
                .filter(|v| v.can_write && v.problem == Some(HealthProblem::WentBack))
                .filter_map(|v| v.area)
                .collect();
            if areas.is_empty() {
                return None;
            }
            let mut done = Ok(());
            for area in areas {
                done = done.and(core.health_delete_vault(subject.to_owned(), area).await);
            }
            if done.is_ok() && subject != world.id(ph.person) {
                let _ = core
                    .health_set_up_child(subject.to_owned(), Vec::new())
                    .await;
            }
            done
        }
        Way::Forget | Way::ForgetWithPerson => {
            if !mine.iter().any(|v| {
                matches!(
                    v.problem,
                    Some(
                        HealthProblem::Missing | HealthProblem::Untrusted | HealthProblem::WentBack
                    )
                ) && !v.erasable
                    || (v.problem == Some(HealthProblem::KeyChanged) && !v.erasable)
            }) {
                return None;
            }
            if way == Way::ForgetWithPerson
                && !mine
                    .iter()
                    .any(|v| v.problem == Some(HealthProblem::Untrusted))
            {
                return None;
            }
            // The person is let go of first: then the vaults made anew are
            // trusted when the old ones are forgotten.
            if way == Way::ForgetWithPerson {
                let _ = core.health_forget_person(subject.to_owned()).await;
            }
            core.health_forget_vaults(subject.to_owned()).await
        }
    };
    Some(match done {
        Ok(()) => "done".to_owned(),
        Err(e) => format!("{e:?}"),
    })
}

/// The alive entries of the person that the phone reads now.
fn kept(m: &Model, world: &World, p: usize, subject: &str) -> std::collections::BTreeSet<String> {
    m.readable(world, p)
        .into_iter()
        .map(|(_, record)| record)
        .filter(|record| {
            m.recs
                .get(record)
                .is_some_and(|r| r.alive && world.id(r.subject) == subject)
        })
        .collect()
}

/// After deleting: where the server still has the person among the holders
/// of a vault, the phone has a vault there again, and may write where it
/// could. Where the person was taken out, there is nothing to use.
async fn usable(world: &World, m: &Model, p: usize, subject: &str, before: &Rows) -> bool {
    let ph = &world.phones[p];
    let me = world.id(ph.person);
    // Somebody who left the household is not listed their vaults any more.
    if !world.is_member(me).await {
        return true;
    }
    let held = world.held().await;
    // A vault that nobody of the household but this person has a key to any
    // more is an old one whose keepers have left: nothing to go back to.
    let mut alive = std::collections::BTreeSet::new();
    for vault in &held {
        for (id, _) in &vault.holders {
            if id == subject || (id != me && world.is_member(id).await) {
                alive.insert(vault.id.clone());
            }
        }
    }
    for area in crate::model::AREAS {
        let holds = held.iter().any(|h| {
            h.subject == subject
                && alive.contains(&h.id)
                && m.areas
                    .get(&h.id)
                    .is_some_and(|(_, no)| *no == crate::model::area_no(area))
                && h.holders.iter().any(|(id, _)| id == me)
        });
        if !holds {
            continue;
        }
        // Whoever only read it, and lets go of it because its signer cannot
        // be vouched for any more, is done with it: that is what they chose.
        if before.iter().any(|(a, problem, can)| {
            *a == Some(area) && *problem == HealthProblem::KeyChanged && !*can
        }) {
            continue;
        }
        let writes = me == subject || before.iter().any(|(a, _, can)| *a == Some(area) && *can);
        match ph.core.vault_of(subject, area) {
            Ok(handle) if handle.can_write || !writes => {}
            _ => return false,
        }
    }
    true
}

/// The way of taking the readers out and bringing back what is lost.
pub async fn take_out(world: &World, m: &mut Model, p: usize, subject: &str) {
    let _ = apply(world, m, p, subject, Way::TakeOut).await;
}

/// Looks at every phone of the finished game.
pub async fn check(world: &World, m: &mut Model) -> Result<(), Violation> {
    if crate::gated("5 NO DEAD END") {
        return Ok(());
    }
    for p in world.live() {
        if !world.phones[p].unlocked() {
            continue;
        }
        m.harvest(world).await;
        let mut subjects: Vec<String> = Vec::new();
        if let Ok(all) = world.phones[p].core.health_vaults() {
            for v in all {
                if v.problem.is_some_and(|x| SHOWN.contains(&x)) && !subjects.contains(&v.person_id)
                {
                    subjects.push(v.person_id);
                }
            }
        }
        for subject in subjects {
            let before = problems(world, p, &subject);
            if before.is_empty() {
                continue;
            }
            if std::env::var("LAFAMILIA_ADVERSARY_TRACE").is_ok() {
                let rows = world.phones[p].core.health_vaults().unwrap_or_default();
                let rows: Vec<_> = rows
                    .iter()
                    .filter(|v| v.person_id == subject)
                    .map(|v| {
                        (
                            v.area,
                            v.problem,
                            v.can_write,
                            v.erasable,
                            v.signer.is_some(),
                        )
                    })
                    .collect();
                eprintln!("   before on {}: {rows:?}", crate::model::who(world, p));
            }
            let entries = kept(m, world, p, &subject);
            let mut tried: Vec<String> = Vec::new();
            let mut free = false;
            for way in WAYS {
                let Some(result) = apply(world, m, p, &subject, way).await else {
                    continue;
                };
                settle(world).await;
                m.harvest(world).await;
                let now = problems(world, p, &subject);
                if std::env::var("LAFAMILIA_ADVERSARY_TRACE").is_ok() {
                    let rows = world.phones[p].core.health_vaults().unwrap_or_default();
                    let rows: Vec<_> = rows
                        .iter()
                        .filter(|v| v.person_id == subject)
                        .map(|v| (v.area, v.problem, v.can_write, v.readers.len()))
                        .collect();
                    eprintln!(
                        "   {way:?} on {}: {result}; rows now {rows:?}",
                        crate::model::who(world, p)
                    );
                }
                let lost = entries.difference(&kept(m, world, p, &subject)).count();
                let deleting = matches!(
                    way,
                    Way::Forget | Way::ForgetWithPerson | Way::EraseStranded | Way::EraseArea
                );
                let note = if !now.is_empty() {
                    format!(
                        "{way:?}: {result}, still {:?}",
                        now.iter().map(|(a, p, _)| (a, p)).collect::<Vec<_>>()
                    )
                } else if deleting && !usable(world, m, p, &subject, &before).await {
                    format!("{way:?}: {result}, no vault to write to afterwards")
                } else if !deleting && lost > 0 {
                    format!("{way:?}: {result}, {lost} entries gone")
                } else {
                    free = true;
                    break;
                };
                tried.push(note);
            }
            if !free {
                return Err(Violation {
                    invariant: "5 NO DEAD END",
                    detail: format!(
                        "{} shows {:?} for the vaults of {}, and none of the ways out leads to a vault without a problem: {}",
                        crate::model::who(world, p),
                        before.iter().map(|(a, p, _)| (a, p)).collect::<Vec<_>>(),
                        world
                            .people
                            .iter()
                            .find(|x| x.id == subject)
                            .map_or("?", |x| x.name),
                        if tried.is_empty() {
                            "none applies".to_owned()
                        } else {
                            tried.join("; ")
                        }
                    ),
                });
            }
        }
    }
    Ok(())
}
