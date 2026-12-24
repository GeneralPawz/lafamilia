//! A family without phones: several cores against a real server, founding
//! a household, inviting each other, editing while apart and coming to the
//! same state.

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::Phone;
use lafamilia_api::{ErrorBody, SyncRequest};
use lafamilia_core::{Core, CoreError, MemberRole, RecordView, Status, SyncSummary};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};
use lafamilia_sync::Change;
use serde_json::{Value, json};

struct Family {
    provider: TestProvider,
    server: TestServer,
}

impl Family {
    /// A server whose administrator is Rosa, and Rosa's phone with a
    /// household on it.
    async fn start() -> (Self, Member) {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let family = Self { provider, server };
        let rosa = family.member("rosa", "Rosa", None).await;
        rosa.core
            .create_household("Hopper".to_owned())
            .await
            .unwrap();
        (family, rosa)
    }

    /// A person with a new phone, who connects (with the scanned
    /// invitation, if any) and signs in.
    async fn member(&self, subject: &str, name: &str, invitation: Option<&str>) -> Member {
        self.provider.set_user(TestUser::new(subject, name));
        let phone = Phone::new();
        let core = phone.start();
        let address = invitation.map_or_else(|| self.server.url.clone(), str::to_owned);
        core.connect(address).await.unwrap();
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
        Member { phone, core }
    }
}

struct Member {
    phone: Phone,
    core: Arc<Core>,
}

impl Member {
    fn space(&self) -> String {
        self.core.households().unwrap()[0].shared_space.clone()
    }

    fn set(&self, record: &str, field: &str, value: Value) {
        self.core
            .set_field(
                self.space(),
                record.to_owned(),
                field.to_owned(),
                value.to_string(),
            )
            .unwrap();
    }

    /// What the phone shows of the shared space.
    fn sees(&self) -> Vec<(String, Value)> {
        let records = self.core.records(self.space()).unwrap();
        records
            .into_iter()
            .map(|RecordView { id, fields_json }| (id, serde_json::from_str(&fields_json).unwrap()))
            .collect()
    }

    fn offline(&self, offline: bool) {
        self.phone.http.offline.store(offline, Ordering::Relaxed);
    }
}

#[tokio::test]
async fn a_scanned_invitation_brings_a_new_phone_into_the_household() {
    let (family, rosa) = Family::start().await;
    let household = rosa.core.households().unwrap().remove(0);
    assert_eq!(
        (household.name.as_str(), household.role),
        ("Hopper", MemberRole::Admin)
    );
    assert!(household.personal_space.is_some());

    let invitation = rosa
        .core
        .invite(household.id.clone(), MemberRole::Teen)
        .await
        .unwrap();
    assert_eq!(
        invitation.link,
        format!("{}/connect?invite={}", family.server.url, invitation.code)
    );

    // Grace scans the link: connecting, signing in and joining are one go.
    let grace = family
        .member("grace", "Grace", Some(&invitation.link))
        .await;
    let joined = grace.core.households().unwrap();
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].role, MemberRole::Teen);
    assert_eq!(joined[0].shared_space, household.shared_space);
    assert_ne!(joined[0].personal_space, household.personal_space);
    let names: Vec<_> = joined[0].members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Rosa", "Grace"]);

    // The invitation is used up; a typed code works the same way.
    let ada = family.member("ada", "Ada", Some(&invitation.link)).await;
    assert!(ada.core.households().unwrap().is_empty());
    let second = rosa
        .core
        .invite(household.id, MemberRole::Adult)
        .await
        .unwrap();
    assert_eq!(
        ada.core.accept_invitation(second.code).await.unwrap().role,
        MemberRole::Adult
    );
    assert!(matches!(
        grace
            .core
            .invite(joined[0].id.clone(), MemberRole::Adult)
            .await,
        Err(CoreError::Server { status: 403, .. })
    ));
}

