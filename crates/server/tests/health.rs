//! Keys, vaults and managed members over real HTTP. The records here are
//! sealed with the real crypto crate, as the phones do; the server only
//! sees text of the right shape.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AdvanceVault, ChangeRole, ErrorBody, Household, KeyLink, Keys, Me, Member, NewGrant,
    NewHousehold, NewInvitation, NewManagedMember, NewVault, NewVaults, Role, SetKeys,
    SpaceChanged, SyncRequest, SyncResponse, Vault, VaultEpoch, Vaults, family_paths, health_paths,
    paths,
};
use lafamilia_crypto::{
    EntryPlace, GrantPlace, Identity, RecoveryKey, Roster, RosterMember, VaultKey, key_check,
    roster_digest, seal_entry, seal_grant, seal_identity, seal_previous,
};
use lafamilia_server::secrets::random;
use lafamilia_server::testing::{TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Clock, Op, Record};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn hex_id() -> String {
    random::<16>().iter().map(|b| format!("{b:02x}")).collect()
}

/// What the server answered.
struct Reply {
    status: u16,
    text: String,
}

impl Reply {
    fn json<T: DeserializeOwned>(&self) -> T {
        assert!(
            (200..300).contains(&self.status),
            "{} {}",
            self.status,
            self.text
        );
        serde_json::from_str(&self.text).unwrap()
    }

    /// The status and the error's code, for a refusal.
    fn refused(&self) -> (u16, String) {
        let code = serde_json::from_str::<ErrorBody>(&self.text)
            .map_or_else(|_| self.text.clone(), |e| e.code);
        (self.status, code)
    }

    fn ok(self) -> Self {
        assert!(
            (200..300).contains(&self.status),
            "{} {}",
            self.status,
            self.text
        );
        self
    }
}

/// A signed-in phone.
struct Phone {
    http: reqwest::Client,
    server: String,
    token: String,
    clock: Clock,
    device: u64,
}

impl Phone {
    async fn send(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> Reply {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.server))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        Reply {
            status: response.status().as_u16(),
            text: response.text().await.unwrap(),
        }
    }

    async fn get(&self, path: &str) -> Reply {
        self.send(reqwest::Method::GET, path, None).await
    }

    async fn post(&self, path: &str, body: &impl Serialize) -> Reply {
        let body = serde_json::to_value(body).unwrap();
        self.send(reqwest::Method::POST, path, Some(body)).await
    }

    async fn delete(&self, path: &str) -> Reply {
        self.send(reqwest::Method::DELETE, path, None).await
    }

    async fn sync(&self, space: &str, cursor: u64, ops: Vec<Op>) -> Reply {
        self.post(
            family_paths::SYNC,
            &SyncRequest {
                space: space.to_owned(),
                cursor,
                ops,
            },
        )
        .await
    }

    async fn vaults(&self) -> Vec<Vault> {
        self.get(health_paths::VAULTS).await.json::<Vaults>().vaults
    }

    async fn vault_ids(&self) -> Vec<String> {
        self.vaults().await.into_iter().map(|v| v.id).collect()
    }

    /// This phone's slot: its device id as 16 hex characters.
    fn slot(&self) -> String {
        format!("{:016x}", self.device)
    }

    fn set(&mut self, now: u64, record: &str, value: &str) -> Op {
        let field = self.slot();
        self.set_field(now, record, &field, json!(value))
    }

    fn set_field(&mut self, now: u64, record: &str, field: &str, value: Value) -> Op {
        Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Set {
                field: field.to_owned(),
                value,
            },
        }
    }

    fn delete_record(&mut self, now: u64, record: &str) -> Op {
        Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Delete,
        }
    }
}

/// A person with a phone and, once set up, keys.
struct Person {
    subject: &'static str,
    name: &'static str,
    id: String,
    phone: Phone,
    identity: Identity,
}

impl Person {
    fn public(&self) -> String {
        self.identity.public().to_text()
    }

    async fn make_keys(&self) {
        self.keys_for(&self.identity, None).await.ok();
    }

    async fn keys_for(&self, identity: &Identity, replaces: Option<String>) -> Reply {
        let recovery = RecoveryKey::generate().unwrap();
        let sealed = seal_identity(&recovery, &self.id, identity).unwrap();
        self.phone
            .post(
                health_paths::KEYS,
                &SetKeys {
                    public_key: identity.public().to_text(),
                    recovery_box: b64(&sealed),
                    replaces,
                },
            )
            .await
    }
}

/// One person on a roster: whether they keep the vault or only read it, and
/// whether this epoch's key is given to them.
#[derive(Clone, Copy)]
struct Seat<'a> {
    who: &'a Person,
    manages: bool,
    given: bool,
}

fn keeper(who: &Person) -> Seat<'_> {
    Seat {
        who,
        manages: true,
        given: true,
    }
}

fn reader(who: &Person) -> Seat<'_> {
    Seat {
        who,
        manages: false,
        given: true,
    }
}

/// A vault as the phones that keep it have it: every epoch's key, roster and
/// box, and the grants of the newest one.
#[derive(Clone)]
struct Fresh {
    id: String,
    subject: String,
    key: VaultKey,
    keys: Vec<VaultKey>,
    epochs: Vec<VaultEpoch>,
    digests: Vec<String>,
    grants: Vec<NewGrant>,
}

impl Fresh {
    fn epoch(&self) -> u32 {
        self.epochs.len() as u32
    }

    /// The next roster, not signed yet, for the key `key`.
    fn roster(&self, signer: &Person, seats: &[Seat], key: &VaultKey) -> Roster {
        let epoch = self.epoch() + 1;
        Roster {
            v: 1,
            vault: self.id.clone(),
            subject: self.subject.clone(),
            epoch,
            previous: self.digests.last().cloned().unwrap_or_default(),
            key_check: key_check(key, 3, &self.id, epoch).unwrap(),
            signer: signer.id.clone(),
            members: seats
                .iter()
                .map(|seat| RosterMember {
                    person: seat.who.id.clone(),
                    key: seat.who.public(),
                    manages: seat.manages,
                    given: seat.given,
                })
                .collect(),
        }
    }

    /// Signs `roster` as the next epoch, with the box of the previous key and
    /// a grant for each seat that is given the key.
    fn push(&mut self, signer: &Person, roster: &Roster, key: VaultKey, seats: &[Seat]) {
        let epoch = self.epoch() + 1;
        let previous = self
            .keys
            .last()
            .map(|old| b64(&seal_previous(&key, old, &self.id, epoch).unwrap()));
        let (text, signature) = roster.sign(&signer.identity).unwrap();
        self.digests.push(roster_digest(&text).unwrap());
        self.epochs.push(VaultEpoch {
            roster: text,
            signature,
            previous,
        });
        self.grants = seats
            .iter()
            .filter(|seat| seat.given)
            .map(|seat| {
                let place = GrantPlace {
                    vault: &self.id,
                    epoch,
                    recipient: &seat.who.id,
                };
                let sealed = seal_grant(&key, 3, &place, seat.who.identity.public()).unwrap();
                NewGrant {
                    person_id: seat.who.id.clone(),
                    sealed: b64(&sealed),
                }
            })
            .collect();
        self.keys.push(key.clone());
        self.key = key;
    }

    /// The vault one epoch on, with a new key.
    fn next(&self, signer: &Person, seats: &[Seat]) -> Fresh {
        let key = VaultKey::generate().unwrap();
        let roster = self.roster(signer, seats, &key);
        let mut next = self.clone();
        next.push(signer, &roster, key, seats);
        next
    }

    /// What `POST /v1/vaults` takes: the vault with the chain it has.
    fn new_vault(&self) -> NewVault {
        NewVault {
            id: self.id.clone(),
            epochs: self.epochs.clone(),
            grants: self.grants.clone(),
        }
    }

    /// What `POST /v1/vaults/{id}/epochs` takes to bring a vault that is at
    /// epoch `from - 1` up to this one.
    fn advance(&self, from: u32) -> AdvanceVault {
        AdvanceVault {
            epoch: from,
            epochs: self.epochs[from as usize - 1..].to_vec(),
            grants: self.grants.clone(),
        }
    }

    fn path(&self) -> String {
        format!(
            "{}/{}{}",
            health_paths::VAULTS,
            self.id,
            health_paths::EPOCHS_SUFFIX
        )
    }
}

struct World {
    provider: TestProvider,
    server: TestServer,
    next_device: std::cell::Cell<u64>,
    household: Household,
    rosa: Person,
    grace: Person,
    ada: Person,
    bea: Person,
    tom: Person,
}

impl World {
    /// Rosa runs the server and the household Hopper. Grace and Bea are
    /// adults, Ada an admin, Tom a teen. Everybody but Tom has keys.
    async fn start() -> Self {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let mut world = Self {
            provider,
            server,
            next_device: std::cell::Cell::new(1),
            household: Household {
                id: String::new(),
                name: String::new(),
                role: Role::Admin,
                members: Vec::new(),
                spaces: Vec::new(),
            },
            rosa: placeholder(),
            grace: placeholder(),
            ada: placeholder(),
            bea: placeholder(),
            tom: placeholder(),
        };
        world.rosa = world.person("rosa", "Rosa").await;
        world.household = world
            .rosa
            .phone
            .post(
                family_paths::HOUSEHOLDS,
                &NewHousehold {
                    name: "Hopper".to_owned(),
                },
            )
            .await
            .json();
        world.grace = world.joined("grace", "Grace", Role::Adult).await;
        world.ada = world.joined("ada", "Ada", Role::Admin).await;
        world.bea = world.joined("bea", "Bea", Role::Adult).await;
        world.tom = world.joined("tom", "Tom", Role::Teen).await;
        for person in [&world.rosa, &world.grace, &world.ada, &world.bea] {
            person.make_keys().await;
        }
        world
    }

    async fn phone(&self, subject: &str, name: &str) -> Phone {
        self.provider.set_user(TestUser::new(subject, name));
        let device = self.next_device.get() + 1;
        self.next_device.set(device);
        Phone {
            http: reqwest::Client::new(),
            server: self.server.url.clone(),
            token: self.server.access_token().await,
            clock: Clock::new(device),
            device,
        }
    }

    async fn person(&self, subject: &'static str, name: &'static str) -> Person {
        let phone = self.phone(subject, name).await;
        let me: Me = phone.get(paths::ME).await.json();
        Person {
            subject,
            name,
            id: me.person_id,
            phone,
            identity: Identity::generate().unwrap(),
        }
    }

