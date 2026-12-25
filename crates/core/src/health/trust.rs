//! Whose roster chain a phone believes about a vault (docs/health-vaults.md).
//!
//! Pure functions: what the server listed and what the phone remembers go
//! in, a verdict and the new memory come out. Nothing here asks the server,
//! and nothing a server says about roles or members decides anything: only
//! signatures inside the chain, and what this phone has seen before.

use std::collections::{BTreeMap, HashSet};

use lafamilia_api::{MAX_VAULT_EPOCHS, Vault};
use lafamilia_crypto::{Chain, Roster, read_chain};

use super::{HealthProblem, Kept, Pins, Stored, VaultMemory};

/// A vault's id and a record's: 32 lowercase hex characters.
pub(crate) fn is_id(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What the phone does about a vault after judging a listing.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    /// Drop the space's records, outbox and cursor.
    Forget(String),
    /// Read the space from its start again: a restored server may have
    /// reused sequence numbers.
    ResetCursor(String),
}

/// A vault's rosters as a verified chain, for this vault and its subject.
pub(crate) fn read(vault: &Vault) -> Result<Chain, HealthProblem> {
    let shaped = vault.epochs.len() <= MAX_VAULT_EPOCHS
        && vault
            .epochs
            .iter()
            .enumerate()
            .all(|(i, epoch)| epoch.previous.is_some() == (i > 0));
    if !shaped {
        return Err(HealthProblem::Untrusted);
    }
    let chain = read_chain(
        vault
            .epochs
            .iter()
            .map(|epoch| (epoch.roster.as_str(), epoch.signature.as_str())),
    )
    .map_err(|_| HealthProblem::Untrusted)?;
    if chain
        .rosters
        .iter()
        .any(|roster| roster.vault != vault.id || roster.subject != vault.person_id)
    {
        return Err(HealthProblem::Untrusted);
    }
    Ok(chain)
}

/// The key a roster's signer signed with: the one the roster itself lists.
fn signer_key(roster: &Roster) -> &str {
    roster
        .member(&roster.signer)
        .map_or("", |member| member.key.as_str())
}

/// Whether some roster of the chain was signed by `person` with `key`.
pub(crate) fn signed_by(chain: &Chain, person: &str, key: &str) -> bool {
    !key.is_empty()
        && chain
            .rosters
            .iter()
            .any(|roster| roster.signer == person && signer_key(roster) == key)
}

/// Whether the newest roster of the chain was signed by `person` with `key`.
pub(crate) fn newest_signed_by(chain: &Chain, person: &str, key: &str) -> bool {
    !key.is_empty()
        && chain
            .rosters
            .last()
            .is_some_and(|roster| roster.signer == person && signer_key(roster) == key)
}

/// Judges a listed vault, in this order:
///
/// 1. The chain does not verify, or is for another vault or subject:
///    `Untrusted`.
/// 2. The phone remembers this vault: the chain must contain the epoch
///    remembered with the digest remembered, else `WentBack`.
/// 3. A roster was signed by this person's own key: accepted. That covers
///    one's own vaults after recovery.
/// 4. The phone remembers who kept the vaults of this subject, now or when
///    it last let go of them: one of the chain's signers must be somebody
///    (person and key) who kept one of them. The same person with another
///    key is `KeyChanged`, anybody else `Untrusted`.
/// 5. First contact, the accepted limit: the signer of the newest roster
///    must match the pin of that person; with no pin the key is pinned,
///    unverified.
/// 6. Every roster the phone has not vetted (those after the remembered
///    epoch, after the last one this person signed, or after the last one
///    signed with a key pinned now) must be signed with the key pinned for
///    its signer: a person who started over, or a key
///    that was replaced, no longer signs (`KeyChanged`).
///
/// On acceptance the memory of the vault is written, and members that a
/// roster of this person's own signing lists, and that have no pin, are
/// pinned unverified, newest roster first.
pub(crate) fn judge(vault: &Vault, pins: &mut Pins) -> Result<Chain, HealthProblem> {
    let chain = read(vault)?;
    let vetted = if let Some(memory) = pins.vaults.get(&vault.id) {
        let seen = (memory.epoch as usize)
            .checked_sub(1)
            .and_then(|at| chain.digests.get(at));
        if seen != Some(&memory.digest) {
            return Err(HealthProblem::WentBack);
        }
        memory.epoch as usize
    } else {
        if !signed_by(&chain, &pins.person, &pins.key) {
            known_signer(&chain, vault, pins)?;
        }
        0
    };
    let mine = chain
        .rosters
        .iter()
        .rposition(|roster| roster.signer == pins.person && signer_key(roster) == pins.key)
        .map_or(0, |at| at + 1);
    // A roster signed with a key that is pinned now vouches for the ones
    // before it: whoever was added by that key's owner was checked by them.
    // Otherwise a guardian who started over could never be added again,
    // since the first roster carries the key she had. Only somebody the
    // phone remembers as a keeper of this vault vouches, or, for a vault
    // that is new to it, a known keeper of that person's others; a pin that
    // a stranger got by some other vault must not lend its weight.
    let keepers = match pins.vaults.get(&vault.id) {
        Some(memory) => Some(memory.keepers.clone()),
        None => Some(known_keepers(pins, &vault.person_id)).filter(|known| !known.is_empty()),
    };
    let vouched = chain
        .rosters
        .iter()
        .rposition(|roster| {
            let key = signer_key(roster);
            keepers
                .as_ref()
                .is_none_or(|keepers| keepers.get(&roster.signer).map(String::as_str) == Some(key))
                && pins
                    .pins
                    .get(&roster.signer)
                    .is_some_and(|pin| pin.key == key)
        })
        .map_or(0, |at| at + 1);
    check_signers(&chain, vetted.max(mine).max(vouched), pins)?;
    remember(&chain, vault, pins);
    Ok(chain)
}

