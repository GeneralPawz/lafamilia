//! The person's identity: made once, kept in the secure store, recovered
//! from a paper key, or handed from one phone to the next by a code.
//!
//! The identity is an X25519 key pair. Its secret never leaves the secure
//! store except sealed: under the recovery key for the server, to a new
//! phone's one-time key for a link.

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
    HealthMember, HealthProblem, HealthState, KEY_CONFIRMED, LINK_SECONDS, Link, Pins,
    SECRET_IDENTITY, Session, crypto, problem,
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
    pins: std::collections::BTreeMap<String, super::Pin>,
    epochs: std::collections::BTreeMap<String, u32>,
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
    Ok(read_stored(core)?.map(|stored| stored.person))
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

    pub(crate) fn start_session(&self, identity: Identity) {
        self.live().session = Some(Session::new(identity));
    }

    /// The server's keys and vaults, read now.
    pub(crate) async fn fetch_keys(&self) -> Result<Keys, CoreError> {
        self.call("GET", health_paths::KEYS, None::<&()>).await
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Where this phone stands, from what it knows: no call is made.
    pub fn health_state(&self) -> Result<HealthState, CoreError> {
        let stored = self.stored()?;
        let identity = read_identity(self, &stored.person)?;
        let mut live = self.live();
        let Some(mine) = stored.mine() else {
            live.session = None;
            return Ok(HealthState::NotSetUp);
        };
        let Some(identity) = identity else {
            live.session = None;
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
            live.session = None;
            return Ok(HealthState::KeysReplaced);
        }
        if live.session.is_none() {
            return Ok(HealthState::Locked);
        }
        drop(live);
        Ok(HealthState::Unlocked {
            recovery_confirmed: self.local.get::<bool>(KEY_CONFIRMED)?.unwrap_or(false),
        })
    }

    /// Asks the server for the keys and vaults and keeps the answer. If
    /// the phone is unlocked, it also keeps the key of every vault shared
    /// with it by sealing it to itself, and makes the vaults the person
    /// still lacks.
    pub async fn health_refresh(&self) -> Result<HealthState, CoreError> {
        self.fetch_health().await?;
        if matches!(self.health_state()?, HealthState::Unlocked { .. }) {
            self.adopt_grants().await?;
            self.make_missing_vaults().await?;
        }
        self.health_state()
    }

    /// Makes the person's keys and vaults, once. Returns the recovery key,
    /// which is shown this one time. The person must write it down; then
    /// [`Core::health_recovery_confirmed`].
    pub async fn health_set_up(&self) -> Result<String, CoreError> {
        let person = self.me()?;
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
        match self
            .call::<_, MyKeys>("POST", health_paths::KEYS, Some(&body))
            .await
        {
            Ok(_) => {}
            Err(CoreError::Server {
                status: 409, code, ..
            }) if code == "keys_exist" => {
                if made {
                    self.secrets.remove(SECRET_IDENTITY.to_owned())?;
                }
                return Err(problem(HealthProblem::AlreadySetUp));
            }
            Err(error) => return Err(error),
        }
        self.local.remove(KEY_CONFIRMED)?;
        self.start_session(identity.clone());
        self.fetch_health().await?;
        if !self.is_child()? {
            self.vault_create(&identity, &person, &[]).await?;
        }
        self.unlocked(|_, _| Ok(()))?;
        Ok(shown(&recovery))
    }

    /// The person has written the recovery key down.
    pub fn health_recovery_confirmed(&self) -> Result<(), CoreError> {
        self.local.set(KEY_CONFIRMED, &true)
    }

    /// Makes a new recovery key and replaces the box on the server, from
    /// an unlocked phone. The old key stops working.
    pub async fn health_new_recovery_key(&self) -> Result<String, CoreError> {
        let (identity, person) =
            self.unlocked(|session, stored| Ok((session.identity.clone(), stored.person.clone())))?;
        let recovery = RecoveryKey::generate().map_err(crypto)?;
        let body = self.recovery_body(&recovery, &person, &identity, None)?;
        let _: MyKeys = self.call("POST", health_paths::KEYS, Some(&body)).await?;
        self.local.remove(KEY_CONFIRMED)?;
        self.fetch_health().await?;
        Ok(shown(&recovery))
    }

    /// Opens the identity from the recovery key and the box on the server,
    /// and keeps it on this phone, unlocked. A key that does not open it is
    /// refused (`WrongRecoveryKey`).
    pub async fn health_recover(&self, recovery_key: String) -> Result<HealthState, CoreError> {
        let person = self.me()?;
        let recovery = RecoveryKey::parse(&recovery_key)
            .map_err(|_| problem(HealthProblem::WrongRecoveryKey))?;
        drop(Zeroizing::new(recovery_key));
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
        self.live().link = None;
        self.start_session(identity);
        self.fetch_health().await?;
        self.unlocked(|_, _| Ok(()))?;
        self.health_state()
    }

    /// Makes a new identity when the old one and the recovery key are both
    /// lost. The server deletes the person's own vaults and grants; everybody
    /// who shared with them sees a changed key. Returns the new recovery
    /// key.
    pub async fn health_start_over(&self) -> Result<String, CoreError> {
        let person = self.me()?;
        let current = self
            .fetch_keys()
            .await?
            .mine
            .ok_or_else(|| problem(HealthProblem::NotSetUp))?
            .public_key;
        let identity = Identity::generate().map_err(crypto)?;
        let recovery = RecoveryKey::generate().map_err(crypto)?;
        let body = self.recovery_body(&recovery, &person, &identity, Some(current))?;
        let before = self.secrets.get(SECRET_IDENTITY.to_owned())?;
        store_identity(self, &person, &identity)?;
        if let Err(error) = self
            .call::<_, MyKeys>("POST", health_paths::KEYS, Some(&body))
            .await
        {
            // The server still has the old key: so does the phone.
            match before {
                Some(text) => self.secrets.set(SECRET_IDENTITY.to_owned(), text)?,
                None => self.secrets.remove(SECRET_IDENTITY.to_owned())?,
            }
            return Err(error);
        }
        // The person's own vaults are gone, and so are edits not yet sent.
        for vault in self.stored()?.vaults {
            if vault.person_id == person {
                self.local.forget_space(&vault.id)?;
            }
        }
        self.local.remove(KEY_CONFIRMED)?;
        self.live().link = None;
        self.start_session(identity.clone());
        self.fetch_health().await?;
        if !self.is_child()? {
            self.vault_create(&identity, &person, &[]).await?;
        }
        self.unlocked(|_, _| Ok(()))?;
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
        self.start_session(identity);
        self.unlocked(|_, _| Ok(()))?;
        self.health_state()
    }

    /// Closes the vaults: the keys and everything read are dropped.
    pub fn health_lock(&self) {
        self.live().session = None;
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
        let mut pins = self.stored()?.pins;
        pins.absorb(Pins {
            person: person.clone(),
            pins: payload.pins,
            epochs: payload.epochs,
        });
        self.save_pins(&pins)?;
        // Done with the link: the old phone's copy is of no use any more.
        let _ = self.call_empty("DELETE", &path).await;
        self.live().link = None;
        self.start_session(identity);
        self.fetch_health().await?;
        self.unlocked(|_, _| Ok(()))?;
        self.health_state()
    }

    /// Stops showing the code.
    pub fn health_cancel_link(&self) {
        self.live().link = None;
    }

    /// The old phone, unlocked, has scanned the new phone's code and the
    /// person has confirmed that it is their own: hands over the identity,
    /// sealed to the one-time key in the code.
    pub async fn health_approve_link(&self, scanned: String) -> Result<(), CoreError> {
        let target = LinkTarget::parse(scanned.trim()).map_err(|_| CoreError::Invalid {
            reason: "this is not the code of a new phone".to_owned(),
        })?;
        let (payload, person) = self.unlocked(|session, stored| {
            let payload = LinkPayload {
                v: 1,
                secret: URL_SAFE_NO_PAD.encode(session.identity.secret()),
                pins: stored.pins.pins.clone(),
                epochs: stored.pins.epochs.clone(),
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
        let mut stored = self.stored()?;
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
        stored.pins.pin(&person, &server, true);
        self.save_pins(&stored.pins)?;
        self.reopen_grants();
        Ok(person)
    }

    /// Takes the key the server shows for somebody as the one to believe,
    /// not verified. Sharing with them works again.
    pub fn health_accept_key(&self, person: String) -> Result<(), CoreError> {
        let mut stored = self.stored()?;
        let server = stored
            .server_key(&person)
            .ok_or_else(|| problem(HealthProblem::NoKeys))?
            .to_owned();
        stored.pins.pin(&person, &server, false);
        self.save_pins(&stored.pins)?;
        self.reopen_grants();
        Ok(())
    }

    /// The people of the person's households and how far their keys are
    /// believed.
    pub fn health_members(&self) -> Result<Vec<HealthMember>, CoreError> {
        let stored = self.stored()?;
        let mut seen = std::collections::HashSet::new();
        let mut members = Vec::new();
        for household in self.households()? {
            for member in household.members {
                if member.person_id == stored.person || !seen.insert(member.person_id.clone()) {
                    continue;
                }
                members.push(HealthMember {
                    trust: stored.trust(&member.person_id),
                    person_id: member.person_id,
                    name: member.name,
                });
            }
        }
        Ok(members)
    }
}

impl Core {
    /// Grants are opened again against the remembered keys: a key that was
    /// accepted or verified may open what it did not before.
    fn reopen_grants(&self) {
        if let Some(session) = self.live().session.as_mut() {
            session.reset();
        }
    }
}