    async fn joined(&self, subject: &'static str, name: &'static str, role: Role) -> Person {
        let invitation: lafamilia_api::Invitation = self
            .rosa
            .phone
            .post(
                &format!(
                    "{}/{}{}",
                    family_paths::HOUSEHOLDS,
                    self.household.id,
                    family_paths::INVITATIONS_SUFFIX
                ),
                &NewInvitation { role },
            )
            .await
            .json();
        let person = self.person(subject, name).await;
        person
            .phone
            .post(
                family_paths::ACCEPT_INVITATION,
                &lafamilia_api::AcceptInvitation {
                    code: invitation.code,
                },
            )
            .await
            .ok();
        person
    }

    /// Another phone of somebody.
    async fn second_phone(&self, person: &Person) -> Phone {
        self.phone(person.subject, person.name).await
    }

    fn now(&self) -> u64 {
        self.server.state.clock.now() as u64 * 1000
    }

    async fn managed_member(&self, name: &str) -> Member {
        self.rosa
            .phone
            .post(
                &format!(
                    "{}/{}{}",
                    family_paths::HOUSEHOLDS,
                    self.household.id,
                    health_paths::MEMBERS_SUFFIX
                ),
                &NewManagedMember {
                    name: name.to_owned(),
                },
            )
            .await
            .json()
    }
}

fn placeholder() -> Person {
    Person {
        subject: "",
        name: "",
        id: String::new(),
        phone: Phone {
            http: reqwest::Client::new(),
            server: String::new(),
            token: String::new(),
            clock: Clock::new(0),
            device: 0,
        },
        identity: Identity::generate().unwrap(),
    }
}

/// A vault of `subject` at epoch 1 whose roster `signer` signs. The signer
/// keeps it and so does everybody in `keepers`; `readers` read it.
fn kept(subject: &str, signer: &Person, keepers: &[&Person], readers: &[&Person]) -> Fresh {
    kept_under(&hex_id(), subject, signer, keepers, readers)
}

/// [`kept`] under the given id.
fn kept_under(
    id: &str,
    subject: &str,
    signer: &Person,
    keepers: &[&Person],
    readers: &[&Person],
) -> Fresh {
    let key = VaultKey::generate().unwrap();
    let mut seats = vec![keeper(signer)];
    seats.extend(
        keepers
            .iter()
            .filter(|p| p.id != signer.id)
            .map(|p| keeper(p)),
    );
    seats.extend(
        readers
            .iter()
            .filter(|p| p.id != signer.id)
            .map(|p| reader(p)),
    );
    let mut vault = Fresh {
        id: id.to_owned(),
        subject: subject.to_owned(),
        key: key.clone(),
        keys: Vec::new(),
        epochs: Vec::new(),
        digests: Vec::new(),
        grants: Vec::new(),
    };
    let roster = vault.roster(signer, &seats, &key);
    vault.push(signer, &roster, key, &seats);
    vault
}

/// A vault of `subject` that `signer` keeps and `holders` read.
fn fresh(subject: &str, signer: &Person, holders: &[&Person]) -> Fresh {
    kept(subject, signer, &[], holders)
}

async fn make(by: &Person, subject: &str, known: u32, vaults: Vec<&Fresh>) -> Reply {
    by.phone
        .post(
            health_paths::VAULTS,
            &NewVaults {
                person_id: subject.to_owned(),
                known,
                vaults: vaults.into_iter().map(Fresh::new_vault).collect(),
            },
        )
        .await
}

/// One vault of the person's own, read by the given people.
async fn own_vault(owner: &Person, known: u32, holders: &[&Person]) -> Fresh {
    let vault = fresh(&owner.id, owner, holders);
    make(owner, &owner.id, known, vec![&vault]).await.ok();
    vault
}

fn entry(
    vault: &str,
    key: &VaultKey,
    record: &str,
    slot: &str,
    epoch: u32,
    plain: &[u8],
) -> String {
    let place = EntryPlace {
        vault,
        record,
        slot,
        epoch,
    };
    b64(&seal_entry(key, &place, plain).unwrap())
}

/// A sealed value for `phone`'s slot of a record.
fn sealed(vault: &Fresh, phone: &Phone, record: &str, text: &str) -> String {
    entry(
        &vault.id,
        &vault.key,
        record,
        &phone.slot(),
        1,
        text.as_bytes(),
    )
}

/// What a device holds after reading these changes.
fn state_of(changes: &[Op]) -> std::collections::BTreeMap<String, Record> {
    let mut records: std::collections::BTreeMap<String, Record> = Default::default();
    for op in changes {
        records
            .entry(op.record.clone())
            .or_default()
            .apply(op.stamp, &op.change);
    }
    records
}

/// What is alive in each record after reading these changes. A device that
/// kept a slot the server has since dropped holds the same live fields.
fn live_of(changes: &[Op]) -> std::collections::BTreeMap<String, Vec<(String, Value)>> {
    state_of(changes)
        .into_iter()
        .map(|(id, record)| {
            let live = record
                .live()
                .map(|(f, v)| (f.to_owned(), v.clone()))
                .collect();
            (id, live)
        })
        .collect()
}

// --- managed members ---------------------------------------------------------

#[tokio::test]
async fn an_admin_adds_a_managed_member_without_a_sign_in_and_others_cannot() {
    let world = World::start().await;
    let kim = world.managed_member("  Kim ").await;
    assert_eq!(
        (kim.name.as_str(), kim.role, kim.managed),
        ("Kim", Role::Child, true)
    );

    let households: lafamilia_api::Households =
        world.rosa.phone.get(family_paths::HOUSEHOLDS).await.json();
    let members = &households.households[0].members;
    assert!(
        members
            .iter()
            .any(|m| m.person_id == kim.person_id && m.managed)
    );
    assert!(
        members
            .iter()
            .filter(|m| m.person_id != kim.person_id)
            .all(|m| !m.managed)
    );

    let path = format!(
        "{}/{}{}",
        family_paths::HOUSEHOLDS,
        world.household.id,
        health_paths::MEMBERS_SUFFIX
    );
    let new = NewManagedMember {
        name: "Max".to_owned(),
    };
    // An adult is a member but no admin; a stranger learns nothing.
    assert_eq!(world.grace.phone.post(&path, &new).await.refused().0, 403);
    let blank = NewManagedMember {
        name: " ".to_owned(),
    };
    assert_eq!(
        world.rosa.phone.post(&path, &blank).await.refused(),
        (400, "invalid_name".to_owned())
    );
    let world = world;
    let zed = world.person("zed", "Zed").await;
    assert_eq!(
        zed.phone.post(&path, &new).await.refused(),
        (404, "not_found".to_owned())
    );
    // The household's members see her with the flag.
    let seen: lafamilia_api::Households =
        world.grace.phone.get(family_paths::HOUSEHOLDS).await.json();
    assert!(
        seen.households[0]
            .members
            .iter()
            .any(|m| m.name == "Kim" && m.managed)
    );
}

// --- keys --------------------------------------------------------------------

#[tokio::test]
async fn keys_are_checked_listed_to_housemates_and_replaced_only_by_name() {
    let world = World::start().await;
    let mine: Keys = world.grace.phone.get(health_paths::KEYS).await.json();
    assert_eq!(mine.mine.as_ref().unwrap().public_key, world.grace.public());
    // Housemates with keys, not oneself, not Tom who made none.
    let seen: Vec<_> = mine.members.iter().map(|m| m.person_id.clone()).collect();
    let mut want = vec![
        world.rosa.id.clone(),
        world.ada.id.clone(),
        world.bea.id.clone(),
    ];
    want.sort();
    assert_eq!(seen, want);
    let tom: Keys = world.tom.phone.get(health_paths::KEYS).await.json();
    assert!(tom.mine.is_none());

    // Not in their format.
    let bad = |key: &str, boxed: &str| SetKeys {
        public_key: key.to_owned(),
        recovery_box: boxed.to_owned(),
        replaces: None,
    };
    let good_box = b64(&[1u8; 73]);
    assert_eq!(
        world
            .tom
            .phone
            .post(health_paths::KEYS, &bad("abc", &good_box))
            .await
            .refused(),
        (400, "invalid_keys".to_owned())
    );
    assert_eq!(
        world
            .tom
            .phone
            .post(
                health_paths::KEYS,
                &bad(&world.tom.public(), &b64(&[1u8; 72]))
            )
            .await
            .refused()
            .0,
        400
    );
    assert_eq!(
        world
            .tom
            .phone
            .post(
                health_paths::KEYS,
                &bad(&world.tom.public(), &b64(&[2u8; 73]))
            )
            .await
            .refused()
            .0,
        400
    );
    assert!(
        world
            .tom
            .phone
            .get(health_paths::KEYS)
            .await
            .json::<Keys>()
            .mine
            .is_none()
    );

    // The first keys are made, the same key replaces the box only.
    assert_eq!(
        world.tom.keys_for(&world.tom.identity, None).await.status,
        201
    );
    let before: Keys = world.tom.phone.get(health_paths::KEYS).await.json();
    assert_eq!(
        world.tom.keys_for(&world.tom.identity, None).await.status,
        200
    );
    let after: Keys = world.tom.phone.get(health_paths::KEYS).await.json();
    assert_eq!(
        before.mine.as_ref().unwrap().public_key,
        after.mine.as_ref().unwrap().public_key
    );
    assert_ne!(
        before.mine.unwrap().recovery_box,
        after.mine.unwrap().recovery_box
    );

    // Other keys need the current key to be named.
    let other = Identity::generate().unwrap();
    assert_eq!(
        world.tom.keys_for(&other, None).await.refused(),
        (409, "keys_exist".to_owned())
    );
    let wrong = Some(Identity::generate().unwrap().public().to_text());
    assert_eq!(
        world.tom.keys_for(&other, wrong).await.refused(),
        (409, "keys_exist".to_owned())
    );
    let current = world.tom.public();
    assert_eq!(
        world
            .tom
            .phone
            .get(health_paths::KEYS)
            .await
            .json::<Keys>()
            .mine
            .unwrap()
            .public_key,
        current
    );

    // Somebody in another household is not listed, and sees none of ours.
    let other_household: Household = world
        .rosa
        .phone
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Other".to_owned(),
            },
        )
        .await
        .json();
    let invitation: lafamilia_api::Invitation = world
        .rosa
        .phone
        .post(
            &format!(
                "{}/{}{}",
                family_paths::HOUSEHOLDS,
                other_household.id,
                family_paths::INVITATIONS_SUFFIX
            ),
            &NewInvitation { role: Role::Adult },
        )
        .await
        .json();
    let zed = world.person("zed", "Zed").await;
    zed.phone
        .post(
            family_paths::ACCEPT_INVITATION,
            &lafamilia_api::AcceptInvitation {
                code: invitation.code,
            },
        )
        .await
        .ok();
    zed.make_keys().await;
    let zeds: Keys = zed.phone.get(health_paths::KEYS).await.json();
    assert_eq!(
        zeds.members
            .iter()
            .map(|m| &m.person_id)
            .collect::<Vec<_>>(),
        [&world.rosa.id]
    );
    assert!(
        !world
            .grace
            .phone
            .get(health_paths::KEYS)
            .await
            .json::<Keys>()
            .members
            .iter()
            .any(|m| m.person_id == zed.id)
    );
}

