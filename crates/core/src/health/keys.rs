//! The person's identity: made once, kept in the secure store, recovered
//! from a paper key, or handed from one phone to the next by a code.
//!
//! The identity is an X25519 key pair, and an Ed25519 key derived from it
//! to sign rosters. Its secret never leaves the secure store except sealed:
//! under the recovery key for the server, to a new phone's one-time key for
//! a link.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{KeyLink, Keys, MyKeys, SetKeys, health_paths};
use lafamilia_crypto::{
    Identity, LinkTarget, PublicKey, RecoveryKey, Zeroizing, open_identity, read_verify_text,
    seal_identity, verify_text,
};
use serde::{Deserialize, Serialize};

use super::{
    HealthMember, HealthProblem, HealthState, KEY_CHECK_READERS, KEY_CONFIRMED, LINK_SECONDS, Link,
    Listing, Pins, SECRET_IDENTITY, Session, Stored, crypto, problem, trust,
};
use crate::{Core, CoreError};

/// What the secure store keeps: `{"v":1,"person":…,"secret":…}`.
#[derive(Serialize, Deserialize)]
struct StoredIdentity {
    v: u8,
    person: String,
    secret: String,
}

/// What a phone that has the keys sends to a new one.
#[derive(Serialize, Deserialize)]
struct LinkPayload {
    v: u8,
    secret: String,
    pins: BTreeMap<String, super::Pin>,
    vaults: BTreeMap<String, super::VaultMemory>,
    gone: BTreeSet<String>,
    #[serde(default)]
    erased: BTreeSet<String>,
    #[serde(default)]
    keepers_of: BTreeMap<String, BTreeMap<String, String>>,
}

fn unreadable_identity() -> CoreError {
    CoreError::Storage {
        reason: "the identity on this phone cannot be read".to_owned(),
    }
}

fn read_stored(core: &Core) -> Result<Option<StoredIdentity>, CoreError> {
    let Some(text) = core.secrets.get(SECRET_IDENTITY.to_owned())? else {
        return Ok(None);
    };
    let text = Zeroizing::new(text);
    let stored: StoredIdentity = serde_json::from_str(&text).map_err(|_| unreadable_identity())?;
    if stored.v != 1 {
        return Err(unreadable_identity());
    }
    Ok(Some(stored))
}

/// Whose identity the secure store holds, if one.
pub(super) fn stored_person(core: &Core) -> Result<Option<String>, CoreError> {
    Ok(read_stored(core)?.map(|stored| {
        drop(Zeroizing::new(stored.secret));
        stored.person
    }))
}

/// This person's identity, if the phone has it. One that is somebody
/// else's is not used.
pub(super) fn read_identity(core: &Core, person: &str) -> Result<Option<Identity>, CoreError> {
    let Some(stored) = read_stored(core)? else {
        return Ok(None);
    };
    let secret = Zeroizing::new(stored.secret);
    if stored.person != person {
        return Ok(None);
    }
    let bytes = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(secret.as_bytes())
            .map_err(|_| unreadable_identity())?,
    );
    let bytes: [u8; 32] = bytes
        .as_slice()
        .try_into()
        .map_err(|_| unreadable_identity())?;
    Identity::from_secret(bytes)
        .map(Some)
        .map_err(|_| unreadable_identity())
}

pub(super) fn store_identity(
    core: &Core,
    person: &str,
    identity: &Identity,
) -> Result<(), CoreError> {
    let stored = StoredIdentity {
        v: 1,
        person: person.to_owned(),
        secret: URL_SAFE_NO_PAD.encode(identity.secret()),
    };
    let text = serde_json::to_string(&stored).map_err(|_| unreadable_identity())?;
    drop(Zeroizing::new(stored.secret));
    core.secrets
        .set(SECRET_IDENTITY.to_owned(), text)
        .map_err(Into::into)
}

fn unb64(text: &str) -> Result<Vec<u8>, CoreError> {
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| problem(HealthProblem::Unreadable))
}

/// The recovery key's text, as it is shown once.
fn shown(key: &RecoveryKey) -> String {
    let text = key.to_text();
    (*text).clone()
}

