//! Households over real HTTP: founding one, inviting people, and devices
//! that pass their edits to each other through a space.

use lafamilia_api::{
    AcceptInvitation, ErrorBody, Household, Households, Invitation, NewHousehold, NewInvitation,
    Role, SpaceKind, SyncRequest, SyncResponse, family_paths,
};
use lafamilia_server::testing::{TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Clock, MAX_DRIFT_MILLIS, Op};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

/// A signed-in person's device.
struct Device {
    http: reqwest::Client,
    server: String,
    token: String,
    clock: Clock,
}

impl Device {
    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, (u16, String)> {
        let response = self
            .http
            .post(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        if (200..300).contains(&status) {
            Ok(serde_json::from_str(&text).unwrap())
        } else {
            Err((
                status,
                serde_json::from_str::<ErrorBody>(&text)
                    .map(|e| e.code)
                    .unwrap_or(text),
            ))
        }
    }

    async fn households(&self) -> Vec<Household> {
        let response = self
            .http
            .get(format!("{}{}", self.server, family_paths::HOUSEHOLDS))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        response.json::<Households>().await.unwrap().households
    }

    async fn invite(&self, household: &str, role: Role) -> Result<Invitation, (u16, String)> {
        let path = format!(
            "{}/{household}{}",
            family_paths::HOUSEHOLDS,
            family_paths::INVITATIONS_SUFFIX
        );
        self.post(&path, &NewInvitation { role }).await
    }

    async fn accept(&self, code: &str) -> Result<Household, (u16, String)> {
        self.post(
            family_paths::ACCEPT_INVITATION,
            &AcceptInvitation {
                code: code.to_owned(),
            },
        )
        .await
    }

    /// An edit made now, by this device's clock.
    fn set(&mut self, now: u64, record: &str, field: &str, value: serde_json::Value) -> Op {
        let change = Change::Set {
            field: field.to_owned(),
            value,
        };
        Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change,
        }
    }

    async fn sync(
        &self,
        space: &str,
        cursor: u64,
        ops: Vec<Op>,
    ) -> Result<SyncResponse, (u16, String)> {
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
}

struct Family {
    provider: TestProvider,
    server: TestServer,
    next_device: u64,
}

impl Family {
    /// A server whose administrator is Rosa.
    async fn start() -> (Self, Device) {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let mut family = Self {
            provider,
            server,
            next_device: 1,
        };
        let rosa = family.device("rosa", "Rosa").await;
        (family, rosa)
    }

    async fn device(&mut self, subject: &str, name: &str) -> Device {
        self.provider.set_user(TestUser::new(subject, name));
        self.next_device += 1;
        Device {
            http: reqwest::Client::new(),
            server: self.server.url.clone(),
            token: self.server.access_token().await,
            clock: Clock::new(self.next_device),
        }
    }

    /// The server's time in milliseconds, for stamping edits.
    fn now(&self) -> u64 {
        self.server.state.clock.now() as u64 * 1000
    }

    /// A household of Rosa's, joined by a second person with the given role.
    async fn household_with(&mut self, rosa: &Device, role: Role) -> (Household, Device) {
        let household: Household = rosa
            .post(
                family_paths::HOUSEHOLDS,
                &NewHousehold {
                    name: "Hopper".to_owned(),
                },
            )
            .await
            .unwrap();
        let other = self.device("grace", "Grace").await;
        let invitation = rosa.invite(&household.id, role).await.unwrap();
        other.accept(&invitation.code).await.unwrap();
        (household, other)
    }
}

fn space_of(household: &Household, kind: SpaceKind) -> String {
    household
        .spaces
        .iter()
        .find(|space| space.kind == kind)
        .expect("the space exists")
        .id
        .clone()
}

#[tokio::test]
async fn the_administrator_founds_a_household_and_others_do_not() {
    let (mut family, rosa) = Family::start().await;
    assert!(rosa.households().await.is_empty());

    let household: Household = rosa
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "  Hopper  ".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(household.name, "Hopper");
    assert_eq!(household.role, Role::Admin);
    assert_eq!(household.members.len(), 1);
    // One space for everybody and one of her own.
    let kinds: Vec<_> = household.spaces.iter().map(|space| space.kind).collect();
    assert_eq!(kinds, [SpaceKind::Household, SpaceKind::Personal]);
    assert_eq!(rosa.households().await, [household]);

    let empty = rosa
        .post::<_, Household>(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: " ".to_owned(),
            },
        )
        .await;
    assert_eq!(empty.unwrap_err(), (400, "invalid_name".to_owned()));