// --- who may reach a vault ---------------------------------------------------

#[tokio::test]
async fn another_adult_the_household_admin_and_the_instance_admin_get_404_on_read_and_write() {
    let mut world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = vault.id.clone();
    let record = hex_id();
    let now = world.now();
    let value = sealed(&vault, &world.grace.phone, &record, "x");
    let op = world.grace.phone.set(now, &record, &value);
    world.grace.phone.sync(&id, 0, vec![op]).await.ok();

    // Rosa is the server's administrator and her household's admin; Ada is
    // an admin too; Bea is another adult.
    for other in [&world.rosa, &world.ada, &world.bea] {
        let read = other.phone.sync(&id, 0, vec![]).await;
        assert_eq!(
            read.refused(),
            (404, "not_found".to_owned()),
            "{}",
            other.name
        );
        let mut phone = world.second_phone(other).await;
        let op = phone.set(now, &record, &value);
        assert_eq!(phone.sync(&id, 0, vec![op]).await.refused().0, 404);
        assert!(other.phone.vault_ids().await.is_empty());
        // Nor do they make themselves holders.
        let adding = vault.next(&world.grace, &[keeper(&world.grace), reader(other)]);
        assert_eq!(
            other
                .phone
                .post(&vault.path(), &adding.advance(2))
                .await
                .refused()
                .0,
            404
        );
        assert_eq!(
            other
                .phone
                .delete(&format!("{}/{id}", health_paths::VAULTS))
                .await
                .refused()
                .0,
            404
        );
    }
    // Nothing of that got in.
    let read = world
        .grace
        .phone
        .sync(&id, 0, vec![])
        .await
        .json::<SyncResponse>();
    assert_eq!(read.changes.len(), 1);
}

#[tokio::test]
async fn an_unknown_vault_and_one_that_is_not_yours_are_answered_alike() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let (theirs, unknown) = (vault.id.clone(), hex_id());
    let now = world.now();
    let rosa = &world.rosa;
    let record = hex_id();
    let value = sealed(&vault, &world.grace.phone, &record, "x");
    let mut phone = world.second_phone(&world.rosa).await;
    for id in [&theirs, &unknown] {
        let op = phone.set(now, &record, &value);
        let reply = rosa.phone.sync(id, 0, vec![op]).await;
        assert_eq!(reply.refused(), (404, "not_found".to_owned()));
    }
    let answers = |theirs: Reply, unknown: Reply| {
        assert_eq!(
            (theirs.status, theirs.text.clone()),
            (unknown.status, unknown.text.clone())
        );
        assert_eq!(theirs.status, 404);
    };
    let (a, b) = (
        rosa.phone.sync(&theirs, 0, vec![]).await,
        rosa.phone.sync(&unknown, 0, vec![]).await,
    );
    answers(a, b);
    let epochs = |id: &str| {
        format!(
            "{}/{id}{}",
            health_paths::VAULTS,
            health_paths::EPOCHS_SUFFIX
        )
    };
    let next = vault.next(&world.grace, &[keeper(&world.grace), reader(&world.rosa)]);
    let advance = next.advance(2);
    answers(
        rosa.phone.post(&epochs(&theirs), &advance).await,
        rosa.phone.post(&epochs(&unknown), &advance).await,
    );
    let path = |id: &str| format!("{}/{id}", health_paths::VAULTS);
    answers(
        rosa.phone.delete(&path(&theirs)).await,
        rosa.phone.delete(&path(&unknown)).await,
    );
    // Creating for somebody she does not manage, or who does not exist.
    let make_for = |subject: String| NewVaults {
        person_id: subject,
        known: 0,
        vaults: vec![fresh(&world.grace.id, &world.rosa, &[]).new_vault()],
    };
    answers(
        rosa.phone
            .post(health_paths::VAULTS, &make_for(world.grace.id.clone()))
            .await,
        rosa.phone
            .post(health_paths::VAULTS, &make_for(hex_id()))
            .await,
    );
}

#[tokio::test]
async fn a_reader_gets_403_on_write_and_reads() {
    let mut world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.bea]).await;
    let id = vault.id.clone();
    let record = hex_id();
    let now = world.now();
    let value = sealed(&vault, &world.grace.phone, &record, "x");
    let op = world.grace.phone.set(now, &record, &value);
    world.grace.phone.sync(&id, 0, vec![op]).await.ok();

    let mut bea = world.second_phone(&world.bea).await;
    let read: SyncResponse = bea.sync(&id, 0, vec![]).await.json();
    assert_eq!(read.changes.len(), 1);
    let seen = &bea.vaults().await[0];
    assert!(seen.grant.is_some() && seen.epochs == vault.epochs);
    let own = bea.set(now, &record, &sealed(&vault, &bea, &record, "y"));
    assert_eq!(
        bea.sync(&id, 0, vec![own]).await.refused(),
        (403, "forbidden".to_owned())
    );
    // A reader makes nobody a reader or a keeper, not even herself.
    let to_ada = vault.next(
        &world.bea,
        &[keeper(&world.bea), reader(&world.grace), reader(&world.ada)],
    );
    assert_eq!(
        bea.post(&vault.path(), &to_ada.advance(2)).await.refused(),
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        bea.delete(&format!("{}/{id}", health_paths::VAULTS))
            .await
            .refused()
            .0,
        404
    );
    assert_eq!(world.grace.phone.vaults().await[0].epochs.len(), 1);
}

#[tokio::test]
async fn a_guardian_writes_a_childs_vault_and_a_teens_not() {
    let mut world = World::start().await;
    let kim = world.managed_member("Kim").await;
    // Rosa makes Kim's vault and names Grace, an adult of the household, as
    // a keeper too. Ada, an admin, is not on the roster.
    let vault = kept(&kim.person_id, &world.rosa, &[&world.grace], &[]);
    make(&world.rosa, &kim.person_id, 0, vec![&vault])
        .await
        .ok();
    let id = vault.id.clone();
    assert!(world.ada.phone.vaults().await.is_empty());
    assert_eq!(world.ada.phone.sync(&id, 0, vec![]).await.refused().0, 404);

    let (record, now) = (hex_id(), world.now());
    let op = world.grace.phone.set(
        now,
        &record,
        &sealed(&vault, &world.grace.phone, &record, "dose"),
    );
    world.grace.phone.sync(&id, 0, vec![op]).await.ok();
    let mut rosa = world.second_phone(&world.rosa).await;
    let op = rosa.set(now, &record, &sealed(&vault, &rosa, &record, "dose"));
    assert_eq!(
        rosa.sync(&id, 0, vec![op])
            .await
            .json::<SyncResponse>()
            .changes
            .len(),
        2
    );
    // A teen does not reach it, and makes no vault for the child.
    assert_eq!(world.tom.phone.sync(&id, 0, vec![]).await.refused().0, 404);
    assert!(world.tom.phone.vaults().await.is_empty());
    assert_eq!(
        make(
            &world.tom,
            &kim.person_id,
            1,
            vec![&fresh(&kim.person_id, &world.tom, &[&world.rosa])]
        )
        .await
        .refused()
        .0,
        404
    );

    // A teen's own vault: the grown-ups read what is shared, never write.
    world.tom.make_keys().await;
    let teen = own_vault(&world.tom, 0, &[&world.grace]).await;
    let tid = teen.id.clone();
    assert_eq!(
        world.rosa.phone.sync(&tid, 0, vec![]).await.refused().0,
        404
    );
    assert!(world.rosa.phone.vaults().await.iter().all(|v| v.id != tid));
    world.grace.phone.sync(&tid, 0, vec![]).await.ok();
    let mut grace = world.second_phone(&world.grace).await;
    let op = grace.set(now, &record, &sealed(&teen, &grace, &record, "x"));
    assert_eq!(
        grace.sync(&tid, 0, vec![op]).await.refused(),
        (403, "forbidden".to_owned())
    );
    let mut tom = world.second_phone(&world.tom).await;
    let op = tom.set(now, &record, &sealed(&teen, &tom, &record, "x"));
    tom.sync(&tid, 0, vec![op]).await.ok();
}

// --- what arrives ------------------------------------------------------------

#[tokio::test]
async fn plaintext_a_wrong_slot_a_bad_length_or_a_future_epoch_gives_400() {
    let mut world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = vault.id.clone();
    let (record, now) = (hex_id(), world.now());
    let phone = &mut world.grace.phone;
    let slot = phone.slot();
    let good = entry(&id, &vault.key, &record, &slot, 1, b"x");
    let bytes = URL_SAFE_NO_PAD.decode(&good).unwrap();
    let mut wrong_version = bytes.clone();
    wrong_version[0] = 2;
    let cases: Vec<(&str, String, Value)> = vec![
        ("plaintext", record.clone(), json!("a bit of plain text")),
        (
            "json",
            record.clone(),
            json!({"kind": "weight", "grams": 80000}),
        ),
        ("null", record.clone(), Value::Null),
        (
            "a bad length",
            record.clone(),
            json!(b64(&bytes[..bytes.len() - 1])),
        ),
        ("a bad version", record.clone(), json!(b64(&wrong_version))),
        (
            "a future epoch",
            record.clone(),
            json!(entry(&id, &vault.key, &record, &slot, 2, b"x")),
        ),
        (
            "epoch zero",
            record.clone(),
            json!(entry(&id, &vault.key, &record, &slot, 0, b"x")),
        ),
        ("a record that is no id", "weight".to_owned(), json!(good)),
        (
            "a capital in the record",
            record.to_uppercase(),
            json!(good),
        ),
    ];
    for (what, record, value) in cases {
        let op = phone.set_field(now, &record, &slot, value);
        assert_eq!(
            phone.sync(&id, 0, vec![op]).await.refused(),
            (400, "not_sealed".to_owned()),
            "{what}"
        );
    }
    // Somebody else's slot, or none.
    for field in ["00000000000000ff", "x", "00000000000000001"] {
        let op = phone.set_field(now, &record, field, json!(good));
        assert_eq!(
            phone.sync(&id, 0, vec![op]).await.refused().0,
            400,
            "{field}"
        );
    }
    // One bad operation takes the good ones of its request with it.
    let fine = phone.set(now, &record, &good);
    let bad = phone.set_field(now, &hex_id(), &slot, json!("plain"));
    assert_eq!(phone.sync(&id, 0, vec![fine, bad]).await.refused().0, 400);
    assert!(
        phone
            .sync(&id, 0, vec![])
            .await
            .json::<SyncResponse>()
            .changes
            .is_empty()
    );
}

