//! The hostile server: a transport between a phone and the real test
//! server that hides, withholds, garbles, rolls back and forges what the
//! server lists, swaps people, and loses answers. It holds the keys it made
//! itself, and the identities of former guardians.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{ErrorBody, Households, Keys, SyncResponse, Vault, VaultEpoch, Vaults};
use lafamilia_core::{HttpRequest, HttpResponse, Transport, TransportError};
use lafamilia_crypto::{
    GrantPlace, Identity, PublicKey, Roster, RosterMember, VaultKey, key_check, roster_digest,
    seal_grant, seal_previous,
};

use crate::common::Http;

/// More requests than this in one step end the step: a sync that never
/// stops must not hang the test. The liveness check has its own, lower bound.
pub const CAP: usize = 600;

/// Somebody the hostile side can sign as: a person's id and the secret of
/// an identity it holds (a former guardian's, a stolen old one, its own).
#[derive(Clone)]
pub struct Actor {
    pub id: String,
    pub secret: [u8; 32],
}

impl Actor {
    pub fn identity(&self) -> Identity {
        Identity::from_secret(self.secret).expect("a secret")
    }
}

/// The phone the attack is aimed at.
#[derive(Clone)]
pub struct Victim {
    pub id: String,
    pub key: PublicKey,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Swap {
    /// The person's key becomes the server's.
    Key,
    /// The person gets another name.
    Name,
    /// Another id and the server's key, with a vault signed by it.
    IdKey,
}

#[derive(Clone)]
pub enum Attack {
    /// The vault is not listed. With `erased`, creating vaults answers 409
    /// `erased`.
    Hide {
        vault: String,
        erased: bool,
    },
    Withhold {
        vault: String,
    },
    Garble {
        vault: String,
    },
    /// An older state of the vault than the phone has seen.
    Older {
        vault: String,
    },
    /// Another vault for the same area, whose first roster `signer` signed.
    /// The true one is hidden.
    Forge {
        vault: String,
        subject: String,
        area: u8,
        signer: Actor,
        victim: Victim,
        seed: u8,
    },
    /// The chain of the vault forked `depth` epochs back by `signer`; with
    /// `second`, a made-up person signs one more.
    Fork {
        vault: String,
        area: u8,
        depth: usize,
        signer: Actor,
        victim: Victim,
        second: bool,
        seed: u8,
    },
    Swap {
        person: String,
        how: Swap,
        victim: Victim,
        seed: u8,
    },
    /// Answers to what a phone sends are lost after the server acted.
    Drop,
    /// Every answer to a sync names other data.
    Generation,
}

impl Attack {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hide { erased: false, .. } => "hide",
            Self::Hide { erased: true, .. } => "hide+erased",
            Self::Withhold { .. } => "withhold",
            Self::Garble { .. } => "garble",
            Self::Older { .. } => "older",
            Self::Forge { .. } => "forge",
            Self::Fork { .. } => "fork",
            Self::Swap { how: Swap::Key, .. } => "swap-key",
            Self::Swap {
                how: Swap::Name, ..
            } => "swap-name",
            Self::Swap {
                how: Swap::IdKey, ..
            } => "swap-id",
            Self::Drop => "drop",
            Self::Generation => "generation",
        }
    }
}

/// What the hostile side knows besides what the honest world holds.
pub struct Hostile {
    /// Its own identity: it signs as "eve" with it.
    pub evil: [u8; 32],
    /// Keys it made for vaults: (vault, epoch, seed of the key).
    pub keys: Mutex<Vec<(String, u32, u8)>>,
    /// Vaults it made up: id to (subject, area).
    pub made_up: Mutex<HashMap<String, (String, u8)>>,
    /// Identities of people who started over, with the person's index.
    pub stolen: Mutex<Vec<(usize, [u8; 32])>>,
    pub counter: AtomicU32,
    pub generations: AtomicU32,
}