/// Rule 6 of [`judge`]: the rosters from index `from` on are signed with
/// the keys pinned for their signers.
fn check_signers(chain: &Chain, from: usize, pins: &Pins) -> Result<(), HealthProblem> {
    for roster in chain.rosters.iter().skip(from) {
        let key = signer_key(roster);
        let pinned = if roster.signer == pins.person {
            Some(pins.key.as_str())
        } else {
            pins.pins.get(&roster.signer).map(|pin| pin.key.as_str())
        };
        if pinned.is_some_and(|pinned| pinned != key) {
            return Err(HealthProblem::KeyChanged);
        }
    }
    Ok(())
}

/// Who kept the vaults of `subject` as far as the phone remembers: those of
/// the vaults it remembers, else those it remembered when it let go of
/// them, and whom the person took for a keeper on their own command.
fn known_keepers(pins: &Pins, subject: &str) -> BTreeMap<String, String> {
    let mut known = BTreeMap::new();
    for memory in pins.vaults.values().filter(|m| m.subject == subject) {
        known.extend(memory.keepers.clone());
    }
    if known.is_empty() {
        known = pins.keepers_of.get(subject).cloned().unwrap_or_default();
    }
    for (keeper, key) in pins.accepted.get(subject).into_iter().flatten() {
        known.entry(keeper.clone()).or_insert_with(|| key.clone());
    }
    known
}

/// Who signed the newest roster of a vault, with the key its roster lists
/// for them, if they keep it there. `None` for a chain that does not verify.
pub(crate) fn newest_signer(vault: &Vault) -> Option<(String, String)> {
    let chain = read(vault).ok()?;
    let last = chain.rosters.last()?;
    let signer = last.member(&last.signer)?;
    signer
        .manages
        .then(|| (last.signer.clone(), signer.key.clone()))
}

/// Steps 4 and 5 of [`judge`], for a vault the phone has not seen and none
/// of whose rosters it signed itself.
fn known_signer(chain: &Chain, vault: &Vault, pins: &mut Pins) -> Result<(), HealthProblem> {
    let others = known_keepers(pins, &vault.person_id);
    let signers = || {
        chain
            .rosters
            .iter()
            .map(|roster| (roster.signer.as_str(), signer_key(roster)))
    };
    if !others.is_empty() {
        let kept = |person: &str, key: Option<&str>| {
            others
                .get(person)
                .is_some_and(|known| key.is_none_or(|key| key == known))
        };
        return if signers().any(|(person, key)| kept(person, Some(key))) {
            Ok(())
        } else if signers().any(|(person, _)| kept(person, None)) {
            Err(HealthProblem::KeyChanged)
        } else {
            Err(HealthProblem::Untrusted)
        };
    }
    let last = chain.rosters.last().ok_or(HealthProblem::Untrusted)?;
    let (person, key) = (last.signer.as_str(), signer_key(last));
    // This person's own key is known: a roster claiming another is no
    // first contact.
    if person == pins.person {
        return Err(HealthProblem::Untrusted);
    }
    // What the person would have to accept first is not taken here: the
    // same refusal as for sharing with them.
    if pins.name_changed(person) {
        return Err(HealthProblem::KeyChanged);
    }
    match pins.pins.get(person).map(|pin| pin.key == key) {
        Some(true) => Ok(()),
        Some(false) => Err(HealthProblem::KeyChanged),
        None if pins.newcomer(person) => Err(HealthProblem::KeyChanged),
        // Nobody the household does not list is believed.
        None if pins.pin(person, key, false) => Ok(()),
        None => Err(HealthProblem::Untrusted),
    }
}

/// Writes what an accepted chain says: how far the vault goes, and who
/// keeps it. Pins the people of rosters this person signed.
fn remember(chain: &Chain, vault: &Vault, pins: &mut Pins) {
    let (Some(last), Some(digest)) = (chain.rosters.last(), chain.digests.last()) else {
        return;
    };
    pins.vaults.insert(
        vault.id.clone(),
        VaultMemory {
            subject: vault.person_id.clone(),
            epoch: chain.rosters.len() as u32,
            digest: digest.clone(),
            keepers: last
                .members
                .iter()
                .filter(|member| member.manages)
                .map(|member| (member.person.clone(), member.key.clone()))
                .collect(),
            // Kept once the vault opens: the chain does not say.
            area: pins.vaults.get(&vault.id).and_then(|memory| memory.area),
        },
    );
    // What is known of the subject's keepers now is what stays when the
    // vaults themselves are forgotten.
    let keepers = known_keepers(pins, &vault.person_id);
    pins.keepers_of.insert(vault.person_id.clone(), keepers);
    let (me, key) = (pins.person.clone(), pins.key.clone());
    for roster in chain.rosters.iter().rev() {
        if roster.signer != me || signer_key(roster) != key || key.is_empty() {
            continue;
        }
        for member in &roster.members {
            if member.person != me && !pins.pins.contains_key(&member.person) {
                pins.pin(&member.person, &member.key, false);
            }
        }
    }
}

/// Whether this person has accepted a vault themself, not merely taken the
/// server's word for it at first contact: it has a roster they signed, or one
/// signed by somebody whose key they checked.
pub(crate) fn accepted_by_self(pins: &Pins, vault: &Vault) -> bool {
    let Ok(chain) = read(vault) else {
        return false;
    };
    signed_by(&chain, &pins.person, &pins.key)
        || chain.rosters.iter().any(|roster| {
            pins.pins
                .get(&roster.signer)
                .is_some_and(|pin| pin.verified && pin.key == signer_key(roster))
        })
}