#[tokio::test]
async fn superseded_slots_vanish_a_deletion_removes_older_ones_and_a_new_device_reaches_the_same_state()
 {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = vault.id.clone();
    let mut one = world.second_phone(&world.grace).await;
    let mut two = world.second_phone(&world.grace).await;
    let (a, b) = (hex_id(), hex_id());
    let now = world.now();

    // Each save replaces the device's own slot.
    let mut seen = Vec::new();
    let mut cursor = 0;
    for text in ["v1", "v2", "v3"] {
        let op = one.set(now, &a, &sealed(&vault, &one, &a, text));
        let reply: SyncResponse = one.sync(&id, cursor, vec![op]).await.json();
        cursor = reply.cursor;
        seen.extend(reply.changes);
    }
    let fresh_phone = world.second_phone(&world.grace).await;
    let all: SyncResponse = fresh_phone.sync(&id, 0, vec![]).await.json();
    assert_eq!(
        all.changes.len(),
        1,
        "only the newest slot of the device is kept"
    );
    assert_eq!(state_of(&all.changes), state_of(&seen[2..]));

    // A second device writes its own slot of the same record, and another record.
    let op = two.set(now, &a, &sealed(&vault, &two, &a, "other"));
    let other = two.set(now, &b, &sealed(&vault, &two, &b, "b"));
    two.sync(&id, 0, vec![op, other]).await.ok();
    let both = fresh_phone
        .sync(&id, 0, vec![])
        .await
        .json::<SyncResponse>();
    assert_eq!(both.changes.len(), 3);

    // A deletion takes every older slot of the record, and only that record.
    let gone = one.delete_record(now, &a);
    let after: SyncResponse = one.sync(&id, cursor, vec![gone]).await.json();
    seen.extend(after.changes);
    let fresh_view = fresh_phone
        .sync(&id, 0, vec![])
        .await
        .json::<SyncResponse>();
    assert_eq!(
        fresh_view.changes.len(),
        2,
        "the record b and the deletion of a"
    );
    assert!(state_of(&fresh_view.changes)[&a].is_gone());

    // An edit after the deletion brings the record back; a late one from before does not.
    let late = Op {
        record: a.clone(),
        stamp: lafamilia_sync::Stamp {
            millis: 1,
            counter: 0,
            device: two.device,
        },
        change: Change::Set {
            field: two.slot(),
            value: json!(sealed(&vault, &two, &a, "late")),
        },
    };
    two.sync(&id, 0, vec![late]).await.ok();
    assert_eq!(
        fresh_phone
            .sync(&id, 0, vec![])
            .await
            .json::<SyncResponse>()
            .changes
            .len(),
        2
    );
    let back = two.set(now + 10, &a, &sealed(&vault, &two, &a, "again"));
    two.sync(&id, 0, vec![back]).await.ok();
    let newest = world.second_phone(&world.grace).await;
    let end: SyncResponse = newest.sync(&id, 0, vec![]).await.json();
    let state = state_of(&end.changes);
    assert!(!state[&a].is_gone() && state[&a].get(&two.slot()).is_some());
    assert!(!state[&b].is_gone());
    // The device that was there all along ends in the same state.
    let rest: SyncResponse = one.sync(&id, cursor, vec![]).await.json();
    seen.extend(rest.changes);
    assert_eq!(live_of(&seen), live_of(&end.changes));
}

#[tokio::test]
async fn resending_changes_nothing() {
    let mut world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = vault.id.clone();
    let (record, now) = (hex_id(), world.now());
    let phone = &mut world.grace.phone;
    let first = phone.set(now, &record, &sealed(&vault, phone, &record, "one"));
    let newer = phone.set(now, &record, &sealed(&vault, phone, &record, "two"));
    let reply: SyncResponse = phone.sync(&id, 0, vec![newer.clone()]).await.json();
    assert_eq!(reply.changes.len(), 1);
    let again: SyncResponse = phone
        .sync(&id, reply.cursor, vec![newer.clone()])
        .await
        .json();
    assert!(again.changes.is_empty());
    assert_eq!(again.cursor, reply.cursor);
    // An older write that arrives late is taken and not kept.
    let old: SyncResponse = phone.sync(&id, reply.cursor, vec![first]).await.json();
    assert!(old.changes.is_empty());
    let all: SyncResponse = phone.sync(&id, 0, vec![newer.clone()]).await.json();
    assert_eq!((all.changes, all.cursor), (vec![newer], reply.cursor));
}

#[tokio::test]
async fn a_full_vault_gives_507_and_deleting_still_works() {
    let mut world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = vault.id.clone();
    let now = world.now();
    // The biggest entry class, as the phones seal it, about 44 KB as text.
    let big = entry(
        &id,
        &vault.key,
        &hex_id(),
        &world.grace.phone.slot(),
        1,
        &vec![b'x'; 30_000],
    );
    let phone = &mut world.grace.phone;
    let (mut cursor, mut records, mut refused) = (0, Vec::new(), None);
    for _ in 0..60 {
        let batch: Vec<(String, Op)> = (0..40)
            .map(|_| {
                let record = hex_id();
                let op = phone.set(now, &record, &big);
                (record, op)
            })
            .collect();
        let reply = phone
            .sync(
                &id,
                cursor,
                batch.iter().map(|(_, op)| op.clone()).collect(),
            )
            .await;
        if reply.status == 200 {
            // Only the cursor matters here; the answer is a whole page.
            cursor = reply.json::<SyncResponse>().cursor;
            records.extend(batch.into_iter().map(|(record, _)| record));
        } else {
            refused = Some((reply.refused(), batch));
            break;
        }
    }
    let ((status, code), batch) = refused.expect("the vault fills up");
    assert_eq!((status, code.as_str()), (507, "vault_full"));
    // The batch was taken back as a whole: the same one is refused again.
    let ops: Vec<Op> = batch.iter().map(|(_, op)| op.clone()).collect();
    assert_eq!(phone.sync(&id, cursor, ops).await.refused().0, 507);
    // Deleting is what makes room, and works.
    let gone = phone.delete_record(now, &records[0]);
    let reply: SyncResponse = phone.sync(&id, cursor, vec![gone.clone()]).await.json();
    assert_eq!(reply.changes, vec![gone]);
    // Reading works throughout.
    phone.sync(&id, cursor, vec![]).await.ok();
}

// --- rosters and epochs -------------------------------------------------------

/// A person of another household, with keys.
async fn stranger_with_keys(world: &World) -> Person {
    let other: Household = world
        .rosa
        .phone
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Other".to_owned(),
            },
        )
        .await
        .json();
    let invitation: lafamilia_api::Invitation = world
        .rosa
        .phone
        .post(
            &format!(
                "{}/{}{}",
                family_paths::HOUSEHOLDS,
                other.id,
                family_paths::INVITATIONS_SUFFIX
            ),
            &NewInvitation { role: Role::Adult },
        )
        .await
        .json();
    let zed = world.person("zed", "Zed").await;
    zed.phone
        .post(
            family_paths::ACCEPT_INVITATION,
            &lafamilia_api::AcceptInvitation {
                code: invitation.code,
            },
        )
        .await
        .ok();
    zed.make_keys().await;
    zed
}