/// Whether the server took a new box for the recovery key.
enum Replaced {
    Yes,
    /// It did not: refused, or its listing still shows the old box.
    No(CoreError),
    /// An answer was lost and the server could not be asked afterwards.
    Unknown(CoreError),
}

/// Whether a failed request may have been carried out all the same.
fn may_have_been_taken(error: &CoreError) -> bool {
    match error {
        CoreError::Offline { .. } | CoreError::NotLaFamilia => true,
        CoreError::Server { status, .. } => *status >= 500,
        _ => false,
    }
}

impl Core {
    /// The identity's box for the server, under a recovery key.
    fn recovery_body(
        &self,
        recovery: &RecoveryKey,
        person: &str,
        identity: &Identity,
        replaces: Option<String>,
    ) -> Result<SetKeys, CoreError> {
        let boxed = seal_identity(recovery, person, identity).map_err(crypto)?;
        Ok(SetKeys {
            public_key: identity.public().to_text(),
            recovery_box: URL_SAFE_NO_PAD.encode(boxed),
            replaces,
        })
    }

    /// Sends a new box for the recovery key. The recovery sheet in the
    /// person's hand stops working once the server has it, so the
    /// confirmation is taken back before the request, and an answer that
    /// was lost is not taken for a refusal: the server is asked which box
    /// it has.
    async fn replace_box(&self, body: &SetKeys) -> Replaced {
        let error = match self
            .call::<_, MyKeys>("POST", health_paths::KEYS, Some(body))
            .await
        {
            Ok(_) => return Replaced::Yes,
            Err(error) => error,
        };
        if !may_have_been_taken(&error) {
            return Replaced::No(error);
        }
        match self.fetch_keys().await {
            Ok(keys) if keys.mine.as_ref() == Some(&my_keys(body)) => Replaced::Yes,
            Ok(_) => Replaced::No(error),
            Err(_) => Replaced::Unknown(error),
        }
    }

    /// A request whose answer has no body.
    pub(crate) async fn post_empty<B: Serialize>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<(), CoreError> {
        let url = format!("{}{path}", self.server()?.url);
        let json = serde_json::to_vec(body).map_err(|e| CoreError::Invalid {
            reason: e.to_string(),
        })?;
        let response = self.authorized("POST", &url, Some(&json)).await?;
        if (200..300).contains(&response.status) {
            Ok(())
        } else {
            Err(crate::refusal(&response))
        }
    }

    /// Takes `identity` as this phone's own and unlocks with it, in one
    /// step: nothing can see the keys without the session or the other way
    /// round. A phone that had another identity forgets the vaults of that
    /// one: no grant opens them any more. Returns whether the phone
    /// remembered vaults before.
    fn begin_session(
        &self,
        identity: &Identity,
        mine: Option<MyKeys>,
        link: Option<Pins>,
    ) -> Result<bool, CoreError> {
        self.health_step(|live, stored| {
            self.adopt_identity(stored, identity)?;
            // After adopting: what a phone remembers of vaults of a key that
            // is gone says nothing of the vaults of the new one.
            let person = stored.person.clone();
            let remembered = stored
                .pins
                .vaults
                .values()
                .any(|memory| memory.subject == person);
            if let Some(other) = link {
                stored.pins.absorb(other);
            }
            if let Some(mine) = mine {
                let members = stored
                    .keys
                    .take()
                    .map(|keys| keys.members)
                    .unwrap_or_default();
                stored.keys = Some(Keys {
                    mine: Some(mine),
                    members,
                });
            }
            live.link = None;
            live.session = Some(Session::new(identity.clone()));
            Ok(remembered)
        })
    }

    /// Makes `identity`'s key the phone's own. If it changes, the vaults the
    /// phone kept belong to a key that is gone: they are forgotten with
    /// their spaces, and the person's own vaults are not listed again.
    fn adopt_identity(&self, stored: &mut Stored, identity: &Identity) -> Result<(), CoreError> {
        let key = identity.public().to_text();
        if !stored.pins.key.is_empty() && stored.pins.key != key {
            for kept in std::mem::take(&mut stored.kept) {
                self.local.forget_space(&kept.vault.id)?;
            }
            let own: Vec<String> = stored
                .pins
                .vaults
                .iter()
                .filter(|(_, memory)| memory.subject == stored.person)
                .map(|(id, _)| id.clone())
                .collect();
            for id in own {
                stored.pins.vaults.remove(&id);
                stored.pins.gone.insert(id);
            }
        }
        stored.pins.key = key;
        Ok(())
    }

