//! The small world: Rosa (with up to two phones), Ben, Alma the admin, Rita
//! the reader and Tom, a child without a phone, on a real server, every
//! phone behind a transport the hostile server controls.

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_core::{Core, HealthState, MemberRole, Status};
use lafamilia_crypto::Identity;
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};
use serde_json::Value;

use crate::common::Phone;
use crate::hostile::{Gate, Hostile};

pub const ROSA: usize = 0;
pub const BEN: usize = 1;
pub const ALMA: usize = 2;
pub const RITA: usize = 3;
pub const TOM: usize = 4;
/// Joins the household after a backup, in some games.
pub const CY: usize = 5;
pub const PEOPLE: usize = 6;

pub struct Person {
    pub name: &'static str,
    pub id: String,
}

pub struct Ph {
    pub person: usize,
    pub phone: Phone,
    pub core: Arc<Core>,
    pub gate: Arc<Gate>,
    /// Lost for good: its owner started over on a new phone.
    pub retired: bool,
    /// How much of the phone's request log was looked at.
    pub scanned: usize,
}

impl Ph {
    pub fn unlocked(&self) -> bool {
        matches!(self.core.health_state(), Ok(HealthState::Unlocked { .. }))
    }

    /// The secret of the identity the phone keeps.
    pub fn identity_secret(&self) -> Option<[u8; 32]> {
        let text = self
            .phone
            .secrets
            .values
            .lock()
            .unwrap()
            .get("health_identity")?
            .clone();
        let stored: Value = serde_json::from_str(&text).ok()?;
        let secret = URL_SAFE_NO_PAD.decode(stored["secret"].as_str()?).ok()?;
        secret.try_into().ok()
    }

    pub fn identity(&self) -> Option<Identity> {
        Identity::from_secret(self.identity_secret()?).ok()
    }
}

pub struct World {
    pub provider: TestProvider,
    pub server: TestServer,
    pub hostile: Arc<Hostile>,
    pub people: Vec<Person>,
    pub phones: Vec<Ph>,
    pub household: String,
    /// The recovery key on paper of each person who has set up health.
    pub paper: HashMap<usize, String>,
    /// How many people there were when the backup was made.
    pub backed_up_people: usize,
}

const NAMES: [&str; 6] = ["Rosa", "Ben", "Alma", "Rita", "Tom", "Cy"];

impl World {
    /// The household with its four people and Tom. Rosa and Ben have set
    /// up health and know each other's keys.
    pub async fn start() -> Self {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let mut world = Self {
            provider,
            server,
            hostile: Arc::new(Hostile::new()),
            people: Vec::new(),
            phones: Vec::new(),
            household: String::new(),
            paper: HashMap::new(),
            backed_up_people: 0,
        };
        let rosa = world.add_phone(ROSA, None).await;
        let core = world.phones[rosa].core.clone();
        core.create_household("Hopper".to_owned()).await.unwrap();
        world.household = core.households().unwrap().remove(0).id;
        for (person, role) in [
            (BEN, MemberRole::Adult),
            (ALMA, MemberRole::Admin),
            (RITA, MemberRole::Teen),
        ] {
            let invitation = core.invite(world.household.clone(), role).await.unwrap();
            world.add_phone(person, Some(&invitation.link)).await;
        }
        core.add_managed_member(world.household.clone(), "Tom".to_owned())
            .await
            .unwrap();
        let tom = core
            .households()
            .unwrap()
            .remove(0)
            .members
            .into_iter()
            .find(|member| member.name == "Tom")
            .unwrap()
            .person_id;
        for (i, name) in NAMES.iter().enumerate().take(4) {
            let id = world.phones[i].id();
            world.people.push(Person { name, id });
        }
        world.people.push(Person {
            name: "Tom",
            id: tom,
        });
        for person in [ROSA, BEN] {
            let paper = world.phones[person].core.health_set_up().await.unwrap();
            world.paper.insert(person, paper);
        }
        for ph in &world.phones {
            ph.core.refresh_households().await.unwrap();
        }
        for ph in &world.phones {
            ph.core.health_refresh().await.unwrap();
        }
        world
    }

    /// A phone of `person`, signed in. The first phones are indexed like
    /// the people.
    pub async fn add_phone(&mut self, person: usize, invitation: Option<&str>) -> usize {
        let phone = Phone::new();
        let gate = Gate::new(phone.http.clone(), self.hostile.clone());
        let core = phone.start_with(gate.clone());
        let address = invitation.map_or_else(|| self.server.url.clone(), str::to_owned);
        core.connect(address).await.unwrap();
        let (subject, name) = (NAMES[person].to_lowercase(), NAMES[person]);
        self.provider.set_user(TestUser::new(&subject, name));
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
        if let Status::SignedIn { account, .. } = core.status().unwrap() {
            gate.person.lock().unwrap().clone_from(&account.person_id);
        }
        self.phones.push(Ph {
            person,
            phone,
            core,
            gate,
            retired: false,
            scanned: 0,
        });
        self.phones.len() - 1
    }