#[tokio::test]
async fn each_check_of_an_advance_has_its_own_code() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[]).await;
    let grace = &world.grace;
    let (ada, tom) = (&world.ada, &world.tom);
    let seats = [keeper(grace), reader(ada)];
    let path = vault.path();
    let post = |body: AdvanceVault| {
        let path = path.clone();
        async move { grace.phone.post(&path, &body).await }
    };
    let good = vault.next(grace, &seats);
    let refused = |reply: Reply, status: u16, code: &str| {
        assert_eq!(reply.refused(), (status, code.to_owned()));
    };

    // The vault is at epoch 1: the next one is 2.
    let stale = AdvanceVault {
        epoch: 3,
        ..good.advance(2)
    };
    refused(post(stale).await, 409, "epoch");

    // A chain that does not verify: signed by a reader, for another vault,
    // or with a roster that is not the one signed.
    let mut by_reader = vault.clone();
    let roster = by_reader.roster(ada, &[keeper(ada), keeper(grace)], &good.key);
    by_reader.push(
        ada,
        &roster,
        good.key.clone(),
        &[keeper(ada), keeper(grace)],
    );
    refused(post(by_reader.advance(2)).await, 400, "invalid_roster");
    let mut elsewhere = vault.clone();
    let mut roster = elsewhere.roster(grace, &seats, &good.key);
    roster.vault = hex_id();
    elsewhere.push(grace, &roster, good.key.clone(), &seats);
    refused(post(elsewhere.advance(2)).await, 400, "invalid_roster");
    let mut swapped = good.advance(2);
    swapped.epochs[0].roster = swapped.epochs[0]
        .roster
        .replace("\"given\":true", "\"given\":false");
    refused(post(swapped).await, 400, "invalid_roster");
    let mut nothing = good.advance(2);
    nothing.epochs.clear();
    refused(post(nothing).await, 400, "invalid_roster");
    // The caller must still keep the vault in the newest roster. Ada is not
    // a keeper the roles allow, so the roster that makes her one is not the
    // reason; the one after it, which leaves Grace out, is.
    let step = vault.next(grace, &[keeper(grace), keeper(ada)]);
    let last = step.next(ada, &[keeper(ada), reader(grace)]);
    refused(post(last.advance(2)).await, 400, "invalid_roster");

    // The box of the previous key.
    let mut no_box = good.advance(2);
    no_box.epochs[0].previous = None;
    refused(post(no_box).await, 400, "invalid_vault");
    let mut short_box = good.advance(2);
    short_box.epochs[0].previous = Some(b64(&[1u8; 72]));
    refused(post(short_box).await, 400, "invalid_vault");

    // Somebody the roles do not let keep this person's vaults.
    let ada_keeps = vault.next(grace, &[keeper(grace), keeper(ada)]);
    refused(post(ada_keeps.advance(2)).await, 400, "invalid_keeper");

    // Grants are exactly those of the given members, in their format.
    let mut missing = good.advance(2);
    missing.grants.pop();
    refused(post(missing).await, 400, "invalid_grant");
    let mut extra = good.advance(2);
    extra.grants.push(NewGrant {
        person_id: world.bea.id.clone(),
        sealed: good.grants[0].sealed.clone(),
    });
    refused(post(extra).await, 400, "invalid_grant");
    let mut twice = good.advance(2);
    twice.grants[1] = twice.grants[0].clone();
    refused(post(twice).await, 400, "invalid_grant");
    let mut short = good.advance(2);
    short.grants[1].sealed = b64(&[1u8; 81]);
    refused(post(short).await, 400, "invalid_grant");

    // Recipients live in the person's household and have the roster's key.
    let zed = stranger_with_keys(&world).await;
    let to_zed = vault.next(grace, &[keeper(grace), reader(&zed)]);
    refused(post(to_zed.advance(2)).await, 400, "invalid_recipient");
    let mut changed = vault.clone();
    let other = Identity::generate().unwrap();
    let mut roster = changed.roster(grace, &seats, &good.key);
    roster.members[1].key = other.public().to_text();
    changed.push(grace, &roster, good.key.clone(), &seats);
    refused(post(changed.advance(2)).await, 409, "key_changed");
    // Somebody who made no keys has none to be named.
    let to_tom = vault.next(grace, &[keeper(grace), reader(tom)]);
    refused(post(to_tom.advance(2)).await, 409, "key_changed");

    // Nothing of that got in.
    assert_eq!(grace.phone.vaults().await[0].epochs, vault.epochs);

    // At most 500 epochs.
    let mut long = vault.clone();
    for _ in 0..500 {
        long = long.next(grace, &[keeper(grace)]);
    }
    refused(post(long.advance(2)).await, 400, "too_many_epochs");

    // Not a keeper: a reader gets 403, a stranger 404.
    let by_ada = vault.next(grace, &seats);
    assert_eq!(
        world
            .ada
            .phone
            .post(&vault.path(), &by_ada.advance(2))
            .await
            .refused()
            .0,
        404
    );
    assert_eq!(post(good.advance(2)).await.status, 204);
    assert_eq!(
        world
            .ada
            .phone
            .post(&good.path(), &good.next(grace, &seats).advance(3))
            .await
            .refused()
            .0,
        403
    );
    let held = grace.phone.vaults().await;
    assert_eq!(held[0].epochs, good.epochs);
    assert_eq!(
        world.ada.phone.vaults().await[0].grant,
        Some(good.grants[1].sealed.clone())
    );
}

#[tokio::test]
async fn two_epochs_in_one_request_and_a_keeper_added_at_the_first_signs_the_second() {
    let world = World::start().await;
    let kim = world.managed_member("Kim").await;
    let (rosa, grace, ada) = (&world.rosa, &world.grace, &world.ada);
    let vault = fresh(&kim.person_id, rosa, &[]);
    make(rosa, &kim.person_id, 0, vec![&vault]).await.ok();
    let second = vault.next(rosa, &[keeper(rosa), keeper(grace)]);
    let third = second.next(grace, &[keeper(grace), keeper(rosa), reader(ada)]);
    assert_eq!(
        rosa.phone
            .post(&vault.path(), &third.advance(2))
            .await
            .status,
        204
    );
    let seen = &ada.phone.vaults().await[0];
    assert_eq!(seen.epochs, third.epochs);
    assert_eq!(seen.grant, Some(third.grants[2].sealed.clone()));
    // Grace now keeps it: she writes and advances.
    let (record, now) = (hex_id(), world.now());
    let mut phone = world.second_phone(grace).await;
    let op = phone.set(
        now,
        &record,
        &entry(&vault.id, &third.key, &record, &phone.slot(), 3, b"x"),
    );
    phone.sync(&vault.id, 0, vec![op]).await.ok();
    let fourth = third.next(grace, &[keeper(grace), keeper(rosa)]);
    assert_eq!(
        grace
            .phone
            .post(&vault.path(), &fourth.advance(4))
            .await
            .status,
        204
    );
    assert!(ada.phone.vaults().await.is_empty());
}

#[tokio::test]
async fn an_advance_is_atomic_a_stale_epoch_gives_409_and_the_removed_person_gets_404() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.bea, &world.ada]).await;
    let id = vault.id.clone();
    let grace = &world.grace;
    let seats = [keeper(grace), reader(&world.ada)];

    // A grant that cannot be taken: nothing changes, Bea still reads.
    let mut broken = vault.clone();
    let key = VaultKey::generate().unwrap();
    let mut roster = broken.roster(grace, &seats, &key);
    roster.members[1].key = Identity::generate().unwrap().public().to_text();
    broken.push(grace, &roster, key, &seats);
    assert_eq!(
        grace
            .phone
            .post(&vault.path(), &broken.advance(2))
            .await
            .refused(),
        (409, "key_changed".to_owned())
    );
    let unchanged = &grace.phone.vaults().await[0];
    assert_eq!(unchanged.epochs, vault.epochs);
    world.bea.phone.sync(&id, 0, vec![]).await.ok();
    // The epoch is the next one.
    let next = vault.next(grace, &seats);
    let skipping = AdvanceVault {
        epoch: 3,
        ..next.advance(2)
    };
    assert_eq!(
        grace.phone.post(&vault.path(), &skipping).await.refused(),
        (409, "epoch".to_owned())
    );
    // A reader does not advance.
    let by_ada = vault.next(&world.ada, &[keeper(&world.ada)]);
    assert_eq!(
        world
            .ada
            .phone
            .post(&vault.path(), &by_ada.advance(2))
            .await
            .refused()
            .0,
        403
    );

    // Bea is left out.
    assert_eq!(
        grace
            .phone
            .post(&vault.path(), &next.advance(2))
            .await
            .status,
        204
    );
    let rotated = &grace.phone.vaults().await[0];
    assert_eq!(rotated.epochs.len(), 2);
    assert!(rotated.epochs[1].previous.is_some());
    // A second advance from the same epoch is stale.
    assert_eq!(
        grace
            .phone
            .post(&vault.path(), &next.advance(2))
            .await
            .refused(),
        (409, "epoch".to_owned())
    );
    // Bea has no way in: not to read, not to write, not to see.
    let mut bea = world.second_phone(&world.bea).await;
    let (record, now) = (hex_id(), world.now());
    let op = bea.set(
        now,
        &record,
        &entry(&id, &next.key, &record, &bea.slot(), 2, b"x"),
    );
    assert_eq!(bea.sync(&id, 0, vec![]).await.refused().0, 404);
    assert_eq!(bea.sync(&id, 0, vec![op]).await.refused().0, 404);
    assert!(bea.vaults().await.is_empty() && world.bea.phone.vault_ids().await.is_empty());
    // Ada reads the new epoch's grant, and old entries are still taken.
    assert_eq!(world.ada.phone.vaults().await[0].epochs.len(), 2);
    let mut ada = world.second_phone(&world.ada).await;
    let sent_before = ada.set(
        now,
        &record,
        &entry(&id, &vault.key, &record, &ada.slot(), 1, b"x"),
    );
    assert_eq!(ada.sync(&id, 0, vec![sent_before]).await.refused().0, 403);
    let mut grace_phone = world.second_phone(&world.grace).await;
    let offline = grace_phone.set(
        now,
        &record,
        &entry(&id, &vault.key, &record, &grace_phone.slot(), 1, b"x"),
    );
    grace_phone.sync(&id, 0, vec![offline]).await.ok();
    let future = grace_phone.set(
        now,
        &record,
        &entry(&id, &next.key, &record, &grace_phone.slot(), 3, b"x"),
    );
    assert_eq!(
        grace_phone.sync(&id, 0, vec![future]).await.refused().0,
        400
    );
}

#[tokio::test]
async fn making_vaults_checks_what_the_caller_knows() {
    let world = World::start().await;
    let (grace, bea) = (&world.grace, &world.bea);
    let one = fresh(&grace.id, grace, &[grace]);
    let two = fresh(&grace.id, grace, &[grace, bea]);
    // A batch is all or nothing.
    let mut broken = fresh(&grace.id, grace, &[grace]);
    broken.grants[0].sealed = b64(&[1u8; 10]);
    assert_eq!(
        make(grace, &grace.id, 0, vec![&one, &broken])
            .await
            .refused()
            .0,
        400
    );
    assert!(grace.phone.vaults().await.is_empty());
    let mut capital = fresh(&grace.id, grace, &[grace]);
    capital.id = capital.id.to_uppercase();
    assert_eq!(
        make(grace, &grace.id, 0, vec![&capital]).await.refused(),
        (400, "invalid_vault".to_owned())
    );
    let mut empty = fresh(&grace.id, grace, &[grace]);
    empty.grants.clear();
    assert_eq!(
        make(grace, &grace.id, 0, vec![&empty]).await.refused().0,
        400
    );
    assert_eq!(make(grace, &grace.id, 0, vec![]).await.refused().0, 400);

    // `known` says what the caller believes the person has.
    assert_eq!(
        make(grace, &grace.id, 1, vec![&one]).await.refused(),
        (409, "vaults_exist".to_owned())
    );
    let made = make(grace, &grace.id, 0, vec![&one, &two]).await;
    assert_eq!((made.status, made.text.as_str()), (201, ""));
    assert_eq!(grace.phone.vaults().await.len(), 2);
    assert_eq!(
        make(
            grace,
            &grace.id,
            0,
            vec![&fresh(&grace.id, grace, &[grace])]
        )
        .await
        .refused(),
        (409, "vaults_exist".to_owned())
    );
    // The same id twice.
    assert_eq!(
        make(grace, &grace.id, 2, vec![&one]).await.refused(),
        (409, "vaults_exist".to_owned())
    );
    // At most twelve: with two, eleven more are refused.
    let many: Vec<Fresh> = (0..11).map(|_| fresh(&grace.id, grace, &[grace])).collect();
    assert_eq!(
        make(grace, &grace.id, 2, many.iter().collect())
            .await
            .refused(),
        (400, "too_many_vaults".to_owned())
    );
    // Others hold what is shared with them, and not the rest.
    assert_eq!(bea.phone.vault_ids().await, std::slice::from_ref(&two.id));
    // Not for somebody else, and not without keys of one's own.
    assert_eq!(
        make(bea, &grace.id, 2, vec![&fresh(&grace.id, bea, &[bea])])
            .await
            .refused()
            .0,
        404
    );
    let tom = &world.tom;
    assert_eq!(
        make(tom, &tom.id, 0, vec![&fresh(&tom.id, tom, &[grace])])
            .await
            .refused(),
        (409, "no_keys".to_owned())
    );
    // Ten more bring the person to twelve, which is allowed.
    let ten: Vec<Fresh> = (0..10).map(|_| fresh(&grace.id, grace, &[grace])).collect();
    let made = make(grace, &grace.id, 2, ten.iter().collect()).await;
    assert_eq!((made.status, made.text.as_str()), (201, ""));
    assert_eq!(grace.phone.vaults().await.len(), 12);
}