    let grace = family.device("grace", "Grace").await;
    let refused = grace
        .post::<_, Household>(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Mine".to_owned(),
            },
        )
        .await;
    assert_eq!(refused.unwrap_err(), (403, "forbidden".to_owned()));
    assert!(grace.households().await.is_empty());
}

#[tokio::test]
async fn an_invitation_lets_one_person_in_once() {
    let (mut family, rosa) = Family::start().await;
    let household: Household = rosa
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Hopper".to_owned(),
            },
        )
        .await
        .unwrap();
    let grace = family.device("grace", "Grace").await;
    let ada = family.device("ada", "Ada").await;

    // Somebody outside learns nothing about the household, not even that it exists.
    assert_eq!(
        grace
            .invite(&household.id, Role::Adult)
            .await
            .unwrap_err()
            .0,
        404
    );

    let invitation = rosa.invite(&household.id, Role::Teen).await.unwrap();
    assert!(invitation.code.starts_with("lfi_"));
    let joined = grace.accept(&invitation.code).await.unwrap();
    assert_eq!(joined.role, Role::Teen);
    assert_eq!(
        joined
            .members
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>(),
        ["Rosa", "Grace"]
    );
    // She sees the shared space and her own, not Rosa's.
    assert_eq!(joined.spaces.len(), 2);
    assert_eq!(
        space_of(&joined, SpaceKind::Household),
        space_of(&household, SpaceKind::Household)
    );
    assert_ne!(
        space_of(&joined, SpaceKind::Personal),
        space_of(&household, SpaceKind::Personal)
    );

    // The code is used up, also for her.
    assert_eq!(
        ada.accept(&invitation.code).await.unwrap_err(),
        (400, "invalid_invitation".to_owned())
    );
    assert_eq!(grace.accept(&invitation.code).await.unwrap_err().0, 400);
    assert_eq!(ada.accept("lfi_made-up").await.unwrap_err().0, 400);

    // A member who is no admin does not invite.
    assert_eq!(
        grace.invite(&household.id, Role::Adult).await.unwrap_err(),
        (403, "forbidden".to_owned())
    );

    // An invitation that waited too long.
    let late = rosa.invite(&household.id, Role::Adult).await.unwrap();
    family
        .server
        .state
        .clock
        .advance(late.expires_in as i64 + 1);
    let ada = family.device("ada", "Ada").await;
    assert_eq!(ada.accept(&late.code).await.unwrap_err().0, 400);
    assert!(ada.households().await.is_empty());
}

#[tokio::test]
async fn two_devices_pass_their_edits_to_each_other() {
    let (mut family, mut rosa) = Family::start().await;
    let (household, mut grace) = family.household_with(&rosa, Role::Adult).await;
    let space = space_of(&household, SpaceKind::Household);
    let now = family.now();

    let first = rosa.set(now, "task-1", "title", json!("Take out the bins"));
    let answer = rosa.sync(&space, 0, vec![first.clone()]).await.unwrap();
    assert_eq!(answer.changes, std::slice::from_ref(&first));
    assert_eq!((answer.cursor, answer.more), (1, false));

    // Grace reads it and adds her own edit; she gets both back, numbered.
    let second = grace.set(now, "task-1", "done", json!(true));
    let answer = grace.sync(&space, 0, vec![second.clone()]).await.unwrap();
    assert_eq!(answer.changes, [first.clone(), second.clone()]);
    assert_eq!(answer.cursor, 2);

    // Rosa reads on from where she was.
    let answer = rosa.sync(&space, 1, vec![]).await.unwrap();
    assert_eq!(answer.changes, std::slice::from_ref(&second));
    assert_eq!(rosa.sync(&space, 2, vec![]).await.unwrap().changes, []);

    // An operation sent again, because its answer was lost, is taken once.
    let answer = rosa.sync(&space, 2, vec![first]).await.unwrap();
    assert_eq!((answer.changes.len(), answer.cursor), (0, 2));
}

