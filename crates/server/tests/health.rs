//! Keys, vaults and managed members over real HTTP. The records here are
//! sealed with the real crypto crate, as the phones do; the server only
//! sees text of the right shape.

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AddGrant, ErrorBody, Household, KeyLink, Keys, Me, Member, NewGrant, NewHousehold,
    NewInvitation, NewManagedMember, NewVault, NewVaults, Role, RotateVault, SetKeys, SpaceChanged,
    SyncRequest, SyncResponse, Vault, Vaults, family_paths, health_paths, paths,
};
use lafamilia_crypto::{
    EntryPlace, GrantPlace, Identity, RecoveryKey, VaultKey, seal_entry, seal_grant, seal_identity,
    seal_previous,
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

/// A new vault with its key, and the grants that open it.
struct Fresh {
    vault: NewVault,
    key: VaultKey,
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

/// A grant of `key` from `sender` to `to`, for a vault of `subject`.
fn grant(
    key: &VaultKey,
    vault: &str,
    epoch: u32,
    subject: &str,
    sender: &Person,
    to: &Person,
) -> NewGrant {
    let place = GrantPlace {
        vault,
        epoch,
        subject,
        sender: &sender.id,
        recipient: &to.id,
    };
    let sealed = seal_grant(key, 3, &place, &sender.identity, to.identity.public()).unwrap();
    NewGrant {
        person_id: to.id.clone(),
        recipient_key: to.public(),
        sealed: b64(&sealed),
    }
}

/// A vault of `subject` whose key `sender` hands to `holders`.
fn fresh(subject: &str, sender: &Person, holders: &[&Person]) -> Fresh {
    let id = hex_id();
    let key = VaultKey::generate().unwrap();
    let grants = holders
        .iter()
        .map(|to| grant(&key, &id, 1, subject, sender, to))
        .collect();
    Fresh {
        vault: NewVault { id, grants },
        key,
    }
}

async fn make(by: &Person, subject: &str, known: u32, vaults: Vec<&Fresh>) -> Reply {
    by.phone
        .post(
            health_paths::VAULTS,
            &NewVaults {
                person_id: subject.to_owned(),
                known,
                vaults: vaults.into_iter().map(|f| f.vault.clone()).collect(),
            },
        )
        .await
}

/// One vault of the person's own, held by the given people. The sender is
/// the owner.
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
        &vault.vault.id,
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
    let id = vault.vault.id.clone();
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
        let grant = AddGrant {
            epoch: 1,
            grant: grant(&vault.key, &id, 1, &world.grace.id, other, other),
        };
        assert_eq!(
            other
                .phone
                .post(
                    &format!(
                        "{}/{id}{}",
                        health_paths::VAULTS,
                        health_paths::GRANTS_SUFFIX
                    ),
                    &grant
                )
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
    let (theirs, unknown) = (vault.vault.id.clone(), hex_id());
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
    let grants = |id: &str| {
        format!(
            "{}/{id}{}",
            health_paths::VAULTS,
            health_paths::GRANTS_SUFFIX
        )
    };
    let add = AddGrant {
        epoch: 1,
        grant: grant(
            &vault.key,
            &theirs,
            1,
            &world.grace.id,
            &world.rosa,
            &world.rosa,
        ),
    };
    answers(
        rosa.phone.post(&grants(&theirs), &add).await,
        rosa.phone.post(&grants(&unknown), &add).await,
    );
    let rotate = RotateVault {
        epoch: 2,
        previous: b64(&[1u8; 73]),
        grants: vec![],
    };
    let rotating = |id: &str| {
        format!(
            "{}/{id}{}",
            health_paths::VAULTS,
            health_paths::ROTATE_SUFFIX
        )
    };
    answers(
        rosa.phone.post(&rotating(&theirs), &rotate).await,
        rosa.phone.post(&rotating(&unknown), &rotate).await,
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
        vaults: vec![fresh(&world.grace.id, &world.rosa, &[&world.rosa]).vault],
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
    let vault = own_vault(&world.grace, 0, &[&world.grace, &world.bea]).await;
    let id = vault.vault.id.clone();
    let record = hex_id();
    let now = world.now();
    let value = sealed(&vault, &world.grace.phone, &record, "x");
    let op = world.grace.phone.set(now, &record, &value);
    world.grace.phone.sync(&id, 0, vec![op]).await.ok();

    let mut bea = world.second_phone(&world.bea).await;
    let read: SyncResponse = bea.sync(&id, 0, vec![]).await.json();
    assert_eq!(read.changes.len(), 1);
    let seen = &bea.vaults().await[0];
    assert!(!seen.may_write && seen.holders.is_empty() && seen.grant.is_some());
    let own = bea.set(now, &record, &sealed(&vault, &bea, &record, "y"));
    assert_eq!(
        bea.sync(&id, 0, vec![own]).await.refused(),
        (403, "forbidden".to_owned())
    );
    // A reader hands the key to nobody else, but may re-seal it to herself.
    let to_ada = AddGrant {
        epoch: 1,
        grant: grant(&vault.key, &id, 1, &world.grace.id, &world.bea, &world.ada),
    };
    let path = format!(
        "{}/{id}{}",
        health_paths::VAULTS,
        health_paths::GRANTS_SUFFIX
    );
    assert_eq!(bea.post(&path, &to_ada).await.refused().0, 403);
    let to_self = AddGrant {
        epoch: 1,
        grant: grant(&vault.key, &id, 1, &world.grace.id, &world.bea, &world.bea),
    };
    let adopted: Vault = bea.post(&path, &to_self).await.json();
    assert_eq!(adopted.grant.unwrap().sender_id, world.bea.id);
    // The owner sees who holds the key.
    let owner = &world.grace.phone.vaults().await[0];
    assert!(owner.may_write);
    assert_eq!(owner.holders.len(), 2);
}

#[tokio::test]
async fn a_guardian_writes_a_childs_vault_and_a_teens_not() {
    let mut world = World::start().await;
    let kim = world.managed_member("Kim").await;
    // Rosa makes Kim's vault; Grace is an adult of the household too.
    let vault = fresh(&kim.person_id, &world.rosa, &[&world.rosa]);
    make(&world.rosa, &kim.person_id, 0, vec![&vault])
        .await
        .ok();
    let id = vault.vault.id.clone();
    // Grace manages it and sees it, but holds no key yet: not a way in.
    let listed = &world.grace.phone.vaults().await[0];
    assert!(listed.may_write && listed.grant.is_none());
    assert_eq!(
        world.grace.phone.sync(&id, 0, vec![]).await.refused().0,
        404
    );
    let path = format!(
        "{}/{id}{}",
        health_paths::VAULTS,
        health_paths::GRANTS_SUFFIX
    );
    let to_grace = AddGrant {
        epoch: 1,
        grant: grant(
            &vault.key,
            &id,
            1,
            &kim.person_id,
            &world.rosa,
            &world.grace,
        ),
    };
    world.rosa.phone.post(&path, &to_grace).await.ok();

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
    let teen = own_vault(&world.tom, 0, &[&world.tom, &world.grace]).await;
    let tid = teen.vault.id.clone();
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
    let id = vault.vault.id.clone();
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
    let id = vault.vault.id.clone();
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
    let id = vault.vault.id.clone();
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
    let id = vault.vault.id.clone();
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

// --- grants and rotation -----------------------------------------------------

#[tokio::test]
async fn a_grant_needs_the_current_epoch_the_current_key_and_a_housemate() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace]).await;
    let id = vault.vault.id.clone();
    let path = format!(
        "{}/{id}{}",
        health_paths::VAULTS,
        health_paths::GRANTS_SUFFIX
    );
    let grace = &world.grace;
    let to_ada = grant(&vault.key, &id, 1, &grace.id, grace, &world.ada);
    let stale = AddGrant {
        epoch: 2,
        grant: to_ada.clone(),
    };
    assert_eq!(
        grace.phone.post(&path, &stale).await.refused(),
        (409, "epoch".to_owned())
    );
    // Sealed to a key the person does not have (any more).
    let stranger = Identity::generate().unwrap();
    let place = GrantPlace {
        vault: &id,
        epoch: 1,
        subject: &grace.id,
        sender: &grace.id,
        recipient: &world.ada.id,
    };
    let sealed_to_other =
        seal_grant(&vault.key, 3, &place, &grace.identity, stranger.public()).unwrap();
    let swapped = NewGrant {
        person_id: world.ada.id.clone(),
        recipient_key: stranger.public().to_text(),
        sealed: b64(&sealed_to_other),
    };
    assert_eq!(
        grace
            .phone
            .post(
                &path,
                &AddGrant {
                    epoch: 1,
                    grant: swapped
                }
            )
            .await
            .refused(),
        (409, "key_changed".to_owned())
    );
    // Somebody who made no keys.
    let tom = NewGrant {
        person_id: world.tom.id.clone(),
        recipient_key: stranger.public().to_text(),
        sealed: to_ada.sealed.clone(),
    };
    assert_eq!(
        grace
            .phone
            .post(
                &path,
                &AddGrant {
                    epoch: 1,
                    grant: tom
                }
            )
            .await
            .refused()
            .0,
        409
    );
    // Not in the shape of a grant.
    let short = NewGrant {
        sealed: b64(&[1u8; 81]),
        ..to_ada.clone()
    };
    assert_eq!(
        grace
            .phone
            .post(
                &path,
                &AddGrant {
                    epoch: 1,
                    grant: short
                }
            )
            .await
            .refused(),
        (400, "invalid_grant".to_owned())
    );
    // Somebody of another household.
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
    let to_zed = grant(&vault.key, &id, 1, &world.grace.id, &world.grace, &zed);
    assert_eq!(
        world
            .grace
            .phone
            .post(
                &path,
                &AddGrant {
                    epoch: 1,
                    grant: to_zed
                }
            )
            .await
            .refused(),
        (400, "invalid_recipient".to_owned())
    );
    assert_eq!(world.grace.phone.vaults().await[0].holders.len(), 1);

    // The right one goes through, and replaces an earlier one.
    let given: Vault = world
        .grace
        .phone
        .post(
            &path,
            &AddGrant {
                epoch: 1,
                grant: to_ada.clone(),
            },
        )
        .await
        .json();
    assert_eq!(given.holders.len(), 2);
    let again: Vault = world
        .grace
        .phone
        .post(
            &path,
            &AddGrant {
                epoch: 1,
                grant: to_ada,
            },
        )
        .await
        .json();
    assert_eq!(again.holders.len(), 2);
    assert_eq!(world.ada.phone.vault_ids().await, [id]);
}

#[tokio::test]
async fn rotation_is_atomic_a_stale_epoch_gives_409_and_the_removed_person_gets_404() {
    let world = World::start().await;
    let vault = own_vault(&world.grace, 0, &[&world.grace, &world.bea, &world.ada]).await;
    let id = vault.vault.id.clone();
    let rotate = format!(
        "{}/{id}{}",
        health_paths::VAULTS,
        health_paths::ROTATE_SUFFIX
    );
    let next = VaultKey::generate().unwrap();
    let previous = b64(&seal_previous(&next, &vault.key, &id, 2).unwrap());
    let grace = &world.grace;
    let keep = |to: &Person| grant(&next, &id, 2, &grace.id, grace, to);

    // One grant that cannot be taken: nothing changes, Bea still reads.
    let stranger = Identity::generate().unwrap();
    let bad = NewGrant {
        person_id: world.ada.id.clone(),
        recipient_key: stranger.public().to_text(),
        sealed: keep(&world.ada).sealed,
    };
    let broken = RotateVault {
        epoch: 2,
        previous: previous.clone(),
        grants: vec![keep(grace), bad],
    };
    assert_eq!(
        grace.phone.post(&rotate, &broken).await.refused(),
        (409, "key_changed".to_owned())
    );
    let unchanged = &grace.phone.vaults().await[0];
    assert_eq!(
        (
            unchanged.epoch,
            unchanged.holders.len(),
            unchanged.previous.len()
        ),
        (1, 3, 0)
    );
    world.bea.phone.sync(&id, 0, vec![]).await.ok();
    // The caller must be among the grants; the epoch is the next one.
    let without_me = RotateVault {
        epoch: 2,
        previous: previous.clone(),
        grants: vec![keep(&world.ada)],
    };
    assert_eq!(
        grace.phone.post(&rotate, &without_me).await.refused().0,
        400
    );
    let skipping = RotateVault {
        epoch: 3,
        previous: previous.clone(),
        grants: vec![keep(grace)],
    };
    assert_eq!(
        grace.phone.post(&rotate, &skipping).await.refused(),
        (409, "epoch".to_owned())
    );
    // A reader does not rotate.
    let by_ada = RotateVault {
        epoch: 2,
        previous: previous.clone(),
        grants: vec![keep(&world.ada)],
    };
    assert_eq!(
        world.ada.phone.post(&rotate, &by_ada).await.refused().0,
        403
    );

    // Bea is left out.
    let body = RotateVault {
        epoch: 2,
        previous: previous.clone(),
        grants: vec![keep(grace), keep(&world.ada)],
    };
    let rotated: Vault = grace.phone.post(&rotate, &body).await.json();
    assert_eq!(rotated.epoch, 2);
    assert_eq!(rotated.previous.len(), 1);
    assert_eq!(rotated.previous[0].epoch, 2);
    assert_eq!(rotated.holders.len(), 2);
    // A second rotation from the same epoch is stale.
    assert_eq!(
        grace.phone.post(&rotate, &body).await.refused(),
        (409, "epoch".to_owned())
    );
    // Bea has no way in: not to read, not to write, not to see.
    let mut bea = world.second_phone(&world.bea).await;
    let (record, now) = (hex_id(), world.now());
    let op = bea.set(
        now,
        &record,
        &entry(&id, &next, &record, &bea.slot(), 2, b"x"),
    );
    assert_eq!(bea.sync(&id, 0, vec![]).await.refused().0, 404);
    assert_eq!(bea.sync(&id, 0, vec![op]).await.refused().0, 404);
    assert!(bea.vaults().await.is_empty() && world.bea.phone.vault_ids().await.is_empty());
    // Ada reads the new epoch's grant, and old entries are still taken.
    assert_eq!(world.ada.phone.vaults().await[0].epoch, 2);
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
        &entry(&id, &next, &record, &grace_phone.slot(), 3, b"x"),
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
    broken.vault.grants[0].sealed = b64(&[1u8; 10]);
    assert_eq!(
        make(grace, &grace.id, 0, vec![&one, &broken])
            .await
            .refused()
            .0,
        400
    );
    assert!(grace.phone.vaults().await.is_empty());
    let mut capital = fresh(&grace.id, grace, &[grace]);
    capital.vault.id = capital.vault.id.to_uppercase();
    assert_eq!(
        make(grace, &grace.id, 0, vec![&capital]).await.refused(),
        (400, "invalid_vault".to_owned())
    );
    let mut empty = fresh(&grace.id, grace, &[grace]);
    empty.vault.grants.clear();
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
    let made: Vaults = make(grace, &grace.id, 0, vec![&one, &two]).await.json();
    assert_eq!(made.vaults.len(), 2);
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
    // At most eight.
    let many: Vec<Fresh> = (0..7).map(|_| fresh(&grace.id, grace, &[grace])).collect();
    assert_eq!(
        make(grace, &grace.id, 2, many.iter().collect())
            .await
            .refused(),
        (400, "too_many_vaults".to_owned())
    );
    // Others hold what is shared with them, and not the rest.
    assert_eq!(
        bea.phone.vault_ids().await,
        std::slice::from_ref(&two.vault.id)
    );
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
}

#[tokio::test]
async fn starting_over_deletes_exactly_what_the_design_says() {
    let world = World::start().await;
    let kim = world.managed_member("Kim").await;
    let (grace, bea, rosa) = (&world.grace, &world.bea, &world.rosa);
    let g1 = own_vault(grace, 0, &[grace, bea]).await;
    let g2 = own_vault(grace, 1, &[grace]).await;
    let b1 = own_vault(bea, 0, &[bea, grace]).await;
    let b2 = own_vault(bea, 1, &[bea]).await;
    // Kim's first vault is held by Rosa too; her second by Grace alone.
    let k1 = fresh(&kim.person_id, rosa, &[rosa, grace]);
    let k2 = fresh(&kim.person_id, rosa, &[grace]);
    make(rosa, &kim.person_id, 0, vec![&k1, &k2]).await.ok();
    let ids = |list: Vec<String>| {
        let mut list = list;
        list.sort();
        list
    };
    let sorted = |fs: &[&Fresh]| ids(fs.iter().map(|f| f.vault.id.clone()).collect());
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

    // Grace's own vaults are gone, her grants too. She still manages Kim's
    // first vault, which Rosa holds, but holds no key to it; Kim's second
    // was held by nobody else and is gone. Bea manages Kim as well.
    let left = grace.phone.vaults().await;
    assert_eq!(
        left.iter().map(|v| v.id.clone()).collect::<Vec<_>>(),
        std::slice::from_ref(&k1.vault.id)
    );
    assert!(left[0].grant.is_none());
    assert_eq!(ids(bea.phone.vault_ids().await), sorted(&[&b1, &b2, &k1]));
    let b1_now = bea
        .phone
        .vaults()
        .await
        .into_iter()
        .find(|v| v.id == b1.vault.id)
        .unwrap();
    assert_eq!(b1_now.holders.len(), 1);
    assert_eq!(ids(rosa.phone.vault_ids().await), sorted(&[&k1]));
    assert_eq!(
        grace.phone.sync(&g1.vault.id, 0, vec![]).await.refused().0,
        404
    );
    assert_eq!(
        bea.phone.sync(&g1.vault.id, 0, vec![]).await.refused().0,
        404
    );
    // Their rows are really gone, not only hidden.
    let rows: i64 = world
        .server
        .state
        .db
        .call({
            let ids = [
                g1.vault.id.clone(),
                g2.vault.id.clone(),
                k2.vault.id.clone(),
            ];
            move |conn| {
                let mut total = 0;
                for id in &ids {
                    total +=
                        conn.query_row("SELECT count(*) FROM vaults WHERE id = ?1", [id], |r| {
                            r.get::<_, i64>(0)
                        })?;
                    total += conn.query_row(
                        "SELECT count(*) FROM vault_grants WHERE vault_id = ?1",
                        [id],
                        |r| r.get::<_, i64>(0),
                    )?;
                }
                Ok(total)
            }
        })
        .await
        .unwrap();
    assert_eq!(rows, 0);
}

#[tokio::test]
async fn a_manager_deletes_a_vault_with_everything_in_it() {
    let mut world = World::start().await;
    let kim = world.managed_member("Kim").await;
    let vault = own_vault(&world.grace, 0, &[&world.grace, &world.bea]).await;
    let id = vault.vault.id.clone();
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
    // A guardian deletes a child's vault without holding its key.
    let childs = fresh(&kim.person_id, &world.rosa, &[&world.rosa]);
    make(&world.rosa, &kim.person_id, 0, vec![&childs])
        .await
        .ok();
    let path = format!("{}/{}", health_paths::VAULTS, childs.vault.id);
    assert_eq!(world.ada.phone.delete(&path).await.status, 204);
    assert!(world.rosa.phone.vaults().await.is_empty());
    let left: i64 = world
        .server
        .state
        .db
        .call(|conn| {
            conn.query_row(
                "SELECT (SELECT count(*) FROM vault_ops) + (SELECT count(*) FROM vault_grants)",
                [],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(left, 0);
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
    let id = &vault.vault.id;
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
    let id = vault.vault.id.clone();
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

    // A grant makes the person hear from then on; a rotation ends it.
    let path = format!(
        "{}/{id}{}",
        health_paths::VAULTS,
        health_paths::GRANTS_SUFFIX
    );
    let to_ada = AddGrant {
        epoch: 1,
        grant: grant(
            &vault.key,
            &id,
            1,
            &world.grace.id,
            &world.grace,
            &world.ada,
        ),
    };
    world.grace.phone.post(&path, &to_ada).await.ok();
    assert_eq!(ada_live.next().await.unwrap().0, "changed");
    assert_eq!(bea_live.next().await.unwrap().0, "changed");
    let next = VaultKey::generate().unwrap();
    let previous = b64(&seal_previous(&next, &vault.key, &id, 2).unwrap());
    let rotate = RotateVault {
        epoch: 2,
        previous,
        grants: vec![
            grant(&next, &id, 2, &world.grace.id, &world.grace, &world.grace),
            grant(&next, &id, 2, &world.grace.id, &world.grace, &world.ada),
        ],
    };
    world
        .grace
        .phone
        .post(
            &format!(
                "{}/{id}{}",
                health_paths::VAULTS,
                health_paths::ROTATE_SUFFIX
            ),
            &rotate,
        )
        .await
        .ok();
    assert_eq!(ada_live.next().await.unwrap().0, "changed");
    bea_live.silent().await;
    let op = grace.set(
        now,
        &hex_id(),
        &entry(&id, &next, &hex_id(), &grace.slot(), 2, b"x"),
    );
    grace.sync(&id, 0, vec![op]).await.ok();
    assert_eq!(ada_live.next().await.unwrap().0, "changed");
    bea_live.silent().await;
}