#[tokio::test]
async fn phones_that_edit_while_apart_end_up_with_the_same_records() {
    let (family, rosa) = Family::start().await;
    let household = rosa.core.households().unwrap().remove(0);
    let invitation = rosa
        .core
        .invite(household.id, MemberRole::Adult)
        .await
        .unwrap();
    let grace = family
        .member("grace", "Grace", Some(&invitation.link))
        .await;

    // Rosa writes a task; it shows on her phone at once and on Grace's after a sync.
    rosa.set("task-1", "title", json!("Take out the bins"));
    rosa.set("task-1", "done", json!(false));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 2);
    assert_eq!(
        rosa.core.sync().await.unwrap(),
        SyncSummary {
            sent: 2,
            received: 0,
            rejected: 0
        }
    );
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    assert_eq!(
        grace.core.sync().await.unwrap(),
        SyncSummary {
            sent: 0,
            received: 2,
            rejected: 0
        }
    );
    assert_eq!(grace.sees(), rosa.sees());

    // Both lose the network and edit the same record: different fields,
    // and one field both.
    rosa.offline(true);
    grace.offline(true);
    rosa.set("task-1", "title", json!("Take out the rubbish"));
    rosa.set("task-1", "note", json!("before eight"));
    grace.set("task-1", "done", json!(true));
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    grace.set("task-1", "note", json!("the blue one too"));
    grace.set("task-2", "title", json!("Water the plants"));
    assert!(matches!(
        rosa.core.sync().await,
        Err(CoreError::Offline { .. })
    ));
    assert_eq!(
        rosa.core.waiting_edits().unwrap(),
        2,
        "nothing is lost by a failed sync"
    );
    assert_ne!(grace.sees(), rosa.sees());

    // Back online, in either order, they agree: each field has its latest edit.
    grace.offline(false);
    rosa.offline(false);
    grace.core.sync().await.unwrap();
    rosa.core.sync().await.unwrap();
    grace.core.sync().await.unwrap();
    let expected = vec![
        (
            "task-1".to_owned(),
            json!({"title": "Take out the rubbish", "done": true, "note": "the blue one too"}),
        ),
        ("task-2".to_owned(), json!({"title": "Water the plants"})),
    ];
    assert_eq!(rosa.sees(), expected);
    assert_eq!(grace.sees(), expected);

    // A deleted record is gone everywhere, and stays gone after a restart.
    grace
        .core
        .delete_record(grace.space(), "task-2".to_owned())
        .unwrap();
    grace.core.sync().await.unwrap();
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.sees().len(), 1);
    let restarted = rosa.phone.start();
    assert_eq!(restarted.records(rosa.space()).unwrap().len(), 1);
    assert_eq!(
        restarted.sync().await.unwrap(),
        SyncSummary {
            sent: 0,
            received: 0,
            rejected: 0
        }
    );
}

#[tokio::test]
async fn an_answer_that_never_arrived_costs_nothing() {
    let (_family, rosa) = Family::start().await;
    rosa.set("task-1", "title", json!("Once"));
    // Signed in and with its households known, the phone syncs: the server
    // takes the edit, but its answer is lost on the way.
    assert_eq!(
        rosa.core.sync().await.unwrap(),
        SyncSummary {
            sent: 1,
            received: 0,
            rejected: 0
        }
    );
    rosa.phone.http.lose_answers.store(true, Ordering::Relaxed);
    rosa.set("task-2", "title", json!("Twice?"));
    assert!(matches!(
        rosa.core.sync().await,
        Err(CoreError::Offline { .. })
    ));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    // Sending it again is taken as the same edit, not a second one.
    rosa.phone.http.lose_answers.store(false, Ordering::Relaxed);
    assert_eq!(
        rosa.core.sync().await.unwrap(),
        SyncSummary {
            sent: 1,
            received: 0,
            rejected: 0
        }
    );
    assert_eq!(
        rosa.core.sync().await.unwrap(),
        SyncSummary {
            sent: 0,
            received: 0,
            rejected: 0
        }
    );
    assert_eq!(rosa.sees().len(), 2);
}