    fn restore_identity(&self, before: Option<Zeroizing<String>>) -> Result<(), CoreError> {
        match before {
            Some(text) => self
                .secrets
                .set(SECRET_IDENTITY.to_owned(), (*text).clone())?,
            None => self.secrets.remove(SECRET_IDENTITY.to_owned())?,
        }
        Ok(())
    }

    /// The server's keys and vaults, read now.
    pub(crate) async fn fetch_keys(&self) -> Result<Keys, CoreError> {
        self.call("GET", health_paths::KEYS, None::<&()>).await
    }

    /// Reads the listing again and makes the vaults the person lacks, after
    /// keys were made. The keys are in place already: what fails here is
    /// made good by the next refresh.
    async fn make_first_vaults(&self, listing: &Listing<'_>) -> Result<(), CoreError> {
        self.fetch_health(listing).await?;
        self.make_missing_vaults(listing).await
    }
}

fn my_keys(body: &SetKeys) -> MyKeys {
    MyKeys {
        public_key: body.public_key.clone(),
        recovery_box: body.recovery_box.clone(),
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Where this phone stands, from what it knows: no call is made, and
    /// nothing is changed, so a step in progress is never disturbed.
    pub fn health_state(&self) -> Result<HealthState, CoreError> {
        let mut live = self.live();
        let stored = self.stored()?;
        let identity = read_identity(self, &stored.person)?;
        let Some(mine) = stored.mine() else {
            return Ok(HealthState::NotSetUp);
        };
        let Some(identity) = identity else {
            if let Some(link) = &live.link {
                let waited = link.started.elapsed().as_secs();
                if waited < LINK_SECONDS {
                    return Ok(HealthState::WaitingForLink {
                        qr: link.offer.text(),
                        seconds_left: LINK_SECONDS - waited,
                    });
                }
                live.link = None;
            }
            return Ok(HealthState::KeysElsewhere);
        };
        live.link = None;
        if identity.public().to_text() != mine {
            return Ok(HealthState::KeysReplaced);
        }
        if live.session.is_none() {
            return Ok(HealthState::Locked);
        }
        drop(live);
        // The sheet counts as written down only while the server still has the
        // box that sheet opens.
        let confirmed = self.local.get::<String>(KEY_CONFIRMED)?;
        let current = stored
            .keys
            .as_ref()
            .and_then(|keys| keys.mine.as_ref())
            .map(|mine| mine.recovery_box.as_str());
        Ok(HealthState::Unlocked {
            recovery_confirmed: confirmed.as_deref().is_some() && confirmed.as_deref() == current,
            readers_checked: !self.local.get::<bool>(KEY_CHECK_READERS)?.unwrap_or(false),
        })
    }

    /// Asks the server for the keys and vaults and keeps the answer. If
    /// the phone is unlocked, it also makes up for what a restored server
    /// lost and makes the vaults the person still lacks.
    pub async fn health_refresh(&self) -> Result<HealthState, CoreError> {
        let listing = self.hold_listing().await;
        self.fetch_health(&listing).await?;
        if matches!(self.health_state()?, HealthState::Unlocked { .. }) {
            self.repair_and_make(&listing).await?;
        }
        self.health_state()
    }

    /// Makes the person's keys and vaults, once. Returns the recovery key,
    /// which is shown this one time. The person must write it down; then
    /// [`Core::health_recovery_confirmed`].
    ///
    /// Once the server has the keys, the recovery key is returned whatever
    /// else fails: the vaults that are still lacking are made by the next
    /// refresh.
    pub async fn health_set_up(&self) -> Result<String, CoreError> {
        let person = self.me()?;
        let listing = self.hold_listing().await;
        if self.fetch_keys().await?.mine.is_some() {
            return Err(problem(HealthProblem::AlreadySetUp));
        }
        // The identity goes to the secure store before the server hears of
        // its key: a key the server knows and this phone has lost would
        // leave the recovery key as the only way back.
        let (identity, made) = match read_identity(self, &person)? {
            Some(identity) => (identity, false),
            None => {
                let identity = Identity::generate().map_err(crypto)?;
                store_identity(self, &person, &identity)?;
                (identity, true)
            }
        };
        let recovery = RecoveryKey::generate().map_err(crypto)?;
        let body = self.recovery_body(&recovery, &person, &identity, None)?;
        self.local.remove(KEY_CONFIRMED)?;
        match self.replace_box(&body).await {
            Replaced::Yes => {}
            Replaced::No(CoreError::Server {
                status: 409, code, ..
            }) if code == "keys_exist" => {
                if made {
                    self.secrets.remove(SECRET_IDENTITY.to_owned())?;
                }
                return Err(problem(HealthProblem::AlreadySetUp));
            }
            Replaced::No(error) | Replaced::Unknown(error) => return Err(error),
        }
        self.begin_session(&identity, Some(my_keys(&body)), None)?;
        let _ = self.make_first_vaults(&listing).await;
        Ok(shown(&recovery))
    }

    /// The person has written the recovery key down: the one for the box the
    /// server has now. If another box is there later, because a request for a
    /// new key arrived late, the sheet is no longer counted as written down.
    pub fn health_recovery_confirmed(&self) -> Result<(), CoreError> {
        let boxed = self
            .peek()?
            .keys
            .and_then(|keys| keys.mine)
            .map(|mine| mine.recovery_box)
            .ok_or_else(|| problem(HealthProblem::NotSetUp))?;
        self.local.set(KEY_CONFIRMED, &boxed)
    }

    /// The person agrees that signing in as somebody else may wipe the health
    /// records this phone holds of another person, which may be the only
    /// copy and the only key. Without it that sign-in fails with
    /// `CoreError::HealthOfOther` and changes nothing; the sign-in is
    /// dropped, so the app asks, calls this, and starts the sign-in again.
    /// Valid for one sign-in; kept in memory only.
    pub fn allow_health_wipe(&self) {
        self.live().allow_wipe = true;
    }

    /// The person has looked through who sees their entries.
    pub fn health_readers_checked(&self) -> Result<(), CoreError> {
        self.local.remove(KEY_CHECK_READERS)
    }

    /// Makes a new recovery key and replaces the box on the server, from
    /// an unlocked phone. The old key stops working for the box the server
    /// has now. It still opens an older box that somebody kept, such as a
    /// backup of the server, and with it the identity and every entry written
    /// since, because the identity itself does not change. So this does not
    /// help against somebody who has seen the old sheet and can reach such a
    /// box; only [`Core::health_start_over`] does.
    pub async fn health_new_recovery_key(&self) -> Result<String, CoreError> {
        let listing = self.hold_listing().await;
        let (identity, person) =
            self.unlocked(|session, stored| Ok((session.identity.clone(), stored.person.clone())))?;
        let recovery = RecoveryKey::generate().map_err(crypto)?;
        let body = self.recovery_body(&recovery, &person, &identity, None)?;
        let confirmed = self.local.get::<String>(KEY_CONFIRMED)?;
        self.local.remove(KEY_CONFIRMED)?;
        match self.replace_box(&body).await {
            Replaced::Yes => {}
            Replaced::No(error) => {
                // The old box is still the server's: so is its sheet.
                if let Some(confirmed) = confirmed {
                    self.local.set(KEY_CONFIRMED, &confirmed)?;
                }
                return Err(error);
            }
            Replaced::Unknown(error) => return Err(error),
        }
        self.health_step(|_, stored| {
            if let Some(keys) = stored.keys.as_mut() {
                keys.mine = Some(my_keys(&body));
            }
            Ok(())
        })?;
        let _ = self.fetch_health(&listing).await;
        Ok(shown(&recovery))
    }

    /// Opens the identity from the recovery key and the box on the server,
    /// and keeps it on this phone, unlocked. A key that does not open it is
    /// refused (`WrongRecoveryKey`). A phone that knew nothing of the
    /// person's vaults has only the server's word for who sees them: it asks
    /// the person to look (`readers_checked`).
    pub async fn health_recover(&self, recovery_key: String) -> Result<HealthState, CoreError> {
        let person = self.me()?;
        let recovery = RecoveryKey::parse(&recovery_key)
            .map_err(|_| problem(HealthProblem::WrongRecoveryKey))?;
        drop(Zeroizing::new(recovery_key));
        let listing = self.hold_listing().await;
        let mine = self
            .fetch_keys()
            .await?
            .mine
            .ok_or_else(|| problem(HealthProblem::NotSetUp))?;
        let public = PublicKey::from_text(&mine.public_key).map_err(crypto)?;
        let sealed = unb64(&mine.recovery_box)?;
        let identity =
            open_identity(&recovery, &person, &public, &sealed).map_err(|error| match error {
                lafamilia_crypto::CryptoError::Open => problem(HealthProblem::WrongRecoveryKey),
                other => crypto(other),
            })?;
        store_identity(self, &person, &identity)?;
        // The person has the sheet that opened this box.
        self.local.set(KEY_CONFIRMED, &mine.recovery_box)?;
        let remembered = self.begin_session(&identity, Some(mine), None)?;
        if !remembered {
            self.local.set(KEY_CHECK_READERS, &true)?;
        }
        self.fetch_health(&listing).await?;
        self.health_state()
    }

    /// Makes a new identity when the old one and the recovery key are both
    /// lost. The server takes the person's grants away and deletes every
    /// vault left without a keeper who holds its key; everybody who shared
    /// with them sees a changed key. Returns the new recovery key.
    pub async fn health_start_over(&self) -> Result<String, CoreError> {
        let person = self.me()?;
        let listing = self.hold_listing().await;
        let current = self
            .fetch_keys()
            .await?
            .mine
            .ok_or_else(|| problem(HealthProblem::NotSetUp))?
            .public_key;
        let identity = Identity::generate().map_err(crypto)?;
        let recovery = RecoveryKey::generate().map_err(crypto)?;
        let body = self.recovery_body(&recovery, &person, &identity, Some(current))?;
        let before = self
            .secrets
            .get(SECRET_IDENTITY.to_owned())?
            .map(Zeroizing::new);
        let confirmed = self.local.get::<String>(KEY_CONFIRMED)?;
        store_identity(self, &person, &identity)?;
        self.local.remove(KEY_CONFIRMED)?;
        match self.replace_box(&body).await {
            Replaced::Yes => {}
            Replaced::No(error) => {
                // The server still has the old key: so does the phone.
                self.restore_identity(before)?;
                if let Some(confirmed) = confirmed {
                    self.local.set(KEY_CONFIRMED, &confirmed)?;
                }
                return Err(error);
            }
            Replaced::Unknown(error) => {
                self.restore_identity(before)?;
                return Err(error);
            }
        }
        self.begin_session(&identity, Some(my_keys(&body)), None)?;
        let _ = self.make_first_vaults(&listing).await;
        Ok(shown(&recovery))
    }

    /// Opens the vaults on this phone. The platform asks for a fingerprint
    /// first if the person wants one: that is a lock on the screens, not a
    /// key. Returns the state; only `Locked` and `Unlocked` can unlock.
    pub fn health_unlock(&self) -> Result<HealthState, CoreError> {
        let state = self.health_state()?;
        if state != HealthState::Locked {
            return Ok(state);
        }
        let person = self.me()?;
        let Some(identity) = read_identity(self, &person)? else {
            return self.health_state();
        };
        {
            // Another step may have unlocked meanwhile: that session stays.
            let mut live = self.live();
            if live.session.is_none() {
                live.session = Some(Session::new(identity));
            }
        }
        self.unlocked(|_, _| Ok(()))?;
        self.reseal_waiting()?;
        self.health_state()
    }

    /// Closes the vaults: the keys and everything read are dropped.
    pub fn health_lock(&self) {
        let mut live = self.live();
        live.session = None;
        live.left_ms = None;
    }

    /// The app left the screen. The core cannot lock by itself on a timer,
    /// so what is shown without a session (the attack screen, its
    /// notification) treats an unlocked session as closed once
    /// two minutes have passed since this call.
    pub fn health_left(&self, at_ms: i64) {
        self.live().left_ms = Some(at_ms);
    }

    /// The app is on screen again.
    pub fn health_back(&self) {
        self.live().left_ms = None;
    }

    /// A new phone shows a code. Only a phone that has no key yet may.
    pub fn health_begin_link(&self) -> Result<HealthState, CoreError> {
        match self.health_state()? {
            HealthState::NotSetUp => return Err(problem(HealthProblem::NotSetUp)),
            HealthState::KeysElsewhere | HealthState::WaitingForLink { .. } => {}
            _ => return Err(problem(HealthProblem::AlreadySetUp)),
        }
        let offer = lafamilia_crypto::LinkOffer::new().map_err(crypto)?;
        self.live().link = Some(Link {
            offer,
            started: Instant::now(),
        });
        self.health_state()
    }

    /// Looks whether the old phone has left the identity. Call it every two
    /// seconds while the code is shown.
    pub async fn health_poll_link(&self) -> Result<HealthState, CoreError> {
        let person = self.me()?;
        let (id, waited) = {
            let live = self.live();
            let Some(link) = live.link.as_ref() else {
                drop(live);
                return self.health_state();
            };
            (
                link.offer.id().map_err(crypto)?,
                link.started.elapsed().as_secs(),
            )
        };
        if waited >= LINK_SECONDS {
            self.live().link = None;
            return Err(problem(HealthProblem::LinkExpired));
        }
        let listing = self.hold_listing().await;
        let path = format!("{}/{id}", health_paths::LINKS);
        let left: KeyLink = match self.call("GET", &path, None::<&()>).await {
            Ok(left) => left,
            Err(CoreError::Server { status: 404, .. }) => return self.health_state(),
            Err(error) => return Err(error),
        };
        let sealed = unb64(&left.sealed)?;
        let payload = {
            let live = self.live();
            let Some(link) = live.link.as_ref() else {
                drop(live);
                return self.health_state();
            };
            link.offer.open(&person, &sealed).map_err(crypto)?
        };
        let payload: LinkPayload =
            serde_json::from_slice(&payload).map_err(|_| problem(HealthProblem::Unreadable))?;
        let secret = Zeroizing::new(payload.secret);
        if payload.v != 1 {
            return Err(problem(HealthProblem::Unreadable));
        }
        let bytes = Zeroizing::new(unb64(&secret)?);
        let bytes: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| problem(HealthProblem::Unreadable))?;
        let identity = Identity::from_secret(bytes).map_err(crypto)?;
        // The server's key is the check: an identity that is not the one
        // the server knows is not the person's.
        let mine = self
            .fetch_keys()
            .await?
            .mine
            .ok_or_else(|| problem(HealthProblem::NotSetUp))?;
        if mine.public_key != identity.public().to_text() {
            return Err(problem(HealthProblem::KeyMismatch));
        }
        store_identity(self, &person, &identity)?;
        let handed = Pins {
            person: person.clone(),
            pins: payload.pins,
            vaults: payload.vaults,
            gone: payload.gone,
            erased: payload.erased,
            keepers_of: payload.keepers_of,
            ..Pins::default()
        };
        self.begin_session(&identity, Some(mine), Some(handed))?;
        // Done with the link: the old phone's copy is of no use any more.
        let _ = self.call_empty("DELETE", &path).await;
        self.fetch_health(&listing).await?;
        self.health_state()
    }

    /// Stops showing the code.
    pub fn health_cancel_link(&self) {
        self.live().link = None;
    }

    /// The old phone, unlocked, has scanned the new phone's code and the
    /// person has confirmed that it is their own: hands over the identity,
    /// sealed to the one-time key in the code, with what the phone
    /// remembers.
    pub async fn health_approve_link(&self, scanned: String) -> Result<(), CoreError> {
        let target = LinkTarget::parse(scanned.trim()).map_err(|_| CoreError::Invalid {
            reason: "this is not the code of a new phone".to_owned(),
        })?;
        let (payload, person) = self.unlocked(|session, stored| {
            let payload = LinkPayload {
                v: 1,
                secret: URL_SAFE_NO_PAD.encode(session.identity.secret()),
                pins: stored.pins.pins.clone(),
                vaults: stored.pins.vaults.clone(),
                gone: stored.pins.gone.clone(),
                erased: stored.pins.erased.clone(),
                keepers_of: stored.pins.keepers_of.clone(),
            };
            let json =
                Zeroizing::new(
                    serde_json::to_vec(&payload).map_err(|_| CoreError::Invalid {
                        reason: "the keys cannot be handed over".to_owned(),
                    })?,
                );
            drop(Zeroizing::new(payload.secret));
            Ok((json, stored.person.clone()))
        })?;
        let sealed = target.seal(&person, &payload).map_err(crypto)?;
        let link = KeyLink {
            id: target.id().map_err(crypto)?,
            sealed: URL_SAFE_NO_PAD.encode(sealed),
        };
        self.post_empty(health_paths::LINKS, &link).await
    }

    /// The text of this person's own verification code, for the other
    /// person to scan.
    pub fn health_verify_code(&self) -> Result<String, CoreError> {
        let person = self.me()?;
        let identity =
            read_identity(self, &person)?.ok_or_else(|| problem(HealthProblem::NoKeys))?;
        Ok(verify_text(&person, identity.public()))
    }

    /// Checks a scanned verification code against the server's key for that
    /// person. Equal: the key is remembered as verified. Unequal:
    /// `KeyMismatch`, and nothing changes. Returns the person's id.
    pub fn health_verify(&self, scanned: String) -> Result<String, CoreError> {
        let (person, key) = read_verify_text(scanned.trim()).map_err(|_| CoreError::Invalid {
            reason: "this is not a verification code".to_owned(),
        })?;
        self.health_step(|_, stored| {
            if person == stored.person {
                return Err(CoreError::Invalid {
                    reason: "this is the code of this person's own phone".to_owned(),
                });
            }
            let server = stored
                .server_key(&person)
                .ok_or_else(|| problem(HealthProblem::NoKeys))?
                .to_owned();
            if server != key.to_text() {
                return Err(problem(HealthProblem::KeyMismatch));
            }
            self.believe(stored, &person, &server, true)?;
            Ok(person.clone())
        })
    }

    /// Takes the key the server shows for somebody as the one to believe,
    /// not verified (a key that was verified and is unchanged stays so), and
    /// the name the server gives them now, if the key is the one the person
    /// was shown. Sharing with them works again. This is also how a
    /// rename that the server made, or a person the server shows under the
    /// name of somebody else, is confirmed.
    pub fn health_accept_key(&self, person: String, key: String) -> Result<(), CoreError> {
        self.health_step(|_, stored| {
            let server = stored
                .server_key(&person)
                .ok_or_else(|| problem(HealthProblem::NoKeys))?
                .to_owned();
            if server != key {
                return Err(problem(HealthProblem::KeyChanged));
            }
            // A person whose key is the one checked, and whom the server only
            // named otherwise, stays checked.
            let verified = stored
                .pins
                .pins
                .get(&person)
                .is_some_and(|pin| pin.key == server && pin.verified);
            self.believe(stored, &person, &server, verified)
        })
    }

    /// The people of the person's households and how far their keys are
    /// believed.
    pub fn health_members(&self) -> Result<Vec<HealthMember>, CoreError> {
        let stored = self.peek()?;
        let mut seen = std::collections::HashSet::new();
        let mut members = Vec::new();
        for household in self.households()? {
            for member in household.members {
                if member.person_id == stored.person || !seen.insert(member.person_id.clone()) {
                    continue;
                }
                members.push(HealthMember {
                    trust: stored.trust(&member.person_id),
                    key: stored.server_key(&member.person_id).map(str::to_owned),
                    name: stored.pins.display_name(&member.person_id),
                    person_id: member.person_id,
                });
            }
        }
        Ok(members)
    }
}

impl Core {
    /// Believes `key` for `person`. A person whose key changed no longer
    /// has their old key vouch for vaults they alone kept, and what was
    /// refused for want of a key is judged again.
    fn believe(
        &self,
        stored: &mut Stored,
        person: &str,
        key: &str,
        verified: bool,
    ) -> Result<(), CoreError> {
        // Somebody the household does not list is not believed.
        if !stored.pins.pin(person, key, verified) {
            return Err(problem(HealthProblem::NotAllowed));
        }
        trust::forget_old_key(&mut stored.pins, person, key);
        let effects = trust::rejudge(stored);
        self.apply(effects)
    }
}
