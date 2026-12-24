//! Looking after a household over real HTTP: renaming it, giving members
//! other roles, removing them and leaving, and the open invitations.

use std::time::Duration;

use lafamilia_api::{
    AcceptInvitation, ChangeRole, ErrorBody, Household, Households, Invitation, Me, NewFeed,
    NewHousehold, NewInvitation, OpenInvitations, RenameHousehold, Role, SpaceKind, SyncRequest,
    SyncResponse, family_paths,
};
use lafamilia_server::testing::{TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Clock, Op};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

type Refusal = (u16, String);

struct Device {
    http: reqwest::Client,
    server: String,
    token: String,
    clock: Clock,
    person: String,
}

async fn answer<T: DeserializeOwned>(response: reqwest::Response) -> Result<T, Refusal> {
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    if (200..300).contains(&status) {
        Ok(serde_json::from_str(&text).unwrap_or_else(|_| panic!("unexpected body {text}")))
    } else {
        Err((
            status,
            serde_json::from_str::<ErrorBody>(&text)
                .map(|e| e.code)
                .unwrap_or(text),
        ))
    }
}

impl Device {
    async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, Refusal> {
        let response = self
            .http
            .post(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .unwrap();
        answer(response).await
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, Refusal> {
        let response = self
            .http
            .get(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        answer(response).await
    }

    /// Status and error code of a `DELETE`; the code is empty on success.
    async fn delete(&self, path: &str) -> (u16, String) {
        let response = self
            .http
            .delete(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let code = serde_json::from_str::<ErrorBody>(&text).map_or_else(|_| text, |e| e.code);
        (status, code)
    }

    async fn households(&self) -> Vec<Household> {
        self.get::<Households>(family_paths::HOUSEHOLDS)
            .await
            .unwrap()
            .households
    }

    async fn rename(&self, household: &str, name: &str) -> Result<Household, Refusal> {
        self.post(
            &format!("{}/{household}", family_paths::HOUSEHOLDS),
            &RenameHousehold {
                name: name.to_owned(),
            },
        )
        .await
    }

    async fn set_role(
        &self,
        household: &str,
        person: &str,
        role: Role,
    ) -> Result<Household, Refusal> {
        self.post(&member_path(household, person), &ChangeRole { role })
            .await
    }

    async fn remove(&self, household: &str, person: &str) -> (u16, String) {
        self.delete(&member_path(household, person)).await
    }

    async fn invite(&self, household: &str, role: Role) -> Result<Invitation, Refusal> {
        self.post(&invitations_path(household), &NewInvitation { role })
            .await
    }

    async fn accept(&self, code: &str) -> Result<Household, Refusal> {
        self.post(
            family_paths::ACCEPT_INVITATION,
            &AcceptInvitation {
                code: code.to_owned(),
            },
        )
        .await
    }

    async fn open_invitations(&self, household: &str) -> Result<OpenInvitations, Refusal> {
        self.get(&invitations_path(household)).await
    }

    /// An edit of this device, made at `now`.
    async fn write(
        &mut self,
        space: &str,
        now: u64,
        record: &str,
        value: &str,
    ) -> Result<SyncResponse, Refusal> {
        let op = Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Set {
                field: "title".to_owned(),
                value: json!(value),
            },
        };
        self.sync(space, vec![op]).await
    }

    async fn sync(&self, space: &str, ops: Vec<Op>) -> Result<SyncResponse, Refusal> {
        self.post(
            family_paths::SYNC,
            &SyncRequest {
                space: space.to_owned(),
                cursor: 0,
                ops,
            },
        )
        .await
    }

    /// An open `GET /v1/live`, which has said hello.
    async fn live(&self) -> reqwest::Response {
        let mut response = self
            .http
            .get(format!("{}{}", self.server, family_paths::LIVE))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let hello = response.chunk().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&hello).contains("event: hello"));
        response
    }
}

fn member_path(household: &str, person: &str) -> String {
    format!(
        "{}/{household}{}/{person}",
        family_paths::HOUSEHOLDS,
        family_paths::MEMBERS_SUFFIX
    )
}

fn invitations_path(household: &str) -> String {
    format!(
        "{}/{household}{}",
        family_paths::HOUSEHOLDS,
        family_paths::INVITATIONS_SUFFIX
    )
}

/// The next event of a stream, or `None` when nothing comes soon.
async fn event(live: &mut reqwest::Response) -> Option<String> {
    loop {
        match tokio::time::timeout(Duration::from_secs(5), live.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                let text = String::from_utf8_lossy(&chunk).into_owned();
                if text.contains("event:") {
                    return Some(text);
                }
            }
            _ => return None,
        }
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
        let mut device = Device {
            http: reqwest::Client::new(),
            server: self.server.url.clone(),
            token: self.server.access_token().await,
            clock: Clock::new(self.next_device),
            person: String::new(),
        };
        let me: Me = device.get("/v1/me").await.unwrap();
        device.person = me.person_id;
        device
    }