#[tokio::test]
async fn a_personal_space_stays_on_its_owners_phones() {
    let (family, rosa) = Family::start().await;
    let household = rosa.core.households().unwrap().remove(0);
    let invitation = rosa
        .core
        .invite(household.id, MemberRole::Adult)
        .await
        .unwrap();
    let grace = family
        .member("grace", "Grace", Some(&invitation.link))
        .await;

    let own = household.personal_space.unwrap();
    rosa.core
        .set_field(
            own.clone(),
            "diary-1".to_owned(),
            "text".to_owned(),
            json!("mine").to_string(),
        )
        .unwrap();
    rosa.core.sync().await.unwrap();
    grace.core.sync().await.unwrap();
    assert!(grace.core.records(own.clone()).unwrap().is_empty());
    assert!(grace.sees().is_empty());

    // Signing out takes the family's data off the phone.
    rosa.core.sign_out().await.unwrap();
    assert!(rosa.core.records(own).unwrap().is_empty());
    assert!(rosa.core.households().unwrap().is_empty());
    assert!(matches!(
        rosa.core.status().unwrap(),
        Status::SignedOut { .. }
    ));
}

#[tokio::test]
async fn what_is_not_a_value_or_a_name_is_refused() {
    let (_family, rosa) = Family::start().await;
    let space = rosa.space();
    let set = |record: &str, field: &str, value: &str| {
        rosa.core.set_field(
            space.clone(),
            record.to_owned(),
            field.to_owned(),
            value.to_owned(),
        )
    };
    assert!(matches!(
        set("r", "f", "not json"),
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(set("", "f", "1"), Err(CoreError::Invalid { .. })));
    assert!(matches!(
        set("r", &"x".repeat(65), "1"),
        Err(CoreError::Invalid { .. })
    ));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    let (a, b) = (
        rosa.core.new_record_id().unwrap(),
        rosa.core.new_record_id().unwrap(),
    );
    assert_eq!(a.len(), 32);
    assert_ne!(a, b);
}

impl Family {
    /// Rosa's household and a second person who joined it with `role`.
    async fn with_member(&self, rosa: &Member, role: MemberRole) -> Member {
        let household = rosa.core.households().unwrap().remove(0);
        let invitation = rosa.core.invite(household.id, role).await.unwrap();
        self.member("grace", "Grace", Some(&invitation.link)).await
    }

    /// Changes a person's role behind the app's back, as an admin would.
    async fn set_role(&self, subject: &str, role: &str) {
        let (subject, role) = (subject.to_owned(), role.to_owned());
        self.server
            .state
            .db
            .call(move |conn| {
                conn.execute(
                    "UPDATE members SET role = ?2 WHERE person_id IN
                     (SELECT person_id FROM identities WHERE subject = ?1)",
                    [subject, role],
                )
            })
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn a_guests_edit_is_taken_back_and_a_promoted_member_can_edit() {
    let (family, rosa) = Family::start().await;
    let grace = family.with_member(&rosa, MemberRole::Guest).await;
    rosa.set("task-1", "title", json!("Take out the bins"));
    rosa.core.sync().await.unwrap();
    grace.core.sync().await.unwrap();

    // A guest's edits show at once, and the server will not take them.
    grace.set("task-1", "title", json!("Mine now"));
    grace.set("task-2", "title", json!("A task of a guest"));
    assert_eq!(grace.sees().len(), 2);
    let summary = grace.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (0, 2));
    assert_eq!(grace.core.waiting_edits().unwrap(), 0);
    assert_eq!(
        grace.sees(),
        [("task-1".to_owned(), json!({"title": "Take out the bins"}))]
    );
    // Nothing is left to try again.
    let summary = grace.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (0, 0));
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.sees(), grace.sees());

    // Once promoted, the same person's edits go through.
    family.set_role("grace", "adult").await;
    grace.set("task-2", "title", json!("A task of an adult"));
    let summary = grace.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (1, 0));
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.sees(), grace.sees());
    assert_eq!(rosa.sees().len(), 2);
}