/// Whether the vault `target` may take in what the lost vault `lost` holds,
/// and if not, why not. Two things must be so:
///
/// - the newest roster of `target` was signed by somebody who keeps `lost` in
///   its last roster, with the key that roster lists for them (a vault of
///   one's own, `own`, takes in only what this person signed themself):
///   otherwise `Untrusted`;
/// - everybody who is given the key in `target` was given it in `lost`, with
///   the same key: otherwise `MoreReaders`. What was written since the vault
///   was lost must not reach somebody who could not read it then. Taking them
///   out of `target` is the way out.
pub(crate) fn vouches(
    target: &Vault,
    lost: &Vault,
    pins: &Pins,
    own: bool,
) -> Result<(), HealthProblem> {
    let (Ok(theirs), Ok(mine)) = (read(target), read(lost)) else {
        return Err(HealthProblem::Untrusted);
    };
    let (Some(newest), Some(last)) = (theirs.rosters.last(), mine.rosters.last()) else {
        return Err(HealthProblem::Untrusted);
    };
    let key = signer_key(newest);
    if key.is_empty() || (own && !(newest.signer == pins.person && key == pins.key)) {
        return Err(HealthProblem::Untrusted);
    }
    if !last
        .member(&newest.signer)
        .is_some_and(|member| member.manages && member.key == key)
    {
        return Err(HealthProblem::Untrusted);
    }
    let known = |reader: &&lafamilia_crypto::RosterMember| {
        last.member(&reader.person)
            .is_some_and(|before| before.given && before.key == reader.key)
    };
    if newest
        .members
        .iter()
        .filter(|member| member.given)
        .all(|member| known(&member))
    {
        Ok(())
    } else {
        Err(HealthProblem::MoreReaders)
    }
}

/// How many rosters of `held` the listed vault shows, if it shows a true
/// prefix and no more.
fn prefix_of(listed: &Vault, held: &Vault) -> Option<u32> {
    let n = listed.epochs.len();
    let same = listed
        .epochs
        .iter()
        .zip(&held.epochs)
        .all(|(a, b)| a.roster == b.roster && a.signature == b.signature);
    (n > 0 && n < held.epochs.len() && same).then_some(n as u32)
}

/// Whether the roster this phone holds of the vault names this person, with
/// their key, as a keeper. Not what the phone remembers of it: that may be
/// forgotten on purpose (`health_forget_person`) while the copy stays.
fn kept_by_me(pins: &Pins, kept: &Kept) -> bool {
    super::keeping(std::slice::from_ref(kept), pins).contains(&kept.vault.id)
}

/// Whether the listed grant or box is there and could be one: base64url
/// text. What it opens is another matter.
fn shaped(text: &Option<String>) -> bool {
    use base64::Engine;
    text.as_ref().is_some_and(|text| {
        !text.is_empty()
            && base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(text)
                .is_ok()
    })
}

/// The listed vault, with the grant and the boxes of the one held when the
/// listing has the same rosters and lacks them: the server hands them out,
/// nobody signs them, and a listing that lost them must not take the key
/// from the phone.
fn with_held_parts(held: Option<&Kept>, mut listed: Vault) -> Vault {
    let Some(held) = held.filter(|held| held.trusted) else {
        return listed;
    };
    let same = held.vault.epochs.len() == listed.epochs.len()
        && held
            .vault
            .epochs
            .iter()
            .zip(&listed.epochs)
            .all(|(a, b)| a.roster == b.roster && a.signature == b.signature);
    if !same {
        return listed;
    }
    if !shaped(&listed.grant) {
        listed.grant.clone_from(&held.vault.grant);
    }
    for (new, old) in listed.epochs.iter_mut().zip(&held.vault.epochs) {
        if new.previous.is_some() && !shaped(&new.previous) {
            new.previous.clone_from(&old.previous);
        }
    }
    listed
}