#[tokio::test]
async fn a_long_history_is_read_in_parts() {
    let (family, mut rosa) = Family::start().await;
    let household: Household = rosa
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Hopper".to_owned(),
            },
        )
        .await
        .unwrap();
    let space = space_of(&household, SpaceKind::Household);
    let now = family.now();

    for part in 0..2 {
        let ops = (0..350)
            .map(|n| rosa.set(now, &format!("r{part}-{n}"), "n", json!(n)))
            .collect();
        rosa.sync(&space, u64::MAX, ops).await.unwrap();
    }
    let too_many = (0..501)
        .map(|n| rosa.set(now, &format!("x{n}"), "n", json!(n)))
        .collect();
    assert_eq!(
        rosa.sync(&space, 0, too_many).await.unwrap_err(),
        (400, "too_many_ops".to_owned())
    );

    let first = rosa.sync(&space, 0, vec![]).await.unwrap();
    assert_eq!(
        (first.changes.len(), first.cursor, first.more),
        (500, 500, true)
    );
    let rest = rosa.sync(&space, first.cursor, vec![]).await.unwrap();
    assert_eq!(
        (rest.changes.len(), rest.cursor, rest.more),
        (200, 700, false)
    );
}

#[tokio::test]
async fn a_space_is_closed_to_those_outside_it() {
    let (mut family, mut rosa) = Family::start().await;
    let (household, mut guest) = family.household_with(&rosa, Role::Guest).await;
    let shared = space_of(&household, SpaceKind::Household);
    let rosas_own = space_of(&household, SpaceKind::Personal);
    let now = family.now();

    let op = rosa.set(now, "note-1", "text", json!("for everybody"));
    rosa.sync(&shared, 0, vec![op.clone()]).await.unwrap();
    let private = rosa.set(now, "diary-1", "text", json!("for me"));
    rosa.sync(&rosas_own, 0, vec![private]).await.unwrap();

    // A guest reads the shared space and changes nothing in it.
    assert_eq!(guest.sync(&shared, 0, vec![]).await.unwrap().changes, [op]);
    let scribble = guest.set(now, "note-1", "text", json!("scribble"));
    assert_eq!(
        guest.sync(&shared, 0, vec![scribble]).await.unwrap_err(),
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        rosa.sync(&shared, 0, vec![]).await.unwrap().changes.len(),
        1
    );

    // Rosa's own space does not exist for anybody else, member or not.
    assert_eq!(
        guest.sync(&rosas_own, 0, vec![]).await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    let stranger = family.device("eve", "Eve").await;
    assert_eq!(
        stranger.sync(&shared, 0, vec![]).await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    assert_eq!(
        stranger
            .sync("no-such-space", 0, vec![])
            .await
            .unwrap_err()
            .0,
        404
    );

    // Without a token there is nothing at all.
    let anonymous = reqwest::Client::new()
        .post(format!("{}{}", family.server.url, family_paths::SYNC))
        .json(&SyncRequest {
            space: shared,
            cursor: 0,
            ops: vec![],
        })
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
}

#[tokio::test]
async fn an_edit_from_the_far_future_is_refused() {
    let (family, mut rosa) = Family::start().await;
    let household: Household = rosa
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Hopper".to_owned(),
            },
        )
        .await
        .unwrap();
    let space = space_of(&household, SpaceKind::Household);
    let now = family.now();

    // A clock that runs a little ahead is ordinary.
    let ahead = rosa.set(
        now + MAX_DRIFT_MILLIS - 1_000,
        "task-1",
        "title",
        json!("soon"),
    );
    assert_eq!(rosa.sync(&space, 0, vec![ahead]).await.unwrap().cursor, 1);

    // One that runs far ahead would win every argument for years.
    let good = rosa.set(now, "task-2", "title", json!("fine"));
    let far = rosa.set(
        now + 10 * MAX_DRIFT_MILLIS,
        "task-1",
        "title",
        json!("from next year"),
    );
    assert_eq!(
        rosa.sync(&space, 1, vec![good, far]).await.unwrap_err(),
        (400, "clock_ahead".to_owned())
    );
    // Nothing of the refused request was taken.
    assert_eq!(rosa.sync(&space, 0, vec![]).await.unwrap().changes.len(), 1);

    let nameless = Op {
        record: String::new(),
        stamp: rosa.clock.tick(now),
        change: Change::Delete,
    };
    assert_eq!(
        rosa.sync(&space, 0, vec![nameless]).await.unwrap_err(),
        (400, "invalid_op".to_owned())
    );
}