    fn now(&self) -> u64 {
        self.server.state.clock.now() as u64 * 1000
    }

    async fn household(&self, rosa: &Device) -> Household {
        rosa.post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Hopper".to_owned(),
            },
        )
        .await
        .unwrap()
    }

    /// Somebody who joins the household with the given role.
    async fn join(
        &mut self,
        rosa: &Device,
        household: &Household,
        subject: &str,
        role: Role,
    ) -> Device {
        let other = self.device(subject, subject).await;
        let invitation = rosa.invite(&household.id, role).await.unwrap();
        other.accept(&invitation.code).await.unwrap();
        other
    }
}

fn space_of(household: &Household, kind: SpaceKind) -> String {
    household
        .spaces
        .iter()
        .find(|space| space.kind == kind)
        .unwrap()
        .id
        .clone()
}

fn roles(household: &Household) -> Vec<(String, Role)> {
    household
        .members
        .iter()
        .map(|m| (m.name.clone(), m.role))
        .collect()
}

#[tokio::test]
async fn an_admin_renames_the_household_and_nobody_else_does() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let ada = family.join(&rosa, &household, "ada", Role::Adult).await;
    let outsider = family.device("mallory", "Mallory").await;

    let renamed = rosa.rename(&household.id, "  Lovelace  ").await.unwrap();
    assert_eq!(renamed.name, "Lovelace");
    assert_eq!(ada.households().await[0].name, "Lovelace");

    assert_eq!(
        ada.rename(&household.id, "Mine").await.unwrap_err(),
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        outsider.rename(&household.id, "Mine").await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    assert_eq!(
        rosa.rename(&household.id, "  ").await.unwrap_err(),
        (400, "invalid_name".to_owned())
    );
    assert_eq!(rosa.households().await[0].name, "Lovelace");
}

#[tokio::test]
async fn a_role_change_counts_for_the_very_next_request() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let shared = space_of(&household, SpaceKind::Household);
    let mut ada = family.join(&rosa, &household, "ada", Role::Adult).await;
    let now = family.now();

    ada.write(&shared, now, "r1", "one").await.unwrap();
    let changed = rosa
        .set_role(&household.id, &ada.person, Role::Guest)
        .await
        .unwrap();
    assert!(roles(&changed).contains(&("ada".to_owned(), Role::Guest)));
    assert_eq!(
        ada.write(&shared, now, "r2", "two").await.unwrap_err(),
        (403, "forbidden".to_owned())
    );
    assert_eq!(ada.households().await[0].role, Role::Guest);

    rosa.set_role(&household.id, &ada.person, Role::Adult)
        .await
        .unwrap();
    ada.write(&shared, now, "r2", "two").await.unwrap();
}

#[tokio::test]
async fn only_an_admin_changes_roles_and_only_of_members() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let ada = family.join(&rosa, &household, "ada", Role::Adult).await;
    let grace = family.join(&rosa, &household, "grace", Role::Teen).await;
    let outsider = family.device("mallory", "Mallory").await;

    assert_eq!(
        ada.set_role(&household.id, &grace.person, Role::Admin)
            .await
            .unwrap_err(),
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        ada.set_role(&household.id, &ada.person, Role::Admin)
            .await
            .unwrap_err(),
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        outsider
            .set_role(&household.id, &grace.person, Role::Guest)
            .await
            .unwrap_err(),
        (404, "not_found".to_owned())
    );
    assert_eq!(
        rosa.set_role(&household.id, &outsider.person, Role::Guest)
            .await
            .unwrap_err(),
        (404, "not_found".to_owned())
    );
    let unchanged = rosa.households().await.remove(0);
    assert_eq!(
        roles(&unchanged),
        [
            ("Rosa".to_owned(), Role::Admin),
            ("ada".to_owned(), Role::Adult),
            ("grace".to_owned(), Role::Teen)
        ]
    );
}