#[tokio::test]
async fn a_childs_vaults_are_made_by_a_guardian_and_by_nobody_else_once_they_exist() {
    let world = World::start().await;
    let kim = world.managed_member("Kim").await;
    let (rosa, ada, tom) = (&world.rosa, &world.ada, &world.tom);
    let zed = stranger_with_keys(&world).await;
    // The first vaults: a teen and somebody outside the household are not
    // guardians, and the first roster is the maker's own.
    for who in [tom, &zed] {
        let theirs = fresh(&kim.person_id, who, &[rosa]);
        assert_eq!(
            make(who, &kim.person_id, 0, vec![&theirs])
                .await
                .refused()
                .0,
            404
        );
    }
    let by_ada = fresh(&kim.person_id, rosa, &[]);
    assert_eq!(
        make(ada, &kim.person_id, 0, vec![&by_ada]).await.refused(),
        (400, "invalid_roster".to_owned())
    );
    let mine = fresh(&kim.person_id, rosa, &[]);
    make(rosa, &kim.person_id, 0, vec![&mine]).await.ok();

    // Ada is an admin and could have been a guardian, but Kim has vaults
    // that Ada does not keep: she is told they exist. Zed and Tom learn
    // nothing.
    let theirs = fresh(&kim.person_id, ada, &[]);
    for known in [0, 1] {
        assert_eq!(
            make(ada, &kim.person_id, known, vec![&theirs])
                .await
                .refused(),
            (409, "vaults_exist".to_owned())
        );
    }
    for who in [tom, &zed] {
        let theirs = fresh(&kim.person_id, who, &[]);
        assert_eq!(
            make(who, &kim.person_id, 1, vec![&theirs])
                .await
                .refused()
                .0,
            404
        );
    }
    // A keeper makes more, if she knows how many there are.
    let more = fresh(&kim.person_id, rosa, &[]);
    assert_eq!(
        make(rosa, &kim.person_id, 0, vec![&more]).await.refused(),
        (409, "vaults_exist".to_owned())
    );
    make(rosa, &kim.person_id, 1, vec![&more]).await.ok();
    assert_eq!(rosa.phone.vaults().await.len(), 2);
}

#[tokio::test]
async fn starting_over_keeps_what_another_keeper_keeps_and_deletes_the_rest() {
    let world = World::start().await;
    let kim = world.managed_member("Kim").await;
    let (grace, bea, rosa) = (&world.grace, &world.bea, &world.rosa);
    let g1 = own_vault(grace, 0, &[bea]).await;
    let g2 = own_vault(grace, 1, &[]).await;
    let b1 = own_vault(bea, 0, &[grace]).await;
    let b2 = own_vault(bea, 1, &[]).await;
    // Kim's first vault is kept by Rosa and Grace; her second by Grace
    // alone, and only Rosa reads it.
    let k1 = kept(&kim.person_id, rosa, &[grace], &[]);
    make(rosa, &kim.person_id, 0, vec![&k1]).await.ok();
    let k2 = kept(&kim.person_id, grace, &[], &[rosa]);
    make(grace, &kim.person_id, 1, vec![&k2]).await.ok();
    let ids = |list: Vec<String>| {
        let mut list = list;
        list.sort();
        list
    };
    let sorted = |fs: &[&Fresh]| ids(fs.iter().map(|f| f.id.clone()).collect());
    assert_eq!(
        ids(grace.phone.vault_ids().await),
        sorted(&[&g1, &g2, &b1, &k1, &k2])
    );

    // Without naming the current key, nothing happens.
    let new = Identity::generate().unwrap();
    assert_eq!(
        grace.keys_for(&new, None).await.refused(),
        (409, "keys_exist".to_owned())
    );
    assert_eq!(grace.phone.vault_ids().await.len(), 5);

    let replaced = grace.keys_for(&new, Some(grace.public())).await;
    assert_eq!(replaced.status, 200);
    let keys: Keys = grace.phone.get(health_paths::KEYS).await.json();
    assert_eq!(keys.mine.unwrap().public_key, new.public().to_text());
    assert!(
        bea.phone
            .get(health_paths::KEYS)
            .await
            .json::<Keys>()
            .members
            .iter()
            .any(|m| m.public_key == new.public().to_text())
    );

    // Grace's own vaults are gone, and so is Kim's second, which only a
    // reader still held. Kim's first, which Rosa keeps, stays; Bea's own
    // vault stays, without Grace among its holders.
    assert!(grace.phone.vaults().await.is_empty());
    assert_eq!(ids(bea.phone.vault_ids().await), sorted(&[&b1, &b2]));
    assert_eq!(ids(rosa.phone.vault_ids().await), sorted(&[&k1]));
    assert_eq!(grace.phone.sync(&g1.id, 0, vec![]).await.refused().0, 404);
    assert_eq!(bea.phone.sync(&g1.id, 0, vec![]).await.refused().0, 404);
    // Their rows are really gone, not only hidden.
    let rows: i64 = world
        .server
        .state
        .db
        .call({
            let ids = [g1.id.clone(), g2.id.clone(), k2.id.clone()];
            move |conn| {
                let mut total = 0;
                for id in &ids {
                    for table in ["vaults", "vault_epochs", "vault_holders"] {
                        let column = if table == "vaults" { "id" } else { "vault_id" };
                        total += conn.query_row(
                            &format!("SELECT count(*) FROM {table} WHERE {column} = ?1"),
                            [id],
                            |r| r.get::<_, i64>(0),
                        )?;
                    }
                }
                Ok(total)
            }
        })
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let held: i64 = world
        .server
        .state
        .db
        .call({
            let id = b1.id.clone();
            move |conn| {
                conn.query_row(
                    "SELECT count(*) FROM vault_holders WHERE vault_id = ?1",
                    [id],
                    |r| r.get(0),
                )
            }
        })
        .await
        .unwrap();
    assert_eq!(held, 1);
}