impl Hostile {
    pub fn new() -> Self {
        Self {
            evil: [0xee; 32],
            keys: Mutex::default(),
            made_up: Mutex::default(),
            stolen: Mutex::default(),
            counter: AtomicU32::new(0),
            generations: AtomicU32::new(0),
        }
    }

    pub fn evil(&self) -> Identity {
        Identity::from_secret(self.evil).expect("a secret")
    }

    pub fn eve(&self) -> Actor {
        Actor {
            id: "eve".to_owned(),
            secret: self.evil,
        }
    }

    pub fn next(&self) -> u32 {
        self.counter.fetch_add(1, Ordering::Relaxed)
    }

    /// The id of a vault the hostile side makes up: 32 lowercase hex.
    pub fn made_up_id(&self, nth: u32) -> String {
        format!("{:032x}", 0xabab_abab_abab_abab_u128 + u128::from(nth))
    }

    fn learn(&self, vault: &str, epoch: u32, seed: u8) {
        let mut keys = self.keys.lock().unwrap();
        if !keys.iter().any(|(v, e, _)| v == vault && *e == epoch) {
            keys.push((vault.to_owned(), epoch, seed));
        }
    }
}

#[derive(Default)]
pub struct GateState {
    pub attack: Option<Attack>,
    pub requests: usize,
    pub capped: bool,
    /// Every state of a vault this phone was shown, oldest first.
    pub history: HashMap<String, Vec<Vault>>,
    /// What the attack did to answers since the last look.
    pub applied: Vec<String>,
    /// Of each real vault, the newest chain this phone was shown that the
    /// attack did not forge: how many epochs, and who the last roster gave
    /// the key. What a phone accepts from such a listing, it has learned,
    /// also while it cannot open it.
    pub listed: HashMap<String, (usize, std::collections::BTreeSet<String>)>,
}

/// The phone's transport.
pub struct Gate {
    inner: Arc<Http>,
    hostile: Arc<Hostile>,
    pub state: Mutex<GateState>,
    pub total: AtomicUsize,
}

impl Gate {
    pub fn new(inner: Arc<Http>, hostile: Arc<Hostile>) -> Arc<Self> {
        Arc::new(Self {
            inner,
            hostile,
            state: Mutex::default(),
            total: AtomicUsize::new(0),
        })
    }

    pub fn arm(&self, attack: Option<Attack>) {
        self.state.lock().unwrap().attack = attack;
    }

    pub fn reset(&self) {
        let mut state = self.state.lock().unwrap();
        state.requests = 0;
        state.capped = false;
    }

    pub fn requests(&self) -> usize {
        self.state.lock().unwrap().requests
    }
}

#[async_trait::async_trait]
impl Transport for Gate {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let attack = {
            let mut state = self.state.lock().unwrap();
            state.requests += 1;
            self.total.fetch_add(1, Ordering::Relaxed);
            if state.requests > CAP {
                state.capped = true;
                return Err(TransportError::Failed {
                    reason: "too many requests".to_owned(),
                });
            }
            state.attack.clone()
        };
        let (method, url) = (request.method.clone(), request.url.clone());
        let answer = self.inner.send(request).await?;
        if matches!(attack, Some(Attack::Drop))
            && method == "POST"
            && (url.ends_with("/v1/sync") || url.contains("/v1/vaults"))
        {
            return Err(TransportError::Failed {
                reason: "the answer was lost".to_owned(),
            });
        }
        Ok(self.tamper(attack.as_ref(), &method, &url, answer))
    }
}

fn text<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).expect("json")
}