#[tokio::test]
async fn the_last_admin_cannot_be_demoted_but_one_of_two_can() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let ada = family.join(&rosa, &household, "ada", Role::Admin).await;

    rosa.set_role(&household.id, &rosa.person, Role::Adult)
        .await
        .unwrap();
    assert_eq!(
        ada.set_role(&household.id, &ada.person, Role::Guest)
            .await
            .unwrap_err(),
        (409, "last_admin".to_owned())
    );
    assert_eq!(ada.households().await[0].role, Role::Admin);
    // Staying an admin is no demotion.
    ada.set_role(&household.id, &ada.person, Role::Admin)
        .await
        .unwrap();
}

#[tokio::test]
async fn an_admin_removes_a_member_who_loses_their_space_and_their_links() {
    let (mut family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let shared = space_of(&household, SpaceKind::Household);
    let mut ada = family.join(&rosa, &household, "ada", Role::Admin).await;
    let ada_household = ada.households().await.remove(0);
    let own = space_of(&ada_household, SpaceKind::Personal);
    let now = family.now();
    ada.write(&shared, now, "shared-note", "kept")
        .await
        .unwrap();
    ada.write(&own, now, "own-note", "private").await.unwrap();
    let feed: lafamilia_api::Feed = ada
        .post(
            &format!("/v1/spaces/{shared}/feeds"),
            &NewFeed {
                name: "Ada".to_owned(),
                person: None,
                tasks: false,
            },
        )
        .await
        .unwrap();
    let url = feed.url.unwrap();
    assert_eq!(reqwest::get(&url).await.unwrap().status(), 200);
    let unused = ada.invite(&household.id, Role::Guest).await.unwrap();
    let share_person = ada.person.clone();
    let share_space = shared.clone();
    family
        .server
        .state
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO wish_shares (id, space_id, list_id, person_id, digest, created_at)
                 VALUES ('s1', ?1, 'list', ?2, x'0102', 0)",
                [&share_space, &share_person],
            )
        })
        .await
        .unwrap();
    let mut ada_live = ada.live().await;

    // Only an admin removes somebody else.
    let grace = family.join(&rosa, &household, "grace", Role::Adult).await;
    assert_eq!(
        grace.remove(&household.id, &ada.person).await,
        (403, "forbidden".to_owned())
    );
    assert_eq!(
        rosa.remove(&household.id, &ada.person).await.0,
        204,
        "an admin removes a member"
    );

    // The removed person's devices hear of it, and are shut out.
    let heard = event(&mut ada_live).await.expect("a household event");
    assert!(heard.contains("event: household") && heard.contains(&household.id));
    assert!(ada.households().await.is_empty());
    assert_eq!(
        ada.sync(&shared, vec![]).await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    assert_eq!(
        ada.sync(&own, vec![]).await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    // Their personal space is gone for good; what they wrote into the
    // shared one stays.
    let seen = rosa.sync(&shared, vec![]).await.unwrap();
    assert!(seen.changes.iter().any(|op| op.record == "shared-note"));
    let now = family.now();
    rosa.write(&shared, now, "after", "x").await.unwrap();
    let spaces = family
        .server
        .state
        .db
        .call(move |conn| conn.query_row("SELECT count(*) FROM spaces", [], |r| r.get::<_, i64>(0)))
        .await
        .unwrap();
    assert_eq!(
        spaces,
        1 + 2,
        "the shared space and a personal one each for Rosa and Grace"
    );

    // Links they made are gone, and would stay so if they came back.
    assert_eq!(reqwest::get(&url).await.unwrap().status(), 404);
    let left = family
        .server
        .state
        .db
        .call(|conn| {
            Ok((
                conn.query_row("SELECT count(*) FROM feeds", [], |r| r.get::<_, i64>(0))?,
                conn.query_row("SELECT count(*) FROM wish_shares", [], |r| {
                    r.get::<_, i64>(0)
                })?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(left, (0, 0));
    assert_eq!(
        family
            .join_with(&rosa, &household, &unused.code)
            .await
            .unwrap_err(),
        (400, "invalid_invitation".to_owned())
    );
    let others = rosa.households().await.remove(0);
    assert_eq!(others.members.len(), 2);
}

impl Family {
    /// Somebody new tries a code.
    async fn join_with(
        &mut self,
        _rosa: &Device,
        _household: &Household,
        code: &str,
    ) -> Result<Household, Refusal> {
        let other = self.device("newcomer", "Newcomer").await;
        other.accept(code).await
    }
}

#[tokio::test]
async fn anybody_may_leave_and_the_others_hear_of_it() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let ada = family.join(&rosa, &household, "ada", Role::Child).await;
    let mut rosa_live = rosa.live().await;

    assert_eq!(ada.remove(&household.id, &ada.person).await.0, 204);
    assert!(ada.households().await.is_empty());
    let heard = event(&mut rosa_live).await.expect("a household event");
    assert!(heard.contains("event: household"));
    assert_eq!(rosa.households().await[0].members.len(), 1);
    // Leaving twice, and leaving what one never belonged to.
    assert_eq!(
        ada.remove(&household.id, &ada.person).await,
        (404, "not_found".to_owned())
    );
}

#[tokio::test]
async fn the_last_admin_stays_while_others_are_there_and_the_last_member_closes_the_household() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let shared = space_of(&household, SpaceKind::Household);
    let ada = family.join(&rosa, &household, "ada", Role::Adult).await;
    let mut rosa = rosa;
    let now = family.now();
    rosa.write(&shared, now, "r1", "x").await.unwrap();

    assert_eq!(
        rosa.remove(&household.id, &rosa.person).await,
        (409, "last_admin".to_owned())
    );
    assert_eq!(rosa.households().await.len(), 1);

    assert_eq!(ada.remove(&household.id, &ada.person).await.0, 204);
    assert_eq!(rosa.remove(&household.id, &rosa.person).await.0, 204);
    assert!(rosa.households().await.is_empty());
    let left = family
        .server
        .state
        .db
        .call(|conn| {
            Ok((
                conn.query_row("SELECT count(*) FROM households", [], |r| {
                    r.get::<_, i64>(0)
                })?,
                conn.query_row("SELECT count(*) FROM spaces", [], |r| r.get::<_, i64>(0))?,
                conn.query_row("SELECT count(*) FROM changes", [], |r| r.get::<_, i64>(0))?,
            ))
        })
        .await
        .unwrap();
    assert_eq!(left, (0, 0, 0));
}

#[tokio::test]
async fn an_admin_sees_the_open_invitations_without_codes_and_withdraws_one() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let ada = family.join(&rosa, &household, "ada", Role::Adult).await;
    let other = family.household(&rosa).await;
    let first = rosa.invite(&household.id, Role::Guest).await.unwrap();
    let second = rosa.invite(&household.id, Role::Teen).await.unwrap();
    rosa.invite(&other.id, Role::Adult).await.unwrap();

    let listed = rosa.open_invitations(&household.id).await.unwrap();
    assert_eq!(
        listed
            .invitations
            .iter()
            .map(|i| i.role)
            .collect::<Vec<_>>(),
        [Role::Guest, Role::Teen],
        "the used one is not open, the other household's is not here"
    );
    let open = &listed.invitations[0];
    assert_eq!(
        (open.created_by.as_str(), open.created_by_name.as_str()),
        (rosa.person.as_str(), "Rosa")
    );
    assert_eq!(
        open.expires_ms - open.created_ms,
        lafamilia_server::family::INVITATION_SECONDS * 1000
    );
    let raw = serde_json::to_string(&listed).unwrap();
    assert!(!raw.contains(&first.code) && !raw.contains(&second.code));

    // Only an admin sees or withdraws them.
    assert_eq!(
        ada.open_invitations(&household.id).await.unwrap_err(),
        (403, "forbidden".to_owned())
    );
    let path = format!("{}/{}", invitations_path(&household.id), open.id);
    assert_eq!(ada.delete(&path).await, (403, "forbidden".to_owned()));
    assert_eq!(
        ada.open_invitations(&other.id).await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    // An invitation is named under its own household only.
    let foreign = format!("{}/{}", invitations_path(&other.id), open.id);
    assert_eq!(rosa.delete(&foreign).await, (404, "not_found".to_owned()));

    assert_eq!(rosa.delete(&path).await.0, 204);
    assert_eq!(rosa.delete(&path).await, (404, "not_found".to_owned()));
    let rest = rosa.open_invitations(&household.id).await.unwrap();
    assert_eq!(rest.invitations.len(), 1);
    assert_eq!(rest.invitations[0].role, Role::Teen);
    let late = family.device("late", "Late").await;
    assert_eq!(
        late.accept(&first.code).await.unwrap_err(),
        (400, "invalid_invitation".to_owned())
    );
    late.accept(&second.code).await.unwrap();
    assert!(
        rosa.open_invitations(&household.id)
            .await
            .unwrap()
            .invitations
            .is_empty()
    );
}

#[tokio::test]
async fn an_expired_invitation_is_no_longer_open() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    rosa.invite(&household.id, Role::Guest).await.unwrap();
    assert_eq!(
        rosa.open_invitations(&household.id)
            .await
            .unwrap()
            .invitations
            .len(),
        1
    );
    family
        .server
        .state
        .clock
        .advance(lafamilia_server::family::INVITATION_SECONDS + 1);
    let rosa = Device {
        token: family.server.access_token().await,
        ..rosa
    };
    assert!(
        rosa.open_invitations(&household.id)
            .await
            .unwrap()
            .invitations
            .is_empty()
    );
}

#[tokio::test]
async fn an_invitation_stops_working_when_its_maker_is_no_longer_an_admin() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let mallory = family.join(&rosa, &household, "mallory", Role::Admin).await;
    let kept = mallory.invite(&household.id, Role::Admin).await.unwrap();
    assert_eq!(
        rosa.open_invitations(&household.id)
            .await
            .unwrap()
            .invitations
            .len(),
        1
    );
    rosa.set_role(&household.id, &mallory.person, Role::Guest)
        .await
        .unwrap();

    // It is left out of the list and answered like an unknown one.
    assert!(
        rosa.open_invitations(&household.id)
            .await
            .unwrap()
            .invitations
            .is_empty()
    );
    let friend = family.device("friend", "Friend").await;
    assert_eq!(
        friend.accept(&kept.code).await.unwrap_err(),
        (400, "invalid_invitation".to_owned())
    );
    assert!(friend.households().await.is_empty());
}

/// A copy of the server's data as a backup archive.
fn archive_of(family: &Family) -> Vec<u8> {
    let mut archive = Vec::new();
    let now = family.server.state.clock.now();
    lafamilia_server::backup::write(family.server.data_dir(), &mut archive, now).unwrap();
    archive
}

fn signed_in(family: &Family, data: &std::path::Path, device: &Device) -> bool {
    let conn = lafamilia_server::admin::open(data).unwrap();
    let digest = lafamilia_server::secrets::digest(&device.token);
    lafamilia_server::store::caller(
        &conn,
        &digest,
        family.server.state.clock.now(),
        &family.server.state.config.sessions,
    )
    .unwrap()
    .is_some()
}

#[tokio::test]
async fn a_restore_ends_every_sign_in_and_unused_invitation_unless_told_to_keep_them() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    rosa.invite(&household.id, Role::Guest).await.unwrap();
    let archive = archive_of(&family);
    // The sign-in is ended after the backup was made.
    let mut conn = lafamilia_server::admin::open(family.server.data_dir()).unwrap();
    assert!(lafamilia_server::admin::sign_out(&mut conn, &rosa.person).unwrap() > 0);
    let now = family.server.state.clock.now();

    let elsewhere = tempfile::tempdir().unwrap();
    let restored =
        lafamilia_server::backup::restore(elsewhere.path(), archive.as_slice(), false, now)
            .unwrap();
    assert!(restored.sign_ins_ended);
    assert!(!signed_in(&family, elsewhere.path(), &rosa));
    let conn = lafamilia_server::admin::open(elsewhere.path()).unwrap();
    let count = |table: &str| -> i64 {
        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
            row.get(0)
        })
        .unwrap()
    };
    for table in [
        "grants",
        "auth_codes",
        "pending_logins",
        "pending_consents",
        "push_targets",
    ] {
        assert_eq!(count(table), 0, "{table}");
    }
    assert_eq!(count("invitations"), 0);
    // What is not a sign-in stays.
    assert_eq!(count("households"), 1);
    assert_eq!(count("people"), 1);

    // Moving a server keeps what the backup holds: the sign-in was still
    // open when it was made.
    let kept = tempfile::tempdir().unwrap();
    let restored =
        lafamilia_server::backup::restore_with(kept.path(), archive.as_slice(), false, now, true)
            .unwrap();
    assert!(!restored.sign_ins_ended);
    assert!(signed_in(&family, kept.path(), &rosa));
    let conn = lafamilia_server::admin::open(kept.path()).unwrap();
    let invitations: i64 = conn
        .query_row("SELECT count(*) FROM invitations", [], |row| row.get(0))
        .unwrap();
    assert_eq!(invitations, 1);
}