/// Takes the server's listing in. An entry that is accepted replaces the
/// one held. One that is refused never replaces a good one: the phone keeps
/// it and notes the problem. A vault that left the listing is kept, as
/// `Missing`, if this person keeps it; otherwise it is dropped, and the
/// memory of it stays.
///
/// Vaults are judged with those this person signed first, so that a made-up
/// vault listed before them cannot be the one that tells the phone who the
/// keepers are. The order they are kept in is the order they were first
/// accepted in: of two vaults of one person and area the earlier is the
/// vault.
pub(crate) fn take_listing(
    stored: &mut Stored,
    listed: Vec<Vault>,
    household_spaces: &HashSet<String>,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    let old_order: Vec<String> = stored.kept.iter().map(|k| k.vault.id.clone()).collect();
    let mut held: BTreeMap<String, Kept> = std::mem::take(&mut stored.kept)
        .into_iter()
        .map(|kept| (kept.vault.id.clone(), kept))
        .collect();
    let mut seen = HashSet::new();
    let mut vaults: Vec<Vault> = listed
        .into_iter()
        .filter(|vault| {
            is_id(&vault.id)
                && !household_spaces.contains(&vault.id)
                && !stored.pins.gone.contains(&vault.id)
                && seen.insert(vault.id.clone())
        })
        .collect();
    let listed_ids: Vec<String> = vaults.iter().map(|v| v.id.clone()).collect();
    let own = |vault: &Vault| {
        read(vault).is_ok_and(|chain| signed_by(&chain, &stored.pins.person, &stored.pins.key))
    };
    // Stable: the server's order is kept within each group.
    vaults.sort_by_key(|vault| !own(vault));
    let mut next = BTreeMap::new();
    for vault in vaults {
        let id = vault.id.clone();
        let before = held.remove(&id);
        let vault = with_held_parts(before.as_ref(), vault);
        let kept = match judge(&vault, &mut stored.pins) {
            Ok(_) => {
                if before.as_ref().is_some_and(|kept| kept.problem.is_some()) {
                    effects.push(Effect::ResetCursor(id.clone()));
                }
                accepted(before, vault)
            }
            Err(problem) => refused(before, vault, problem),
        };
        next.insert(id, kept);
    }
    for (id, kept) in held {
        if kept_by_me(&stored.pins, &kept) && !stored.pins.gone.contains(&id) {
            next.insert(
                id,
                Kept {
                    problem: Some(HealthProblem::Missing),
                    ..kept
                },
            );
        } else {
            effects.push(Effect::Forget(id));
        }
    }
    // A vault that this person keeps, by what the phone remembers of it, and
    // that is neither listed nor held: the server lost it, or hides it, and
    // this phone (linked to another one that knew it) has no copy. It is
    // shown as missing, and holds its area, so that a vault that somebody
    // else signed cannot take its place unnoticed.
    let mut absent = Vec::new();
    for (id, memory) in &stored.pins.vaults {
        let kept = !stored.pins.key.is_empty()
            && memory.keepers.get(&stored.pins.person) == Some(&stored.pins.key);
        if let Some(area) = memory
            .area
            .filter(|_| kept && !next.contains_key(id) && !stored.pins.gone.contains(id))
        {
            next.insert(id.clone(), Kept::remembered(id, &memory.subject, area));
            absent.push(id.clone());
        }
    }
    // Those held come first, in the order they were, then the new ones.
    let order: Vec<String> = old_order
        .into_iter()
        .chain(listed_ids)
        .chain(absent)
        .collect();
    stored.kept = order
        .into_iter()
        .filter_map(|id| next.remove(&id))
        .collect();
    effects
}

/// What is kept of a vault the phone accepted. If the phone held a state of
/// it that opened, the listing waits beside it until it opens too (see
/// `Kept::listed`); the same state again clears what was wrong.
fn accepted(before: Option<Kept>, vault: Vault) -> Kept {
    match before {
        Some(held) if held.trusted && held.area.is_some() => {
            let listed = (held.vault != vault).then_some(vault);
            // The same listing, which did not open before, still does not.
            let problem = held.problem.filter(|found| {
                matches!(found, HealthProblem::NotAllowed | HealthProblem::Unreadable)
                    && listed.is_some()
                    && held.listed == listed
            });
            Kept {
                listed,
                problem,
                behind: None,
                tried: None,
                fork_by_keeper: None,
                ..held
            }
        }
        _ => Kept::accepted(vault),
    }
}

/// What is kept of a vault the phone refused: the entry it had, with the
/// problem, or the listing as an entry that is never opened.
fn refused(before: Option<Kept>, vault: Vault, problem: HealthProblem) -> Kept {
    match before {
        Some(kept) if kept.trusted => {
            // Against the newest chain the phone accepted, opened or not.
            let behind = if problem == HealthProblem::WentBack {
                prefix_of(&vault, kept.listed.as_ref().unwrap_or(&kept.vault))
            } else {
                None
            };
            let tried = if behind == kept.behind {
                kept.tried
            } else {
                None
            };
            let fork = problem == HealthProblem::WentBack && behind.is_none();
            let fork_by_keeper = fork.then(|| signed_by_a_keeper_of(&vault, &kept.vault));
            Kept {
                problem: Some(problem),
                behind,
                tried,
                fork_by_keeper,
                ..kept
            }
        }
        _ => Kept {
            vault,
            trusted: false,
            problem: Some(problem),
            behind: None,
            tried: None,
            area: None,
            listed: None,
            fork_by_keeper: None,
        },
    }
}

/// Whether the newest roster of `listed` was signed by somebody who keeps
/// `held` in its last roster, with the key it lists for them.
fn signed_by_a_keeper_of(listed: &Vault, held: &Vault) -> bool {
    newest_signer(listed).is_some_and(|(signer, key)| {
        read(held).is_ok_and(|chain| {
            chain
                .rosters
                .last()
                .and_then(|last| last.member(&signer))
                .is_some_and(|member| member.manages && member.key == key)
        })
    })
}

/// Judges again what was refused, after a key was accepted or verified.
pub(crate) fn rejudge(stored: &mut Stored) -> Vec<Effect> {
    let mut effects = Vec::new();
    for at in 0..stored.kept.len() {
        // A refused listing is kept only when nothing accepted was held; one
        // that was is judged again by the next listing. A vault only
        // remembered has nothing to judge.
        if stored.kept[at].trusted || stored.kept[at].is_remembered() {
            continue;
        }
        let vault = stored.kept[at].vault.clone();
        match judge(&vault, &mut stored.pins) {
            Ok(_) => {
                effects.push(Effect::ResetCursor(vault.id.clone()));
                stored.kept[at] = Kept::accepted(vault);
            }
            Err(problem) => stored.kept[at].problem = Some(problem),
        }
    }
    effects
}