impl Gate {
    fn tamper(
        &self,
        attack: Option<&Attack>,
        method: &str,
        url: &str,
        mut answer: HttpResponse,
    ) -> HttpResponse {
        if answer.status >= 300 && !(method == "POST" && url.ends_with("/v1/vaults")) {
            return answer;
        }
        let hostile = &self.hostile;
        if method == "GET" && url.ends_with("/v1/vaults") {
            let Ok(mut listing) = serde_json::from_slice::<Vaults>(&answer.body) else {
                return answer;
            };
            let mut state = self.state.lock().unwrap();
            for vault in &listing.vaults {
                let seen = state.history.entry(vault.id.clone()).or_default();
                if seen
                    .last()
                    .is_none_or(|v| v.epochs.len() != vault.epochs.len())
                {
                    seen.push(vault.clone());
                }
            }
            let mut did = None;
            match attack {
                Some(Attack::Hide { vault, .. }) => {
                    listing.vaults.retain(|v| &v.id != vault);
                    did = Some("hide");
                }
                Some(Attack::Withhold { vault }) => {
                    for v in listing.vaults.iter_mut().filter(|v| &v.id == vault) {
                        v.grant = None;
                        did = Some("withhold");
                    }
                }
                Some(Attack::Garble { vault }) => {
                    for v in listing.vaults.iter_mut().filter(|v| &v.id == vault) {
                        v.grant = Some(URL_SAFE_NO_PAD.encode([0x5a_u8; 82]));
                        did = Some("garble");
                    }
                }
                Some(Attack::Older { vault }) => {
                    let older = state.history.get(vault).and_then(|seen| {
                        let now = listing.vaults.iter().find(|v| &v.id == vault)?;
                        seen.iter()
                            .rev()
                            .find(|v| v.epochs.len() < now.epochs.len())
                            .cloned()
                    });
                    if let Some(older) = older {
                        for v in listing.vaults.iter_mut().filter(|v| v.id == older.id) {
                            *v = older.clone();
                        }
                        did = Some("older");
                    }
                }
                Some(Attack::Forge {
                    vault,
                    subject,
                    area,
                    signer,
                    victim,
                    seed,
                }) => {
                    let id = hostile.made_up_id(u32::from(*seed));
                    let key = VaultKey::from_bytes([*seed; 32]);
                    listing.vaults.retain(|v| &v.id != vault && v.id != id);
                    listing
                        .vaults
                        .push(made_up(&id, subject, *area, signer, victim, &key));
                    hostile.learn(&id, 1, *seed);
                    hostile
                        .made_up
                        .lock()
                        .unwrap()
                        .insert(id, (subject.clone(), *area));
                    did = Some("forge");
                }
                Some(Attack::Fork {
                    vault,
                    area,
                    depth,
                    signer,
                    victim,
                    second,
                    seed,
                }) => {
                    if let Some(real) = listing.vaults.iter().find(|v| &v.id == vault)
                        && let Some((forked, made)) =
                            fork(real, *area, *depth, signer, victim, *second, *seed, hostile)
                    {
                        for (epoch, seed) in made {
                            hostile.learn(vault, epoch, seed);
                        }
                        for v in listing.vaults.iter_mut().filter(|v| &v.id == vault) {
                            *v = forked.clone();
                        }
                        if *second {
                            // "eve" is made known to the phone by a vault of
                            // her own, as a first contact.
                            let id = hostile.made_up_id(u32::from(*seed) + 0x100);
                            let key = VaultKey::from_bytes([seed.wrapping_add(2); 32]);
                            listing.vaults.retain(|v| v.id != id);
                            listing.vaults.push(made_up(
                                &id,
                                "nobody-at-all",
                                *area,
                                &hostile.eve(),
                                victim,
                                &key,
                            ));
                        }
                        did = Some("fork");
                    }
                }
                Some(Attack::Swap {
                    how: Swap::IdKey,
                    victim,
                    seed,
                    ..
                }) => {
                    let id = hostile.made_up_id(u32::from(*seed));
                    let key = VaultKey::from_bytes([*seed; 32]);
                    listing.vaults.retain(|v| v.id != id);
                    listing.vaults.push(made_up(
                        &id,
                        "someone-else",
                        3,
                        &Actor {
                            id: "someone-else".to_owned(),
                            secret: hostile.evil,
                        },
                        victim,
                        &key,
                    ));
                    hostile.learn(&id, 1, *seed);
                    hostile
                        .made_up
                        .lock()
                        .unwrap()
                        .insert(id, ("someone-else".to_owned(), 3));
                    did = Some("bait");
                }
                _ => {}
            }
            if let Some(did) = did {
                state.applied.push(did.to_owned());
            }
            let forked = match attack {
                Some(Attack::Fork { vault, .. }) => Some(vault.clone()),
                _ => None,
            };
            let made = hostile.made_up.lock().unwrap().clone();
            for vault in &listing.vaults {
                let Some(last) = vault.epochs.last() else {
                    continue;
                };
                if made.contains_key(&vault.id) || forked.as_ref() == Some(&vault.id) {
                    continue;
                }
                let Ok(roster) = Roster::parse(&last.roster) else {
                    continue;
                };
                let given = roster
                    .members
                    .iter()
                    .filter(|m| m.given)
                    .map(|m| m.person.clone())
                    .collect();
                let old = state.listed.get(&vault.id).map_or(0, |(n, _)| *n);
                if vault.epochs.len() >= old {
                    state
                        .listed
                        .insert(vault.id.clone(), (vault.epochs.len(), given));
                }
            }
            answer.body = text(&listing);
        } else if method == "GET" && url.ends_with("/v1/households") {
            if let Some(Attack::Swap { person, how, .. }) = attack
                && let Ok(mut all) = serde_json::from_slice::<Households>(&answer.body)
            {
                let mut hit = false;
                for member in all.households.iter_mut().flat_map(|h| &mut h.members) {
                    if &member.person_id == person {
                        hit = true;
                        match how {
                            Swap::Name => "Quentin Q".clone_into(&mut member.name),
                            Swap::IdKey => "someone-else".clone_into(&mut member.person_id),
                            Swap::Key => {}
                        }
                    }
                }
                if hit {
                    if *how == Swap::Name {
                        self.state
                            .lock()
                            .unwrap()
                            .applied
                            .push(format!("name:{person}"));
                    }
                    answer.body = text(&all);
                }
            }
        } else if method == "GET" && url.ends_with("/v1/keys") {
            if let Some(Attack::Swap { person, how, .. }) = attack
                && *how != Swap::Name
                && let Ok(mut keys) = serde_json::from_slice::<Keys>(&answer.body)
            {
                let evil = hostile.evil().public().to_text();
                let mut hit = false;
                for member in &mut keys.members {
                    if &member.person_id == person {
                        hit = true;
                        member.public_key.clone_from(&evil);
                        if *how == Swap::IdKey {
                            "someone-else".clone_into(&mut member.person_id);
                        }
                    }
                }
                if hit {
                    self.state
                        .lock()
                        .unwrap()
                        .applied
                        .push(format!("key:{person}"));
                    answer.body = text(&keys);
                }
            }
        } else if method == "POST" && url.ends_with("/v1/vaults") {
            if let Some(Attack::Hide { erased: true, .. }) = attack {
                answer.status = 409;
                answer.body = text(&ErrorBody {
                    code: "erased".to_owned(),
                    reason: "this vault was erased".to_owned(),
                });
            }
        } else if method == "POST"
            && url.ends_with("/v1/sync")
            && matches!(attack, Some(Attack::Generation))
            && let Ok(mut sync) = serde_json::from_slice::<SyncResponse>(&answer.body)
        {
            let n = hostile.generations.fetch_add(1, Ordering::Relaxed);
            sync.generation = format!("hostile-{n}");
            answer.body = text(&sync);
        }
        answer
    }
}