#[tokio::test]
async fn a_keeper_deletes_a_vault_with_everything_in_it() {
    let mut world = World::start().await;
    let kim = world.managed_member("Kim").await;
    let vault = own_vault(&world.grace, 0, &[&world.bea]).await;
    let id = vault.id.clone();
    let (record, now) = (hex_id(), world.now());
    let op = world.grace.phone.set(
        now,
        &record,
        &sealed(&vault, &world.grace.phone, &record, "x"),
    );
    world.grace.phone.sync(&id, 0, vec![op]).await.ok();
    let path = format!("{}/{id}", health_paths::VAULTS);
    // A reader does not delete; she sees it exists.
    assert_eq!(world.bea.phone.delete(&path).await.refused().0, 404);
    assert_eq!(world.grace.phone.delete(&path).await.status, 204);
    assert_eq!(world.grace.phone.delete(&path).await.refused().0, 404);
    assert_eq!(world.bea.phone.sync(&id, 0, vec![]).await.refused().0, 404);
    assert!(world.bea.phone.vaults().await.is_empty());
    // A guardian on the roster deletes a child's vault; an admin who is not
    // on it cannot.
    let childs = fresh(&kim.person_id, &world.rosa, &[]);
    make(&world.rosa, &kim.person_id, 0, vec![&childs])
        .await
        .ok();
    let path = format!("{}/{}", health_paths::VAULTS, childs.id);
    assert_eq!(world.ada.phone.delete(&path).await.refused().0, 404);
    assert_eq!(world.rosa.phone.delete(&path).await.status, 204);
    assert!(world.rosa.phone.vaults().await.is_empty());
    let left: i64 = world
        .server
        .state
        .db
        .call(|conn| {
            conn.query_row(
                "SELECT (SELECT count(*) FROM vault_ops) + (SELECT count(*) FROM vault_epochs)
                      + (SELECT count(*) FROM vault_holders)",
                [],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(left, 0);
}

// --- roles, and who keeps a vault ----------------------------------------------

fn member_path(household: &str, person: &str) -> String {
    format!("{}/{household}/members/{person}", family_paths::HOUSEHOLDS)
}

async fn leave(household: &str, who: &Person, by: &Person) -> Reply {
    by.phone.delete(&member_path(household, &who.id)).await
}

#[tokio::test]
async fn a_change_of_role_takes_nothing_away_and_gives_nothing() {
    let world = World::start().await;
    // Bea's vault is read by Ada, an admin; Grace keeps her own and Ada reads.
    let bea = own_vault(&world.bea, 0, &[&world.ada]).await;
    let grace = own_vault(&world.grace, 0, &[&world.ada]).await;
    let (record, now) = (hex_id(), world.now());

    // Grace becomes a child of her household: she still keeps her vault.
    world
        .rosa
        .phone
        .post(
            &member_path(&world.household.id, &world.grace.id),
            &ChangeRole { role: Role::Child },
        )
        .await
        .ok();
    // Bea joins another household as a child, where Ada is an admin.
    let other: Household = world
        .rosa
        .phone
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Other".to_owned(),
            },
        )
        .await
        .json();
    let join = |role: Role| {
        let (rosa, other) = (&world.rosa, &other);
        async move {
            rosa.phone
                .post(
                    &format!(
                        "{}/{}{}",
                        family_paths::HOUSEHOLDS,
                        other.id,
                        family_paths::INVITATIONS_SUFFIX
                    ),
                    &NewInvitation { role },
                )
                .await
                .json::<lafamilia_api::Invitation>()
                .code
        }
    };
    for (person, role) in [(&world.bea, Role::Child), (&world.ada, Role::Admin)] {
        let code = join(role).await;
        person
            .phone
            .post(
                family_paths::ACCEPT_INVITATION,
                &lafamilia_api::AcceptInvitation { code },
            )
            .await
            .ok();
    }

    for (vault, owner) in [(&grace, &world.grace), (&bea, &world.bea)] {
        let mut phone = world.second_phone(owner).await;
        let op = phone.set(now, &record, &sealed(vault, &phone, &record, "x"));
        phone.sync(&vault.id, 0, vec![op]).await.ok();
        // Ada reads, writes nothing, and cannot delete what she reads.
        let mut ada = world.second_phone(&world.ada).await;
        assert_eq!(
            ada.sync(&vault.id, 0, vec![])
                .await
                .json::<SyncResponse>()
                .changes
                .len(),
            1
        );
        let op = ada.set(now, &record, &sealed(vault, &ada, &record, "y"));
        assert_eq!(
            ada.sync(&vault.id, 0, vec![op]).await.refused(),
            (403, "forbidden".to_owned())
        );
        assert_eq!(
            world
                .ada
                .phone
                .delete(&format!("{}/{}", health_paths::VAULTS, vault.id))
                .await
                .refused()
                .0,
            404
        );
    }
    // The owners keep them.
    let next = bea.next(&world.bea, &[keeper(&world.bea)]);
    assert_eq!(
        world
            .bea
            .phone
            .post(&bea.path(), &next.advance(2))
            .await
            .status,
        204
    );
    assert_eq!(
        world
            .grace
            .phone
            .delete(&format!("{}/{}", health_paths::VAULTS, grace.id))
            .await
            .status,
        204
    );
}

#[tokio::test]
async fn a_member_who_would_leave_a_vault_without_a_keeper_behind_stays() {
    let world = World::start().await;
    let (rosa, grace, bea) = (&world.rosa, &world.grace, &world.bea);
    let hid = &world.household.id;

    // A managed child: Kim's vault is kept by two guardians who share her
    // household, and she is no one who can keep it.
    let kim = world.managed_member("Kim").await;
    let kims = kept(&kim.person_id, rosa, &[grace], &[]);
    make(rosa, &kim.person_id, 0, vec![&kims]).await.ok();
    let kim_path = member_path(hid, &kim.person_id);
    assert_eq!(
        rosa.phone.delete(&kim_path).await.refused(),
        (409, "vaults_left_behind".to_owned())
    );
    assert_eq!(rosa.phone.vaults().await.len(), 1);

    // The last guardian: Bea alone keeps a vault of Max, who is in the
    // household; if Bea leaves, nobody reaches it.
    let max = world.managed_member("Max").await;
    let maxs = fresh(&max.person_id, bea, &[]);
    make(bea, &max.person_id, 0, vec![&maxs]).await.ok();
    assert_eq!(
        leave(hid, bea, bea).await.refused(),
        (409, "vaults_left_behind".to_owned())
    );
    assert_eq!(
        leave(hid, bea, rosa).await.refused(),
        (409, "vaults_left_behind".to_owned())
    );
    assert_eq!(bea.phone.vault_ids().await, std::slice::from_ref(&maxs.id));

    // A child with a phone of their own: they read, the guardians keep.
    let kid = world.joined("kid", "Kid", Role::Child).await;
    kid.make_keys().await;
    let kids = kept(&kid.id, rosa, &[], &[&kid]);
    make(rosa, &kid.id, 0, vec![&kids]).await.ok();
    assert_eq!(
        leave(hid, &kid, &kid).await.refused(),
        (409, "vaults_left_behind".to_owned())
    );
    assert_eq!(
        leave(hid, &kid, rosa).await.refused(),
        (409, "vaults_left_behind".to_owned())
    );

    // Erasing the vaults first lets each of them go.
    for (vault, keeper_) in [(&kims, rosa), (&maxs, bea), (&kids, rosa)] {
        let path = format!("{}/{}", health_paths::VAULTS, vault.id);
        assert_eq!(keeper_.phone.delete(&path).await.status, 204);
    }
    assert_eq!(rosa.phone.delete(&kim_path).await.status, 204);
    assert_eq!(leave(hid, &kid, &kid).await.status, 204);
    assert_eq!(leave(hid, bea, bea).await.status, 204);
}

#[tokio::test]
async fn an_own_vault_never_blocks_leaving_a_household() {
    let world = World::start().await;
    let vault = own_vault(&world.bea, 0, &[&world.grace]).await;
    let path = member_path(&world.household.id, &world.bea.id);
    assert_eq!(world.bea.phone.delete(&path).await.status, 204);
    // The vault is still hers, and Grace no longer shares a household with her.
    assert_eq!(
        world.bea.phone.vault_ids().await,
        std::slice::from_ref(&vault.id)
    );
    assert!(world.grace.phone.vaults().await.is_empty());
}

/// N14: an admin who must remove the only keeper of a child's vaults may say
/// so; the vaults stay, and are reached again when the keeper comes back.
#[tokio::test]
async fn an_admin_may_remove_the_only_keeper_and_the_vaults_stay_for_when_they_return() {
    let world = World::start().await;
    let (rosa, bea) = (&world.rosa, &world.bea);
    let hid = &world.household.id;
    let max = world.managed_member("Max").await;
    let maxs = fresh(&max.person_id, bea, &[]);
    make(bea, &max.person_id, 0, vec![&maxs]).await.ok();
    let path = member_path(hid, &bea.id);
    // Without the flag the removal is refused, as before.
    assert_eq!(
        rosa.phone.delete(&path).await.refused(),
        (409, "vaults_left_behind".to_owned())
    );
    // Only an admin may say it, and only as `true` or `false`.
    assert_eq!(
        bea.phone
            .delete(&format!("{path}?leave_vaults=true"))
            .await
            .refused()
            .0,
        403
    );
    assert_eq!(
        rosa.phone
            .delete(&format!("{path}?leave_vaults=yes"))
            .await
            .refused()
            .0,
        400
    );
    assert_eq!(
        rosa.phone
            .delete(&format!("{path}?leave_vaults=true"))
            .await
            .status,
        204
    );
    // Nobody reaches the vault now, and nothing of it is deleted.
    assert!(bea.phone.vaults().await.is_empty());
    let count = |server: &TestServer| {
        let db = server.state.db.clone();
        async move {
            db.call(|conn| {
                conn.query_row("SELECT count(*) FROM vaults", [], |row| {
                    row.get::<_, i64>(0)
                })
            })
            .await
            .unwrap()
        }
    };
    assert_eq!(count(&world.server).await, 1);
    // The keeper comes back and has the vault again.
    let again = world.joined("bea", "Bea", Role::Adult).await;
    assert_eq!(
        again.phone.vault_ids().await,
        std::slice::from_ref(&maxs.id)
    );
}

/// N13: somebody who is not a child may always make their own vaults, also
/// when a guardian made some in their name while they were one.
#[tokio::test]
async fn an_adult_who_was_a_child_for_a_moment_can_still_make_their_own_vaults() {
    let world = World::start().await;
    let (rosa, grace) = (&world.rosa, &world.grace);
    let path = member_path(&world.household.id, &grace.id);
    let role = |role: Role| {
        let path = path.clone();
        async move {
            rosa.phone.post(&path, &ChangeRole { role }).await.ok();
        }
    };
    role(Role::Child).await;
    let theirs = kept(&grace.id, rosa, &[], &[]);
    make(rosa, &grace.id, 0, vec![&theirs]).await.ok();
    role(Role::Adult).await;
    // The vault is Rosa's to keep: it does not count for Grace.
    let own = fresh(&grace.id, grace, &[]);
    assert_eq!(
        make(grace, &grace.id, 1, vec![&own]).await.refused(),
        (409, "vaults_exist".to_owned())
    );
    assert_eq!(make(grace, &grace.id, 0, vec![&own]).await.status, 201);
    assert_eq!(grace.phone.vault_ids().await, std::slice::from_ref(&own.id));
    // A second try knows of her own now, and of no more than those.
    let more = fresh(&grace.id, grace, &[]);
    assert_eq!(
        make(grace, &grace.id, 0, vec![&more]).await.refused(),
        (409, "vaults_exist".to_owned())
    );
    assert_eq!(make(grace, &grace.id, 1, vec![&more]).await.status, 201);
}

/// N9: a vault the server lost is made again under its id with the chain its
/// keeper holds, and then every epoch of it is there.
#[tokio::test]
async fn a_vault_is_made_again_with_the_chain_the_keeper_holds() {
    let world = World::start().await;
    let (grace, bea) = (&world.grace, &world.bea);
    let one = fresh(&grace.id, grace, &[]);
    let two = one.next(grace, &[keeper(grace), reader(bea)]);
    let three = two.next(grace, &[keeper(grace)]);
    assert_eq!(make(grace, &grace.id, 0, vec![&three]).await.status, 201);
    let listed = grace.phone.vaults().await;
    assert_eq!(listed[0].epochs, three.epochs);
    assert_eq!(listed[0].epochs.len(), 3);
    // The chain still has to be one: a gap is refused.
    let mut broken = three.clone();
    broken.id = hex_id();
    broken.epochs.remove(1);
    assert_eq!(
        make(grace, &grace.id, 1, vec![&broken]).await.refused().0,
        400
    );
    // The reader of epoch 2 holds no key of epoch 3.
    assert!(bea.phone.vaults().await.is_empty());
}

/// N11: every answer of a sync names the server's data, and a restore gives
/// it another name.
#[tokio::test]
async fn a_restore_gives_the_servers_data_another_name() {
    let world = World::start().await;
    let rosa = &world.rosa;
    let space = &world.household.spaces[0].id;
    let first: SyncResponse = rosa.phone.sync(space, 0, vec![]).await.json();
    assert_eq!(first.generation.len(), 32);
    let again: SyncResponse = rosa.phone.sync(space, 0, vec![]).await.json();
    assert_eq!(again.generation, first.generation);
    world
        .server
        .state
        .db
        .call(|conn| lafamilia_server::store::renew_generation(conn).map(drop))
        .await
        .unwrap();
    let now: SyncResponse = rosa.phone.sync(space, 0, vec![]).await.json();
    assert_ne!(now.generation, first.generation);
}

// --- links -------------------------------------------------------------------

#[tokio::test]
async fn links_expire_and_are_invisible_to_others() {
    let world = World::start().await;
    let link = |n: u8| KeyLink {
        id: format!("{n:064x}"),
        sealed: b64(&[&[1u8][..], &vec![n; 1100]].concat()),
    };
    let path = |n: u8| format!("{}/{}", health_paths::LINKS, link(n).id);
    let old_phone = &world.grace.phone;
    let new_phone = world.second_phone(&world.grace).await;

    // Not there until the old phone has left it.
    assert_eq!(new_phone.get(&path(1)).await.refused().0, 404);
    assert_eq!(
        old_phone.post(health_paths::LINKS, &link(1)).await.status,
        201
    );
    assert_eq!(new_phone.get(&path(1)).await.json::<KeyLink>(), link(1));
    // Nobody else sees it, takes it away, or takes its id.
    assert_eq!(world.bea.phone.get(&path(1)).await.refused().0, 404);
    assert_eq!(world.rosa.phone.get(&path(1)).await.refused().0, 404);
    assert_eq!(world.bea.phone.delete(&path(1)).await.refused().0, 404);
    assert_eq!(
        world
            .bea
            .phone
            .post(health_paths::LINKS, &link(1))
            .await
            .refused(),
        (409, "link_exists".to_owned())
    );
    assert_eq!(new_phone.get(&path(1)).await.status, 200);

    // Not in the shape of a link.
    let short = KeyLink {
        sealed: b64(&[1u8; 40]),
        ..link(2)
    };
    assert_eq!(
        old_phone.post(health_paths::LINKS, &short).await.refused(),
        (400, "invalid_link".to_owned())
    );
    let capital = KeyLink {
        id: "A".repeat(64),
        ..link(2)
    };
    assert_eq!(
        old_phone
            .post(health_paths::LINKS, &capital)
            .await
            .refused()
            .0,
        400
    );

    // Five wait at most; deleting one makes room, and so does time.
    for n in 2..=5 {
        old_phone.post(health_paths::LINKS, &link(n)).await.ok();
    }
    assert_eq!(
        old_phone
            .post(health_paths::LINKS, &link(6))
            .await
            .refused(),
        (429, "too_many_links".to_owned())
    );
    assert_eq!(new_phone.delete(&path(1)).await.status, 204);
    old_phone.post(health_paths::LINKS, &link(6)).await.ok();
    world.server.state.clock.advance(599);
    assert_eq!(new_phone.get(&path(6)).await.status, 200);
    world.server.state.clock.advance(2);
    assert_eq!(new_phone.get(&path(6)).await.refused().0, 404);
    assert_eq!(new_phone.get(&path(2)).await.refused().0, 404);
    // The clean-up removes what is left.
    let purged = world.server.state.clean_up().await.unwrap();
    assert_eq!(purged.key_links, 5);
}

// --- other routes ------------------------------------------------------------

#[tokio::test]
async fn feeds_and_wishes_refuse_vault_ids() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = &vault.id;
    let grace = &world.grace.phone;
    let feeds = format!("/v1/spaces/{id}/feeds");
    assert_eq!(grace.get(&feeds).await.refused().0, 404);
    assert_eq!(
        grace
            .post(&feeds, &json!({"name": "Calendar"}))
            .await
            .refused()
            .0,
        404
    );
    let shares = format!("/v1/spaces/{id}/wishlists/abc/shares");
    assert_eq!(grace.get(&shares).await.refused().0, 404);
    assert_eq!(grace.post(&shares, &json!({})).await.refused().0, 404);
    let reservations = format!("/v1/spaces/{id}/wishlists/abc/reservations");
    assert_eq!(grace.get(&reservations).await.refused().0, 404);
}