#[tokio::test]
async fn good_edits_behind_one_the_server_refuses_still_arrive() {
    let (family, rosa) = Family::start().await;
    let grace = family.with_member(&rosa, MemberRole::Adult).await;
    rosa.set("task-1", "title", json!("fine"));
    rosa.core.sync().await.unwrap();

    // One edit is too large for the server; the others are not.
    rosa.set("task-2", "title", json!("before"));
    rosa.set("task-1", "title", json!("x".repeat(70_000)));
    rosa.set("task-3", "title", json!("behind"));
    rosa.set("task-4", "title", json!("further behind"));
    rosa.set("task-5", "title", json!("last"));
    let summary = rosa.core.sync().await.unwrap();
    assert_eq!((summary.sent, summary.rejected), (4, 1));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);

    grace.core.sync().await.unwrap();
    assert_eq!(grace.sees().len(), 5);
    assert_eq!(rosa.sees(), grace.sees());
    // The record the refused edit was for is what the server has.
    assert_eq!(grace.sees()[0].1, json!({"title": "fine"}));
}

#[tokio::test]
async fn the_live_request_opens_the_servers_stream() {
    let (family, rosa) = Family::start().await;
    let request = rosa.core.live_request().await.unwrap();
    assert_eq!(request.method, "GET");
    assert_eq!(request.url, format!("{}/v1/live", family.server.url));
    assert!(request.body.is_none());
    let header = |name: &str| {
        request
            .headers
            .iter()
            .find(|header| header.name == name)
            .map(|header| header.value.clone())
    };
    assert_eq!(header("Accept").as_deref(), Some("text/event-stream"));

    let mut builder = reqwest::Client::new().get(&request.url);
    for h in &request.headers {
        builder = builder.header(&h.name, &h.value);
    }
    let mut stream = builder.send().await.unwrap();
    assert_eq!(stream.status(), 200);
    let first = stream.chunk().await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&first).contains("event: hello"));

    // Not signed in: no request.
    rosa.core.sign_out().await.unwrap();
    assert!(matches!(
        rosa.core.live_request().await,
        Err(CoreError::SignInRequired)
    ));
}

const DAY: i64 = 86_400;

#[tokio::test]
async fn a_phone_whose_clock_is_a_day_ahead_loses_nothing() {
    let (family, rosa) = Family::start().await;
    let grace = family.with_member(&rosa, MemberRole::Adult).await;
    // Seen from the server, both phones are a day ahead.
    family.server.state.clock.advance(-DAY);
    rosa.set("task-1", "title", json!("first"));
    rosa.set("task-1", "title", json!("second"));
    rosa.set("task-2", "title", json!("x".repeat(70_000)));
    rosa.set("task-3", "title", json!("third"));
    let summary = rosa.core.sync().await.unwrap();
    // Only what the server can never take is given up.
    assert_eq!((summary.sent, summary.rejected), (3, 1));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    grace.core.sync().await.unwrap();
    assert_eq!(rosa.sees(), grace.sees());
    assert_eq!(grace.sees()[0].1, json!({"title": "second"}));

    // From here on it knows better, and its edits win over older ones.
    grace.set("task-1", "title", json!("graces"));
    grace.core.sync().await.unwrap();
    rosa.core.sync().await.unwrap();
    rosa.set("task-1", "title", json!("rosas"));
    assert_eq!(rosa.core.sync().await.unwrap().rejected, 0);
    grace.core.sync().await.unwrap();
    assert_eq!(grace.sees()[0].1, json!({"title": "rosas"}));

    // The clock is put right: nothing changes for the person.
    family.server.state.clock.advance(DAY);
    rosa.core.sync().await.unwrap();
    rosa.set("task-1", "title", json!("later"));
    assert_eq!(rosa.core.sync().await.unwrap().rejected, 0);
    grace.core.sync().await.unwrap();
    assert_eq!(grace.sees()[0].1, json!({"title": "later"}));
}