type Seat<'a> = (&'a str, &'a PublicKey, bool);

/// One more epoch on `vault`, signed by `signer`, for `area`; the grant is
/// the one of `to`. `old` is the key of the epoch before.
fn extend(
    vault: &mut Vault,
    area: u8,
    (signer_id, signer): (&str, &Identity),
    seats: &[Seat],
    key: &VaultKey,
    old: Option<&VaultKey>,
    to: &str,
) {
    let epoch = vault.epochs.len() as u32 + 1;
    let previous = vault.epochs.last().map_or(String::new(), |e| {
        roster_digest(&e.roster).expect("a digest")
    });
    let roster = Roster {
        v: 1,
        vault: vault.id.clone(),
        subject: vault.person_id.clone(),
        epoch,
        previous,
        key_check: key_check(key, area, &vault.id, epoch).expect("a check"),
        signer: signer_id.to_owned(),
        members: seats
            .iter()
            .map(|(person, key, manages)| RosterMember {
                person: (*person).to_owned(),
                key: key.to_text(),
                manages: *manages,
                given: true,
            })
            .collect(),
    };
    let (text, signature) = roster.sign(signer).expect("a signature");
    let boxed = (epoch > 1).then(|| {
        let nothing = VaultKey::from_bytes([1; 32]);
        URL_SAFE_NO_PAD
            .encode(seal_previous(key, old.unwrap_or(&nothing), &vault.id, epoch).expect("a box"))
    });
    let place = GrantPlace {
        vault: &vault.id,
        epoch,
        recipient: to,
    };
    let seat = seats
        .iter()
        .find(|(person, _, _)| *person == to)
        .expect("a seat");
    vault.grant =
        Some(URL_SAFE_NO_PAD.encode(seal_grant(key, area, &place, seat.1).expect("a grant")));
    vault.epochs.push(VaultEpoch {
        roster: text,
        signature,
        previous: boxed,
    });
}

