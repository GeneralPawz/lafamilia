//! A family without phones: several cores against a real server, founding
//! a household, inviting each other, editing while apart and coming to the
//! same state.

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::Phone;
use lafamilia_core::{Core, CoreError, MemberRole, RecordView, Status, SyncSummary};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};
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
            received: 0
        }
    );
    assert_eq!(rosa.core.waiting_edits().unwrap(), 0);
    assert_eq!(
        grace.core.sync().await.unwrap(),
        SyncSummary {
            sent: 0,
            received: 2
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
            received: 0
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
            received: 0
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
            received: 0
        }
    );
    assert_eq!(
        rosa.core.sync().await.unwrap(),
        SyncSummary {
            sent: 0,
            received: 0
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