/// Forgets what was remembered of a person's vaults whose keepers all
/// started over: the person has another key now than the one remembered, and
/// so has everybody else who kept them. None of the old keys can vouch for
/// anything, and a keeper who is still the same would keep the memory. Run
/// after every key that is believed, since the last of the keepers to be
/// accepted is the one that completes it.
pub(crate) fn forget_old_key(pins: &mut Pins, person: &str, key: &str) {
    let believed = pins.pins.clone();
    let only_old = |keepers: &BTreeMap<String, String>| {
        keepers.get(person).is_some_and(|known| known != key)
            && keepers
                .iter()
                .all(|(who, known)| believed.get(who).is_some_and(|pin| pin.key != *known))
    };
    pins.vaults.retain(|_, memory| !only_old(&memory.keepers));
    pins.keepers_of.retain(|_, keepers| !only_old(keepers));
    pins.accepted.retain(|_, keepers| !only_old(keepers));
    pins.declined.retain(|_, keepers| !only_old(keepers));
}

#[cfg(test)]
mod tests {
    use lafamilia_api::VaultEpoch;
    use lafamilia_crypto::{Identity, RosterMember, VaultKey, key_check, roster_digest};

    use super::*;

    fn who(byte: u8) -> Identity {
        Identity::from_secret([byte; 32]).unwrap()
    }

    fn member(person: &str, id: &Identity, manages: bool) -> RosterMember {
        RosterMember {
            person: person.to_owned(),
            key: id.public().to_text(),
            manages,
            given: true,
        }
    }