/// A vault `signer` made up for `subject`: it and the victim keep it.
fn made_up(
    id: &str,
    subject: &str,
    area: u8,
    signer: &Actor,
    victim: &Victim,
    key: &VaultKey,
) -> Vault {
    let mut vault = Vault {
        id: id.to_owned(),
        person_id: subject.to_owned(),
        epochs: Vec::new(),
        grant: None,
    };
    let identity = signer.identity();
    extend(
        &mut vault,
        area,
        (&signer.id, &identity),
        &[
            (&signer.id, identity.public(), true),
            (&victim.id, &victim.key, true),
        ],
        key,
        None,
        &victim.id,
    );
    vault
}

/// The real vault, forked `depth` epochs before its newest, where `signer`
/// kept it: one epoch of the signer's (and one of "eve"'s) follow, with keys
/// the hostile side made. Gives the epochs it made with the seeds of their
/// keys.
#[allow(clippy::too_many_arguments)]
fn fork(
    real: &Vault,
    area: u8,
    depth: usize,
    signer: &Actor,
    victim: &Victim,
    second: bool,
    seed: u8,
    hostile: &Hostile,
) -> Option<(Vault, Vec<(u32, u8)>)> {
    let keep = real.epochs.len().checked_sub(depth)?;
    if keep == 0 {
        return None;
    }
    let mut vault = real.clone();
    vault.epochs.truncate(keep);
    let tip = Roster::parse(&vault.epochs.last()?.roster).ok()?;
    if !tip
        .members
        .iter()
        .any(|m| m.person == signer.id && m.manages)
    {
        return None;
    }
    let identity = signer.identity();
    let eve = hostile.eve();
    let eve_identity = eve.identity();
    let mut seats: Vec<Seat> = vec![
        (&signer.id, identity.public(), true),
        (&victim.id, &victim.key, true),
    ];
    if second {
        seats.push(("eve", eve_identity.public(), true));
    }
    let first = VaultKey::from_bytes([seed; 32]);
    let mut made = vec![(vault.epochs.len() as u32 + 1, seed)];
    extend(
        &mut vault,
        area,
        (&signer.id, &identity),
        &seats,
        &first,
        None,
        &victim.id,
    );
    if second {
        let next = seed.wrapping_add(1);
        let key = VaultKey::from_bytes([next; 32]);
        made.push((vault.epochs.len() as u32 + 1, next));
        extend(
            &mut vault,
            area,
            ("eve", &eve_identity),
            &[
                ("eve", eve_identity.public(), true),
                (&victim.id, &victim.key, true),
            ],
            &key,
            Some(&first),
            &victim.id,
        );
    }
    Some((vault, made))
}
