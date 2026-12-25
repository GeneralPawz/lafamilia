//! Households over real HTTP: founding one, inviting people, and devices
//! that pass their edits to each other through a space.

use lafamilia_api::{
    AcceptInvitation, ErrorBody, Household, Households, Invitation, NewHousehold, NewInvitation,
    Role, SpaceChanged, SpaceKind, SyncRequest, SyncResponse, family_paths,
};
use lafamilia_server::testing::{TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Clock, MAX_DRIFT_MILLIS, Op};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use std::time::Duration;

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
        Self::claimed(provider, server).await
    }

    /// Like [`Family::start`], with room for `mb` megabytes of operations
    /// in a space.
    async fn start_with_space_quota(mb: u64) -> (Self, Device) {
        let provider = TestProvider::start().await;
        let server = TestServer::start_with_space_quota(&[("test", &provider)], mb).await;
        Self::claimed(provider, server).await
    }

    async fn claimed(provider: TestProvider, server: TestServer) -> (Self, Device) {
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

// --- the live stream ---------------------------------------------------------

/// An open `GET /v1/live`, read event by event.
struct Live {
    response: reqwest::Response,
    buffer: String,
}

impl Device {
    async fn live(&self) -> Live {
        let response = self
            .http
            .get(format!("{}{}", self.server, family_paths::LIVE))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let header = |name: &str| response.headers()[name].to_str().unwrap().to_owned();
        assert_eq!(header("content-type"), "text/event-stream");
        assert_eq!(header("cache-control"), "no-store");
        assert_eq!(header("x-accel-buffering"), "no");
        let mut live = Live {
            response,
            buffer: String::new(),
        };
        assert_eq!(live.next().await, Some(("hello".to_owned(), String::new())));
        live
    }
}

impl Live {
    /// The next event as name and data, comments as `("", text)`; `None`
    /// when the server ended the stream or nothing came within `wait`.
    async fn next_within(&mut self, wait: Duration) -> Option<(String, String)> {
        loop {
            if let Some(end) = self.buffer.find("\n\n") {
                let block: String = self.buffer.drain(..end + 2).collect();
                let (mut name, mut data) = (String::new(), String::new());
                for line in block.lines() {
                    if let Some(text) = line.strip_prefix(':') {
                        data = text.trim().to_owned();
                    } else if let Some(text) = line.strip_prefix("event:") {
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

    /// Asserts that no event (comments aside) comes for a moment.
    async fn silent(&mut self) {
        let until = tokio::time::Instant::now() + Duration::from_millis(300);
        while let Some(left) = until.checked_duration_since(tokio::time::Instant::now()) {
            if let Some((name, data)) = self.next_within(left).await {
                assert_eq!(name, "", "unexpected event {name}: {data}");
            }
        }
    }

    /// Whether the server ends the stream soon.
    async fn ends(&mut self) -> bool {
        while let Some((name, data)) = self.next().await {
            assert_eq!(name, "", "unexpected event {name}: {data}");
        }
        self.buffer.is_empty() && self.next_within(Duration::from_millis(50)).await.is_none()
    }
}

#[tokio::test]
async fn a_sync_that_stores_something_wakes_the_other_devices_of_the_space() {
    let (mut family, mut rosa) = Family::start().await;
    let (household, mut grace) = family.household_with(&rosa, Role::Adult).await;
    let space = space_of(&household, SpaceKind::Household);
    let now = family.now();
    let rosa_phone = family.device("rosa", "Rosa").await;
    let mut rosa_live = rosa.live().await;
    let mut phone_live = rosa_phone.live().await;
    let mut grace_live = grace.live().await;

    let op = grace.set(now, "task-1", "title", json!("Bins"));
    grace.sync(&space, 0, vec![op.clone()]).await.unwrap();
    let changed = |data: &str| serde_json::from_str::<SpaceChanged>(data).unwrap().space;
    for live in [&mut rosa_live, &mut phone_live] {
        let (name, data) = live.next().await.expect("an event");
        assert_eq!((name.as_str(), changed(&data)), ("changed", space.clone()));
    }
    // The device that caused it knows already.
    grace_live.silent().await;

    // Sending the same operation again stores nothing new, and says nothing.
    grace.sync(&space, 1, vec![op]).await.unwrap();
    rosa_live.silent().await;
    // Nor does reading.
    grace.sync(&space, 0, vec![]).await.unwrap();
    rosa_live.silent().await;

    // Rosa's phone hears Rosa's laptop too; Grace hears her.
    let edit = rosa.set(now, "task-1", "done", json!(true));
    rosa.sync(&space, 1, vec![edit]).await.unwrap();
    assert_eq!(phone_live.next().await.unwrap().0, "changed");
    assert_eq!(grace_live.next().await.unwrap().0, "changed");
    rosa_live.silent().await;
}

#[tokio::test]
async fn only_those_who_belong_to_a_space_hear_of_it() {
    let (mut family, mut rosa) = Family::start().await;
    let (household, grace) = family.household_with(&rosa, Role::Guest).await;
    let outsider = family.device("mallory", "Mallory").await;
    let now = family.now();
    let own = space_of(&household, SpaceKind::Personal);
    let shared = space_of(&household, SpaceKind::Household);
    let mut grace_live = grace.live().await;
    let mut outsider_live = outsider.live().await;

    // Rosa's personal space is hers alone.
    let op = rosa.set(now, "note-1", "title", json!("private"));
    rosa.sync(&own, 0, vec![op]).await.unwrap();
    grace_live.silent().await;
    outsider_live.silent().await;

    // A guest hears what the household shares.
    let op = rosa.set(now, "note-2", "title", json!("shared"));
    rosa.sync(&shared, 0, vec![op]).await.unwrap();
    assert_eq!(grace_live.next().await.unwrap().0, "changed");
    outsider_live.silent().await;
}

#[tokio::test]
async fn somebody_joining_is_told_to_the_household() {
    let (mut family, rosa) = Family::start().await;
    let mut rosa_live = rosa.live().await;
    let (household, _grace) = family.household_with(&rosa, Role::Adult).await;
    // Founding it is Rosa's own doing; Grace joining is news to her.
    let (name, data) = rosa_live.next().await.unwrap();
    assert_eq!(name, "household");
    assert!(data.contains(&household.id));
    rosa_live.silent().await;
}

#[tokio::test]
async fn a_seventh_stream_closes_the_oldest() {
    let (family, rosa) = Family::start().await;
    let mut streams = Vec::new();
    for _ in 0..6 {
        streams.push(rosa.live().await);
    }
    let me: lafamilia_api::Me = rosa
        .http
        .get(format!("{}{}", rosa.server, lafamilia_api::paths::ME))
        .bearer_auth(&rosa.token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(family.server.state.live.open_streams(&me.person_id), 6);
    let seventh = rosa.live().await;
    assert!(streams[0].ends().await);
    assert_eq!(family.server.state.live.open_streams(&me.person_id), 6);
    for live in &mut streams[1..] {
        live.silent().await;
    }
    drop(seventh);
}

#[tokio::test]
async fn a_stream_ends_with_its_token_and_with_its_grant() {
    let (mut family, rosa) = Family::start().await;
    family
        .server
        .state
        .live
        .set_keep_alive(Duration::from_millis(100));
    let mut idle = rosa.live().await;
    // A quiet stream says that it lives.
    assert_eq!(idle.next().await.unwrap().0, "");

    let signed_out = family.device("rosa", "Rosa").await;
    let mut revoked = signed_out.live().await;
    let answer = signed_out
        .http
        .post(format!(
            "{}{}",
            signed_out.server,
            lafamilia_api::paths::REVOKE
        ))
        .form(&[
            ("token", signed_out.token.as_str()),
            ("client_id", "lafamilia-android"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(answer.status(), 200);
    assert!(revoked.ends().await);

    // The access token runs out after 15 minutes.
    family.server.state.clock.advance(16 * 60);
    assert!(idle.ends().await);
    assert_eq!(
        reqwest::Client::new()
            .get(format!("{}{}", rosa.server, family_paths::LIVE))
            .bearer_auth(&rosa.token)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
}

#[tokio::test]
async fn a_stopping_server_ends_its_streams() {
    let (family, rosa) = Family::start().await;
    let mut live = rosa.live().await;
    family.server.state.live.stop();
    assert!(live.ends().await);
    // One opened afterwards ends at once as well.
    let mut late = rosa.live().await;
    assert!(late.ends().await);
}

#[tokio::test]
async fn the_stream_needs_a_signed_in_person() {
    let (family, _rosa) = Family::start().await;
    let answer = reqwest::get(format!("{}{}", family.server.url, family_paths::LIVE))
        .await
        .unwrap();
    assert_eq!(answer.status(), 401);
}

/// A household of Rosa's and its shared space.
async fn founded(rosa: &Device) -> String {
    let household: Household = rosa
        .post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Hopper".to_owned(),
            },
        )
        .await
        .unwrap();
    space_of(&household, SpaceKind::Household)
}

#[tokio::test]
async fn an_answer_is_cut_at_four_megabytes_and_the_rest_comes_next() {
    let (family, mut rosa) = Family::start().await;
    let space = founded(&rosa).await;
    let now = family.now();
    // 100 operations of about 60 KB are 6 MB, and 500 would be 30 MB.
    let big = "x".repeat(60_000);
    for part in 0..5 {
        let ops = (0..20)
            .map(|n| rosa.set(now, &format!("r{part}-{n}"), "text", json!(big)))
            .collect();
        rosa.sync(&space, u64::MAX, ops).await.unwrap();
    }

    let first = rosa.sync(&space, 0, vec![]).await.unwrap();
    assert!(first.more);
    assert!(first.changes.len() < 100 && !first.changes.is_empty());
    let size = serde_json::to_vec(&first.changes).unwrap().len();
    assert!(
        size <= lafamilia_server::family::MAX_ANSWER_BYTES + 1_000,
        "{size}"
    );
    let rest = rosa.sync(&space, first.cursor, vec![]).await.unwrap();
    assert!(!rest.more);
    assert_eq!(first.changes.len() + rest.changes.len(), 100);
    assert_eq!(rest.cursor, 100);
}

#[tokio::test]
async fn an_answer_holds_at_least_one_operation() {
    let (family, mut rosa) = Family::start().await;
    let space = founded(&rosa).await;
    let now = family.now();
    let big = "x".repeat(60_000);
    let ops = (0..2)
        .map(|n| rosa.set(now, &format!("r{n}"), "text", json!(big)))
        .collect();
    rosa.sync(&space, u64::MAX, ops).await.unwrap();
    // Two of them fit; the cut never leaves an answer empty.
    let all = rosa.sync(&space, 0, vec![]).await.unwrap();
    assert_eq!((all.changes.len(), all.more), (2, false));
}

#[tokio::test]
async fn a_space_that_is_full_refuses_new_values_and_takes_deletions() {
    let (family, mut rosa) = Family::start_with_space_quota(1).await;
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
    let personal = space_of(&household, SpaceKind::Personal);
    let now = family.now();
    let big = "x".repeat(60_000);
    let mut stored = 0;
    let refused = loop {
        let op = rosa.set(now, &format!("r{stored}"), "text", json!(big));
        match rosa.sync(&space, 0, vec![op]).await {
            Ok(_) => stored += 1,
            Err(refused) => break refused,
        }
        assert!(stored < 40, "the quota never spoke");
    };
    assert_eq!(refused, (507, "space_full".to_owned()));
    // 1 MB of room: sixteen or so, not one and not forty.
    assert!((10..=18).contains(&stored), "{stored}");

    // A refused request leaves nothing behind, and reading goes on.
    let seen = rosa.sync(&space, 0, vec![]).await.unwrap();
    assert_eq!(seen.changes.len(), stored);
    // A deletion passes, a small value does not.
    let delete = Op {
        record: "r0".to_owned(),
        stamp: rosa.clock.tick(now),
        change: Change::Delete,
    };
    rosa.sync(&space, 0, vec![delete]).await.unwrap();
    let again = rosa.set(now, "again", "text", json!(big));
    assert_eq!(
        rosa.sync(&space, 0, vec![again]).await.unwrap_err(),
        (507, "space_full".to_owned())
    );
    // Another space has its own room.
    let elsewhere = rosa.set(now, "small", "n", json!(1));
    rosa.sync(&personal, 0, vec![elsewhere]).await.unwrap();
}

#[tokio::test]
async fn the_server_keeps_only_what_an_emergency_card_says_now() {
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
    let me = &household.members[0].person_id;
    let card = &lafamilia_api::emergency_card_id(me);
    let older = rosa.set(now, card, "allergies", json!("nuts"));
    let blood = rosa.set(now, card, "blood", json!("o_neg"));
    let newer = rosa.set(now, card, "allergies", json!("penicillin"));
    // Another record keeps its history: a wish list needs it.
    let list = [
        rosa.set(now, "list", "owner", json!("a")),
        rosa.set(now, "list", "owner", json!("b")),
    ];
    let mut ops = vec![older.clone(), blood.clone(), newer.clone()];
    ops.extend(list.clone());
    rosa.sync(&space, 0, ops).await.unwrap();
    let seen = rosa.sync(&space, 0, vec![]).await.unwrap();
    let mut kept = vec![blood, newer];
    kept.extend(list.clone());
    assert_eq!(seen.changes, kept);

    // An older value that arrives late is taken and not kept.
    let late = rosa.sync(&space, seen.cursor, vec![older.clone()]).await;
    assert_eq!(late.unwrap().changes, vec![]);

    let delete = Op {
        record: card.to_owned(),
        stamp: rosa.clock.tick(now),
        change: Change::Delete,
    };
    let after = rosa
        .sync(&space, seen.cursor, vec![delete.clone(), older])
        .await
        .unwrap();
    // A phone that had read the card hears of the deletion, and one that
    // starts anew never sees what the card said.
    assert_eq!(after.changes, vec![delete.clone()]);
    let mut kept = list.to_vec();
    kept.push(delete);
    let anew = rosa.sync(&space, 0, vec![]).await.unwrap();
    assert_eq!(anew.changes, kept);

    // Nobody outside the household gets a card, and a card has its fields.
    let stranger = rosa.set(now, "emergency-somebody", "note", json!("x"));
    let ignored = rosa.sync(&space, anew.cursor, vec![stranger]).await;
    assert_eq!(ignored.unwrap().changes, vec![]);
    let odd = rosa.set(now, card, "colour", json!("red"));
    assert_eq!(rosa.sync(&space, 0, vec![odd]).await.unwrap_err().0, 400);
}

#[tokio::test]
async fn what_a_card_no_longer_says_takes_no_room() {
    let (family, mut rosa) = Family::start_with_space_quota(1).await;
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
    let card = lafamilia_api::emergency_card_id(&household.members[0].person_id);
    // Forty times 60 KB would be more than the 1 MB there is.
    for n in 0..40 {
        let text = format!("{n}{}", "x".repeat(60_000));
        let op = rosa.set(family.now(), &card, "note", json!(text));
        rosa.sync(&space, u64::MAX, vec![op]).await.unwrap();
    }
}