    pub fn live(&self) -> Vec<usize> {
        (0..self.phones.len())
            .filter(|i| !self.phones[*i].retired)
            .collect()
    }

    pub fn id(&self, person: usize) -> &str {
        &self.people[person].id
    }

    /// The identity of a person's first live phone that has one.
    pub fn identity_of(&self, person: usize) -> Option<Identity> {
        self.phones
            .iter()
            .filter(|ph| ph.person == person && !ph.retired)
            .find_map(Ph::identity)
    }

    /// Every identity secret any phone of the person holds or held.
    pub fn identities_of(&self, person: usize) -> Vec<[u8; 32]> {
        let mut all: Vec<[u8; 32]> = self
            .phones
            .iter()
            .filter(|ph| ph.person == person)
            .filter_map(Ph::identity_secret)
            .collect();
        all.extend(
            self.hostile
                .stolen
                .lock()
                .unwrap()
                .iter()
                .filter(|(p, _)| *p == person)
                .map(|(_, secret)| *secret),
        );
        all
    }

    pub fn person_of_id(&self, id: &str) -> Option<usize> {
        self.people.iter().position(|p| p.id == id)
    }
}

impl Ph {
    pub fn id(&self) -> String {
        match self.core.status().unwrap() {
            Status::SignedIn { account, .. } => account.person_id,
            other => panic!("not signed in: {other:?}"),
        }
    }
}

/// What the server holds of one vault.
pub struct Held {
    pub id: String,
    pub subject: String,
    /// The box of the previous key of each epoch, from the first.
    pub previous: Vec<Option<String>>,
    /// Who holds the newest key, with their grant.
    pub holders: Vec<(String, String)>,
}

impl World {
    /// The server's vaults, read from its database.
    pub async fn held(&self) -> Vec<Held> {
        self.server
            .state
            .db
            .call(|conn| {
                let mut held = Vec::new();
                let mut vaults = conn.prepare("SELECT id, person_id FROM vaults ORDER BY id")?;
                let rows = vaults
                    .query_map([], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for (id, subject) in rows {
                    let mut epochs = conn.prepare(
                        "SELECT previous FROM vault_epochs WHERE vault_id = ?1 ORDER BY epoch",
                    )?;
                    let previous = epochs
                        .query_map([&id], |row| row.get::<_, Option<String>>(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut holders = conn.prepare(
                        "SELECT person_id, sealed FROM vault_holders WHERE vault_id = ?1",
                    )?;
                    let holders = holders
                        .query_map([&id], |row| Ok((row.get(0)?, row.get(1)?)))?
                        .collect::<Result<Vec<_>, _>>()?;
                    held.push(Held {
                        id,
                        subject,
                        previous,
                        holders,
                    });
                }
                Ok(held)
            })
            .await
            .unwrap()
    }

    /// Whether the server still has the person in a household.
    pub async fn is_member(&self, person: &str) -> bool {
        let person = person.to_owned();
        self.server
            .state
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM members WHERE person_id = ?1",
                    [person],
                    |row| row.get::<_, i64>(0),
                )
            })
            .await
            .map_or(true, |n| n > 0)
    }

    /// Keeps the vaults, and what a restore puts back, to be restored.
    pub async fn back_up(&mut self) {
        self.backed_up_people = self.people.len();
        self.server
            .state
            .db
            .call(|conn| {
                for table in [
                    "vaults",
                    "vault_epochs",
                    "vault_holders",
                    "vault_ops",
                    "erased_vaults",
                ] {
                    conn.execute_batch(&format!(
                        "DROP TABLE IF EXISTS snap_{table};
                         CREATE TABLE snap_{table} AS SELECT * FROM {table};"
                    ))?;
                }
                Ok(())
            })
            .await
            .unwrap();
    }

    /// The server comes back from the last backup, under a new name.
    pub async fn restore(&self) {
        // Whoever joined the household after the backup is not in it.
        let joined: Vec<String> = self.people[self.backed_up_people.min(self.people.len())..]
            .iter()
            .map(|p| p.id.clone())
            .collect();
        self.server
            .state
            .db
            .call(move |conn| {
                for person in &joined {
                    conn.execute("DELETE FROM members WHERE person_id = ?1", [person])?;
                }
                conn.execute_batch(
                    "DELETE FROM vaults; DELETE FROM erased_vaults;
                     INSERT INTO vaults SELECT * FROM snap_vaults;
                     INSERT INTO vault_epochs SELECT * FROM snap_vault_epochs;
                     INSERT INTO vault_holders SELECT * FROM snap_vault_holders;
                     INSERT INTO vault_ops SELECT * FROM snap_vault_ops;
                     INSERT INTO erased_vaults SELECT * FROM snap_erased_vaults;",
                )?;
                lafamilia_server::store::renew_generation(conn).map(drop)
            })
            .await
            .unwrap();
    }

    /// The server loses every vault and names its data anew.
    pub async fn wipe(&self) {
        self.server
            .state
            .db
            .call(|conn| {
                conn.execute_batch("DELETE FROM vaults;")?;
                lafamilia_server::store::renew_generation(conn).map(drop)
            })
            .await
            .unwrap();
    }
}