    /// A vault of `subject` with one roster per entry of `signers`: each
    /// names its signer as keeper, and the people in `others` as readers.
    fn vault(
        id: &str,
        subject: &str,
        signers: &[(&str, &Identity)],
        others: &[(&str, &Identity)],
    ) -> Vault {
        let key = VaultKey::from_bytes([7; 32]);
        let mut epochs: Vec<VaultEpoch> = Vec::new();
        let mut previous = String::new();
        for (at, (signer, identity)) in signers.iter().enumerate() {
            let epoch = at as u32 + 1;
            // Every signer so far keeps the vault, and so does the next
            // one, so that each may sign the next roster.
            let mut members: Vec<RosterMember> = signers[..signers.len().min(at + 2)]
                .iter()
                .map(|(person, identity)| member(person, identity, true))
                .collect();
            let mut seen = HashSet::new();
            members.retain(|member| seen.insert(member.person.clone()));
            for (person, identity) in others {
                members.push(member(person, identity, false));
            }
            let roster = Roster {
                v: 1,
                vault: id.to_owned(),
                subject: subject.to_owned(),
                epoch,
                previous: previous.clone(),
                key_check: key_check(&key, 3, id, epoch).unwrap(),
                signer: (*signer).to_owned(),
                members,
            };
            let (text, signature) = roster.sign(identity).unwrap();
            previous = roster_digest(&text).unwrap();
            epochs.push(VaultEpoch {
                roster: text,
                signature,
                previous: (at > 0).then(|| "x".to_owned()),
            });
        }
        Vault {
            id: id.to_owned(),
            person_id: subject.to_owned(),
            epochs,
            grant: None,
        }
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    /// The household lists ada, bea, cy and eve; nobody else is believed.
    fn pins_of(me: &str, identity: &Identity) -> Pins {
        Pins {
            person: me.to_owned(),
            key: identity.public().to_text(),
            household: ["ada", "bea", "cy", "eve"]
                .into_iter()
                .map(|person| (person.to_owned(), person.to_uppercase()))
                .collect(),
            ..Pins::default()
        }
    }

    #[test]
    fn a_chain_that_does_not_verify_or_is_for_another_vault_is_untrusted() {
        let (ada, eve) = (who(1), who(2));
        let mut pins = pins_of("ada", &ada);
        let mut forged = vault(A, "ada", &[("ada", &ada)], &[]);
        forged.epochs[0].signature = vault(A, "ada", &[("ada", &eve)], &[]).epochs[0]
            .signature
            .clone();
        assert_eq!(
            judge(&forged, &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        let mut elsewhere = vault(A, "ada", &[("ada", &ada)], &[]);
        elsewhere.id = B.to_owned();
        assert_eq!(
            judge(&elsewhere, &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        let mut other_subject = vault(A, "ada", &[("ada", &ada)], &[]);
        other_subject.person_id = "bea".to_owned();
        assert_eq!(
            judge(&other_subject, &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        assert!(pins.vaults.is_empty());
    }

    #[test]
    fn what_the_phone_remembers_of_a_vault_must_be_in_the_chain() {
        let (ada, bea) = (who(1), who(2));
        let mut pins = pins_of("ada", &ada);
        let two = vault(A, "ada", &[("ada", &ada), ("ada", &ada)], &[("bea", &bea)]);
        judge(&two, &mut pins).unwrap();
        assert_eq!(pins.vaults[A].epoch, 2);
        // A chain that goes on from what is remembered is taken.
        let three = vault(
            A,
            "ada",
            &[("ada", &ada), ("ada", &ada), ("ada", &ada)],
            &[("bea", &bea)],
        );
        judge(&three, &mut pins).unwrap();
        assert_eq!(pins.vaults[A].epoch, 3);
        // Shorter is a step back; so is a different chain of the same length.
        assert_eq!(judge(&two, &mut pins).unwrap_err(), HealthProblem::WentBack);
        let other = vault(
            A,
            "ada",
            &[("ada", &ada), ("ada", &ada), ("ada", &ada)],
            &[("bea", &ada)],
        );
        assert_eq!(
            judge(&other, &mut pins).unwrap_err(),
            HealthProblem::WentBack
        );
        assert_eq!(pins.vaults[A].epoch, 3);
    }

    #[test]
    fn a_roster_signed_by_this_phones_own_key_is_taken_and_its_people_are_pinned() {
        let (ada, bea, cy) = (who(1), who(2), who(3));
        let mut pins = pins_of("ada", &ada);
        // Somebody else's key for the same person name is not mine.
        let forged = vault(A, "ada", &[("ada", &cy)], &[]);
        assert_eq!(
            judge(&forged, &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        let own = vault(A, "ada", &[("ada", &ada)], &[("bea", &bea)]);
        judge(&own, &mut pins).unwrap();
        assert_eq!(pins.pins["bea"].key, bea.public().to_text());
        assert!(!pins.pins["bea"].verified);
        // A pin that exists is not replaced.
        pins.pin("bea", "other", true);
        let own = vault(B, "ada", &[("ada", &ada)], &[("bea", &bea)]);
        judge(&own, &mut pins).unwrap();
        assert_eq!(pins.pins["bea"].key, "other");
    }

    #[test]
    fn a_new_vault_of_a_person_is_believed_only_if_somebody_who_kept_another_signed_it() {
        let (me, bea, bea_again, eve) = (who(1), who(2), who(3), who(4));
        let mut pins = pins_of("ada", &me);
        // Bea's first vault: first contact.
        judge(&vault(A, "bea", &[("bea", &bea)], &[]), &mut pins).unwrap();
        // Another vault of hers, signed by her: believed, whatever the pin.
        let more = "cccccccccccccccccccccccccccccccc";
        judge(&vault(more, "bea", &[("bea", &bea)], &[]), &mut pins).unwrap();
        // The same person with another key: a changed key.
        assert_eq!(
            judge(&vault(B, "bea", &[("bea", &bea_again)], &[]), &mut pins).unwrap_err(),
            HealthProblem::KeyChanged
        );
        // Anybody else is nobody this phone trusts for her.
        assert_eq!(
            judge(&vault(B, "bea", &[("eve", &eve)], &[]), &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        // A chain that also holds a roster of one who kept one is enough.
        judge(
            &vault(B, "bea", &[("bea", &bea), ("eve", &eve)], &[]),
            &mut pins,
        )
        .unwrap();
    }

    #[test]
    fn first_contact_pins_the_signer_and_a_pinned_key_must_match() {
        let (me, bea, other) = (who(1), who(2), who(3));
        let mut pins = pins_of("ada", &me);
        judge(&vault(A, "bea", &[("bea", &bea)], &[]), &mut pins).unwrap();
        assert_eq!(pins.pins["bea"].key, bea.public().to_text());
        assert!(!pins.pins["bea"].verified);
        // With the remembered vault gone, a pin decides.
        pins.vaults.clear();
        let mut pinned = pins.clone();
        judge(&vault(B, "bea", &[("bea", &bea)], &[]), &mut pinned).unwrap();
        assert_eq!(
            judge(&vault(B, "bea", &[("bea", &other)], &[]), &mut pins).unwrap_err(),
            HealthProblem::KeyChanged
        );
        // This person's own name with another key is no first contact.
        let mut fresh = pins_of("ada", &me);
        assert_eq!(
            judge(&vault(A, "bea", &[("ada", &other)], &[]), &mut fresh).unwrap_err(),
            HealthProblem::Untrusted
        );
    }

    #[test]
    fn somebody_the_household_does_not_list_is_never_pinned_and_a_swapped_name_is_a_changed_key() {
        let (me, bea, stranger) = (who(1), who(2), who(3));
        let mut pins = pins_of("ada", &me);
        // Not in the household: not believed, and no pin made.
        assert_eq!(
            judge(&vault(A, "dan", &[("dan", &stranger)], &[]), &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        assert!(pins.pins.is_empty() && pins.vaults.is_empty());
        assert!(!pins.pin("dan", "k", false));
        // Listed, but under the name of somebody pinned: changed, not pinned.
        pins.pin("bea", &bea.public().to_text(), true);
        pins.household.insert("cy".to_owned(), "Bea".to_owned());
        assert_eq!(
            judge(&vault(B, "cy", &[("cy", &stranger)], &[]), &mut pins).unwrap_err(),
            HealthProblem::KeyChanged
        );
        assert!(!pins.pins.contains_key("cy"));
        // A new id while a pinned person has left the household: a newcomer.
        pins.household.insert("cy".to_owned(), "Cy".to_owned());
        pins.household.remove("bea");
        assert_eq!(
            judge(&vault(B, "cy", &[("cy", &stranger)], &[]), &mut pins).unwrap_err(),
            HealthProblem::KeyChanged
        );
        assert!(!pins.pins.contains_key("cy"));
        // Every pin has the name the household gives.
        pins.household.insert("bea".to_owned(), "Bea".to_owned());
        pins.pin("cy", "k", false);
        assert!(pins.pins.values().all(|pin| !pin.name.is_empty()));
    }

    #[test]
    fn a_pinned_stranger_does_not_vouch_for_a_key_that_signs_after_a_keeper_started_over() {
        let (me, bea, bea_old, eve) = (who(1), who(2), who(3), who(4));
        let mut pins = pins_of("ada", &me);
        // Bea kept the vault with her old key; the phone remembers that.
        judge(&vault(A, "bea", &[("bea", &bea_old)], &[]), &mut pins).unwrap();
        // She started over, was checked, and eve was pinned some other way.
        pins.pin("bea", &bea.public().to_text(), true);
        pins.pin("eve", &eve.public().to_text(), false);
        // A chain that goes on under her old key, with eve signing the next
        // roster: nobody who kept the vault vouches for the old key.
        let forged = vault(
            A,
            "bea",
            &[("bea", &bea_old), ("bea", &bea_old), ("eve", &eve)],
            &[],
        );
        assert_eq!(
            judge(&forged, &mut pins).unwrap_err(),
            HealthProblem::KeyChanged
        );
        assert_eq!(pins.vaults[A].epoch, 1);
    }

    #[test]
    fn a_vault_may_take_in_a_lost_one_only_if_somebody_who_keeps_it_signed_the_newest_roster() {
        let (ada, bea, eve) = (who(1), who(2), who(3));
        let pins = pins_of("ada", &ada);
        let lost = vault(A, "dan", &[("ada", &ada)], &[("bea", &bea)]);
        // Signed by me, who keep the lost one: for a child, and for my own.
        let mine = vault(B, "dan", &[("ada", &ada)], &[]);
        assert_eq!(vouches(&mine, &lost, &pins, false), Ok(()));
        assert_eq!(vouches(&mine, &lost, &pins, true), Ok(()));
        // Signed by a reader of the lost one, or by a stranger: not.
        let by_reader = vault(B, "dan", &[("bea", &bea)], &[]);
        let by_stranger = vault(B, "dan", &[("eve", &eve)], &[]);
        assert_eq!(
            vouches(&by_reader, &lost, &pins, false),
            Err(HealthProblem::Untrusted)
        );
        assert_eq!(
            vouches(&by_stranger, &lost, &pins, false),
            Err(HealthProblem::Untrusted)
        );
        // A keeper of the lost one, with another key than the roster lists.
        let other_key = vault(B, "dan", &[("ada", &eve)], &[]);
        assert_eq!(
            vouches(&other_key, &lost, &pins, false),
            Err(HealthProblem::Untrusted)
        );
        // For one's own vault only this person's own signature counts.
        let also = vault(A, "dan", &[("ada", &ada), ("bea", &bea)], &[]);
        let bea_signed = vault(B, "dan", &[("ada", &ada), ("bea", &bea)], &[]);
        assert_eq!(vouches(&bea_signed, &also, &pins, false), Ok(()));
        assert_eq!(
            vouches(&bea_signed, &also, &pins, true),
            Err(HealthProblem::Untrusted)
        );
    }

    #[test]
    fn a_vault_with_a_reader_the_lost_one_did_not_have_takes_nothing_in() {
        let (ada, bea, eve) = (who(1), who(2), who(3));
        let pins = pins_of("ada", &ada);
        let lost = vault(A, "ada", &[("ada", &ada)], &[]);
        // Bea reads the listed one, not the lost one.
        let shared = vault(B, "ada", &[("ada", &ada)], &[("bea", &bea)]);
        assert_eq!(
            vouches(&shared, &lost, &pins, true),
            Err(HealthProblem::MoreReaders)
        );
        // A reader who has a key of the same person that the lost one did not
        // list is a reader of it all the same.
        let read_before = vault(A, "ada", &[("ada", &ada)], &[("bea", &bea)]);
        let other_key = vault(B, "ada", &[("ada", &ada)], &[("bea", &eve)]);
        assert_eq!(
            vouches(&other_key, &read_before, &pins, true),
            Err(HealthProblem::MoreReaders)
        );
        // Fewer or the same readers are fine.
        assert_eq!(vouches(&lost, &shared, &pins, true), Ok(()));
        assert_eq!(vouches(&shared, &read_before, &pins, true), Ok(()));
    }

    #[test]
    fn a_listing_never_replaces_a_good_entry_with_a_refused_one() {
        let (ada, eve) = (who(1), who(2));
        let mut stored = Stored {
            person: "ada".to_owned(),
            keys: None,
            kept: Vec::new(),
            pins: pins_of("ada", &ada),
        };
        let good = vault(A, "ada", &[("ada", &ada), ("ada", &ada)], &[]);
        assert!(take_listing(&mut stored, vec![good.clone()], &HashSet::new()).is_empty());
        assert!(stored.kept[0].trusted && stored.kept[0].problem.is_none());
        // One epoch back: noted, kept, and a true prefix is known.
        let short = vault(A, "ada", &[("ada", &ada)], &[]);
        take_listing(&mut stored, vec![short], &HashSet::new());
        assert_eq!(stored.kept[0].vault, good);
        assert_eq!(stored.kept[0].problem, Some(HealthProblem::WentBack));
        assert_eq!(stored.kept[0].behind, Some(1));
        // Signed by somebody else: refused, and not a prefix.
        let forged = vault(A, "ada", &[("ada", &eve)], &[]);
        take_listing(&mut stored, vec![forged], &HashSet::new());
        assert_eq!(stored.kept[0].vault, good);
        assert_eq!(stored.kept[0].behind, None);
        // The true state again clears it, and the cursor is read afresh.
        let effects = take_listing(&mut stored, vec![good.clone()], &HashSet::new());
        assert_eq!(effects, vec![Effect::ResetCursor(A.to_owned())]);
        assert_eq!(stored.kept[0].problem, None);
    }

    #[test]
    fn a_listing_that_waits_to_open_is_kept_when_the_vault_goes_missing_or_falls_back() {
        let ada = who(1);
        let mut stored = Stored {
            person: "ada".to_owned(),
            keys: None,
            kept: Vec::new(),
            pins: pins_of("ada", &ada),
        };
        let one = vault(A, "ada", &[("ada", &ada)], &[]);
        let two = vault(A, "ada", &[("ada", &ada), ("ada", &ada)], &[]);
        take_listing(&mut stored, vec![one.clone()], &HashSet::new());
        stored.kept[0].area = Some(super::super::HealthArea::Illness);
        // A newer state waits beside the one that opened.
        take_listing(&mut stored, vec![two.clone()], &HashSet::new());
        assert_eq!(stored.kept[0].vault, one);
        assert_eq!(stored.kept[0].listed, Some(two.clone()));
        // The server falls back to the first: a prefix of the newest chain
        // that was accepted, opened or not; the newer one stays.
        take_listing(&mut stored, vec![one.clone()], &HashSet::new());
        assert_eq!(stored.kept[0].problem, Some(HealthProblem::WentBack));
        assert_eq!(stored.kept[0].behind, Some(1));
        assert_eq!(stored.kept[0].listed, Some(two.clone()));
        // It loses the vault: still kept, as missing, with the newer one.
        take_listing(&mut stored, Vec::new(), &HashSet::new());
        assert_eq!(stored.kept[0].problem, Some(HealthProblem::Missing));
        assert_eq!(stored.kept[0].listed, Some(two));
    }

    /// Two keepers made a lost vault anew apart. The other one's version may
    /// be taken on command; one by somebody who was taken out may not.
    #[test]
    fn a_fork_says_whether_a_keeper_of_the_version_held_signed_it() {
        let (ada, bea) = (who(1), who(2));
        let of = |bea_keeps: bool| {
            let mut stored = Stored {
                person: "ada".to_owned(),
                keys: None,
                kept: Vec::new(),
                pins: pins_of("ada", &ada),
            };
            stored.pins.pin("bea", &bea.public().to_text(), true);
            let held = if bea_keeps {
                vault(A, "dan", &[("ada", &ada), ("bea", &bea)], &[])
            } else {
                vault(A, "dan", &[("ada", &ada), ("ada", &ada)], &[])
            };
            take_listing(&mut stored, vec![held], &HashSet::new());
            stored.kept[0].area = Some(super::super::HealthArea::Illness);
            take_listing(
                &mut stored,
                vec![vault(A, "dan", &[("bea", &bea), ("bea", &bea)], &[])],
                &HashSet::new(),
            );
            let kept = &stored.kept[0];
            assert_eq!(
                (kept.problem, kept.behind),
                (Some(HealthProblem::WentBack), None)
            );
            kept.fork_by_keeper
        };
        assert_eq!(of(true), Some(true));
        assert_eq!(of(false), Some(false));
    }

    #[test]
    fn a_vault_that_leaves_the_listing_is_kept_if_it_is_mine_and_dropped_if_only_read() {
        let (ada, bea) = (who(1), who(2));
        let mut stored = Stored {
            person: "ada".to_owned(),
            keys: None,
            kept: Vec::new(),
            pins: pins_of("ada", &ada),
        };
        let mine = vault(A, "ada", &[("ada", &ada)], &[]);
        let read = vault(B, "bea", &[("bea", &bea)], &[("ada", &ada)]);
        take_listing(&mut stored, vec![mine, read], &HashSet::new());
        let effects = take_listing(&mut stored, Vec::new(), &HashSet::new());
        assert_eq!(effects, vec![Effect::Forget(B.to_owned())]);
        assert_eq!(stored.kept.len(), 1);
        assert_eq!(stored.kept[0].problem, Some(HealthProblem::Missing));
        // What was learned of the dropped vault is remembered.
        assert!(stored.pins.vaults.contains_key(B));
        // A vault that was erased is not taken again; nor is a household's
        // space, nor an id of another shape.
        stored.pins.gone.insert(A.to_owned());
        let again = vault(A, "ada", &[("ada", &ada)], &[]);
        let spaces = HashSet::from([B.to_owned()]);
        let mut bad = vault(B, "bea", &[("bea", &bea)], &[]);
        bad.id = "short".to_owned();
        take_listing(
            &mut stored,
            vec![again, vault(B, "bea", &[("bea", &bea)], &[]), bad],
            &spaces,
        );
        assert!(stored.kept.is_empty());
    }

    #[test]
    fn a_keeper_the_person_accepted_vouches_for_the_vaults_of_the_subject_and_only_with_that_key() {
        let (me, bea, cy, other) = (who(1), who(2), who(3), who(4));
        let mut pins = pins_of("ada", &me);
        // Bea signs a vault of Tom's; the phone has only known Cy as a keeper.
        let own = |id: &str| vault(id, "tom", &[("cy", &cy)], &[]);
        judge(&own(A), &mut pins).unwrap();
        assert_eq!(pins.keepers_of["tom"].len(), 1);
        pins.pin("bea", &bea.public().to_text(), false);
        let theirs = vault(B, "tom", &[("bea", &bea)], &[]);
        assert_eq!(
            judge(&theirs, &mut pins).unwrap_err(),
            HealthProblem::Untrusted
        );
        pins.accepted.insert(
            "tom".to_owned(),
            BTreeMap::from([("bea".to_owned(), bea.public().to_text())]),
        );
        judge(&theirs, &mut pins).unwrap();
        // What is remembered of the vaults now names her, with the key.
        assert!(pins.keepers_of["tom"].contains_key("bea"));
        // The same person with another key is not who was accepted.
        let mut pins = pins_of("ada", &me);
        judge(&own(A), &mut pins).unwrap();
        pins.accepted.insert(
            "tom".to_owned(),
            BTreeMap::from([("bea".to_owned(), bea.public().to_text())]),
        );
        pins.pin("bea", &other.public().to_text(), false);
        assert_eq!(
            judge(&vault(B, "tom", &[("bea", &other)], &[]), &mut pins).unwrap_err(),
            HealthProblem::KeyChanged
        );
        assert_eq!(
            newest_signer(&theirs),
            Some(("bea".to_owned(), bea.public().to_text()))
        );
    }
}