// --- the live stream ---------------------------------------------------------

/// An open `GET /v1/live`, read event by event.
struct Live {
    response: reqwest::Response,
    buffer: String,
}

impl Live {
    async fn open(phone: &Phone) -> Self {
        let response = phone
            .http
            .get(format!("{}{}", phone.server, family_paths::LIVE))
            .bearer_auth(&phone.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let mut live = Self {
            response,
            buffer: String::new(),
        };
        assert_eq!(live.next().await.unwrap().0, "hello");
        live
    }

    async fn next_within(&mut self, wait: Duration) -> Option<(String, String)> {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let (mut name, mut data) = (String::new(), String::new());
                for line in block.lines() {
                    if let Some(text) = line.strip_prefix("event:") {
                        name = text.trim().to_owned();
                    } else if let Some(text) = line.strip_prefix("data:") {
                        data = text.trim().to_owned();
                    }
                }
                return Some((name, data));
            }
            match tokio::time::timeout(wait, self.response.chunk()).await {
                Ok(Ok(Some(chunk))) => self.buffer.push_str(&String::from_utf8_lossy(&chunk)),
                _ => return None,
            }
        }
    }

    async fn next(&mut self) -> Option<(String, String)> {
        self.next_within(Duration::from_secs(5)).await
    }

    async fn silent(&mut self) {
        let until = tokio::time::Instant::now() + Duration::from_millis(300);
        while let Some(left) = until.checked_duration_since(tokio::time::Instant::now()) {
            if let Some((name, data)) = self.next_within(left).await {
                assert_eq!(name, "", "unexpected event {name}: {data}");
            }
        }
    }
}

#[tokio::test]
async fn a_holder_hears_a_vaults_changes_and_nobody_else_does() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace, &world.bea]).await;
    let id = vault.id.clone();
    let mut grace = world.second_phone(&world.grace).await;
    let mut bea_live = Live::open(&world.bea.phone).await;
    let mut ada_live = Live::open(&world.ada.phone).await;
    let mut rosa_live = Live::open(&world.rosa.phone).await;

    let (record, now) = (hex_id(), world.now());
    let op = grace.set(now, &record, &sealed(&vault, &grace, &record, "x"));
    grace.sync(&id, 0, vec![op]).await.ok();
    let (name, data) = bea_live.next().await.expect("the holder hears");
    assert_eq!(name, "changed");
    assert_eq!(
        serde_json::from_str::<SpaceChanged>(&data).unwrap().space,
        id
    );
    ada_live.silent().await;
    rosa_live.silent().await;

    // Being given a key makes the person hear from then on; being left out
    // of the next epoch ends it.
    let with_ada = vault.next(
        &world.grace,
        &[keeper(&world.grace), reader(&world.bea), reader(&world.ada)],
    );
    world
        .grace
        .phone
        .post(&vault.path(), &with_ada.advance(2))
        .await
        .ok();
    assert_eq!(ada_live.next().await.unwrap().0, "changed");
    assert_eq!(bea_live.next().await.unwrap().0, "changed");
    let without_bea = with_ada.next(&world.grace, &[keeper(&world.grace), reader(&world.ada)]);
    world
        .grace
        .phone
        .post(&vault.path(), &without_bea.advance(3))
        .await
        .ok();
    assert_eq!(ada_live.next().await.unwrap().0, "changed");
    bea_live.silent().await;
    let op = grace.set(
        now,
        &hex_id(),
        &entry(&id, &without_bea.key, &hex_id(), &grace.slot(), 3, b"x"),
    );
    grace.sync(&id, 0, vec![op]).await.ok();
    assert_eq!(ada_live.next().await.unwrap().0, "changed");
    bea_live.silent().await;
}

/// A vault that no keeper reaches any more (an admin removed the keeper and
/// left the vaults) does not count for what a caller must know, and an admin
/// of the child's household may erase it.
#[tokio::test]
async fn a_vault_nobody_reaches_blocks_nobody_and_an_admin_may_erase_it() {
    let world = World::start().await;
    let (rosa, bea, grace) = (&world.rosa, &world.bea, &world.grace);
    let max = world.managed_member("Max").await;
    let stranded = fresh(&max.person_id, bea, &[]);
    make(bea, &max.person_id, 0, vec![&stranded]).await.ok();
    let path = member_path(&world.household.id, &bea.id);
    assert_eq!(
        rosa.phone
            .delete(&format!("{path}?leave_vaults=true"))
            .await
            .status,
        204
    );
    // Another guardian sets the child up: the vault nobody reaches is not
    // among those she must know of.
    let made = fresh(&max.person_id, grace, &[]);
    make(grace, &max.person_id, 0, vec![&made]).await.ok();
    // Only an admin of the household erases it.
    let path = format!("{}/{}", health_paths::VAULTS, stranded.id);
    assert_eq!(grace.phone.delete(&path).await.status, 404);
    assert_eq!(rosa.phone.delete(&path).await.status, 204);
    // A vault somebody reaches stays out of the admin's hands.
    let theirs = format!("{}/{}", health_paths::VAULTS, made.id);
    assert_eq!(rosa.phone.delete(&theirs).await.status, 404);
}

/// The id of an erased vault is not made again, with whatever chain.
#[tokio::test]
async fn the_id_of_an_erased_vault_is_refused_when_it_is_made_again() {
    let world = World::start().await;
    let bea = &world.bea;
    let vault = own_vault(bea, 0, &[]).await;
    let path = format!("{}/{}", health_paths::VAULTS, vault.id);
    assert_eq!(bea.phone.delete(&path).await.status, 204);
    assert_eq!(
        make(bea, &bea.id, 0, vec![&vault]).await.refused(),
        (409, "erased".to_owned())
    );
    assert!(bea.phone.vaults().await.is_empty());
    // A vault under another id is fine.
    own_vault(bea, 0, &[]).await;
}

/// An id that somebody else's vault uses, or once used, keeps nobody else from
/// making their own vault under it; only the person it was erased for is
/// refused. The one asking is told when another person's vault holds it.
#[tokio::test]
async fn an_id_another_person_used_does_not_block_the_owner() {
    let world = World::start().await;
    let (bea, grace) = (&world.bea, &world.grace);
    let theirs = own_vault(grace, 0, &[]).await;
    // Bea's vault under Grace's id: the id is taken, by somebody else.
    let squat = kept_under(&theirs.id, &bea.id, bea, &[], &[]);
    assert_eq!(
        make(bea, &bea.id, 0, vec![&squat]).await.refused(),
        (409, "vault_id_taken".to_owned())
    );
    // Grace herself is told only that it exists.
    assert_eq!(
        make(grace, &grace.id, 1, vec![&theirs]).await.refused(),
        (409, "vaults_exist".to_owned())
    );
    // Once Grace has erased hers, the id is refused for Grace and for nobody
    // else.
    let path = format!("{}/{}", health_paths::VAULTS, theirs.id);
    assert_eq!(grace.phone.delete(&path).await.status, 204);
    assert_eq!(
        make(grace, &grace.id, 0, vec![&theirs]).await.refused(),
        (409, "erased".to_owned())
    );
    make(bea, &bea.id, 0, vec![&squat]).await.ok();
    // Bea erases hers: that does not make the id Grace's to lose twice, and
    // a second erased entry of the id is no conflict.
    let path = format!("{}/{}", health_paths::VAULTS, squat.id);
    assert_eq!(bea.phone.delete(&path).await.status, 204);
    assert_eq!(
        make(bea, &bea.id, 0, vec![&squat]).await.refused(),
        (409, "erased".to_owned())
    );
}