#[tokio::test]
async fn a_clock_that_was_ahead_once_does_not_hold_later_edits_back() {
    let (_family, rosa) = Family::start().await;
    // What an edit leaves behind that was made while the phone's clock was a
    // day ahead. The clock is right again now.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let ahead = lafamilia_sync::Stamp {
        millis: now + DAY as u64 * 1000,
        counter: 0,
        device: 1,
    };
    rusqlite::Connection::open(rosa.phone.dir.path().join("app.db"))
        .unwrap()
        .execute(
            "INSERT INTO kv (key, value) VALUES ('clock', ?1)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [ahead.to_string()],
        )
        .unwrap();
    for n in 0..3 {
        rosa.set("task-1", "title", json!(format!("title {n}")));
        let summary = rosa.core.sync().await.unwrap();
        assert_eq!((summary.sent, summary.rejected), (1, 0));
    }
    assert_eq!(rosa.sees()[0].1, json!({"title": "title 2"}));
}

/// Makes the server answer 507 to a request that sets something in `space`,
/// the way a space over its quota does. Deletions and reading go through.
fn full(phone: &Phone, space: String) {
    phone.http.tamper(move |request, mut response| {
        let sets = request.url.ends_with("/v1/sync")
            && request.body.as_ref().is_some_and(|body| {
                serde_json::from_slice::<SyncRequest>(body).is_ok_and(|asked| {
                    asked.space == space
                        && asked
                            .ops
                            .iter()
                            .any(|op| matches!(op.change, Change::Set { .. }))
                })
            });
        if sets {
            response.status = 507;
            response.body = serde_json::to_vec(&ErrorBody {
                code: "space_full".to_owned(),
                reason: "this space is full".to_owned(),
            })
            .unwrap();
        }
        response
    });
}

#[tokio::test]
async fn a_space_that_is_full_keeps_the_edits_says_so_and_still_receives() {
    let (family, rosa) = Family::start().await;
    let grace = family.with_member(&rosa, MemberRole::Adult).await;
    rosa.set("task-1", "title", json!("old"));
    rosa.core.sync().await.unwrap();
    grace.core.sync().await.unwrap();

    full(&rosa.phone, rosa.space());
    rosa.set("task-2", "title", json!("waits"));
    rosa.core
        .delete_record(rosa.space(), "task-1".to_owned())
        .unwrap();
    grace.set("task-3", "title", json!("from grace"));
    grace.core.sync().await.unwrap();

    match rosa.core.sync().await {
        Err(CoreError::Server {
            status: 507, code, ..
        }) => assert_eq!(code, "space_full"),
        other => panic!("{other:?}"),
    }
    // The edit that sets waits, the deletion went through, and what Grace
    // did arrived all the same.
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
    assert!(rosa.sees().iter().any(|(id, _)| id == "task-2"));
    assert!(rosa.sees().iter().any(|(id, _)| id == "task-3"));
    grace.core.sync().await.unwrap();
    assert!(!grace.sees().iter().any(|(id, _)| id == "task-1"));

    // Once there is room, it is sent.
    rosa.phone.http.honest();
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    grace.core.sync().await.unwrap();
    assert!(grace.sees().iter().any(|(id, _)| id == "task-2"));
}

#[tokio::test]
async fn a_space_that_fails_does_not_keep_the_next_one_from_being_synced() {
    let (_family, rosa) = Family::start().await;
    let household = rosa.core.households().unwrap().remove(0);
    let own = household.personal_space.unwrap();
    rosa.core
        .set_field(
            own.clone(),
            "diary-1".to_owned(),
            "text".to_owned(),
            json!("mine").to_string(),
        )
        .unwrap();
    rosa.set("task-1", "title", json!("stuck"));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 2);

    // The shared space comes first, and fails.
    full(&rosa.phone, rosa.space());
    assert!(matches!(
        rosa.core.sync().await,
        Err(CoreError::Server { status: 507, .. })
    ));
    // The personal space was sent all the same.
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);
}
