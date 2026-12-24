//! Looking after a household from the phones: renaming it, roles, removing
//! members and leaving, the open invitations, and what a phone keeps of a
//! household it no longer belongs to.

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;

use common::Phone;
use lafamilia_core::{Core, CoreError, HouseholdInfo, MemberRole};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};
use serde_json::json;

struct Family {
    provider: TestProvider,
    server: TestServer,
}

struct Member {
    phone: Phone,
    core: Arc<Core>,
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

    /// Somebody who joins Rosa's household with the given role.
    async fn join(&self, rosa: &Member, name: &str, role: MemberRole) -> Member {
        let household = rosa.household();
        let invitation = rosa.core.invite(household.id, role).await.unwrap();
        self.member(&name.to_lowercase(), name, Some(&invitation.link))
            .await
    }
}

impl Member {
    fn household(&self) -> HouseholdInfo {
        self.core.households().unwrap().remove(0)
    }

    fn person(&self, name: &str) -> String {
        self.household()
            .members
            .iter()
            .find(|m| m.name == name)
            .unwrap()
            .person_id
            .clone()
    }

    fn write(&self, space: &str, record: &str) {
        self.core
            .set_field(
                space.to_owned(),
                record.to_owned(),
                "title".to_owned(),
                json!(record).to_string(),
            )
            .unwrap();
    }

    fn records(&self, space: &str) -> usize {
        self.core.records(space.to_owned()).unwrap().len()
    }

    fn offline(&self, offline: bool) {
        self.phone.http.offline.store(offline, Ordering::Relaxed);
    }
}

fn server_refusal(error: CoreError) -> (u16, String) {
    match error {
        CoreError::Server { status, code, .. } => (status, code),
        other => panic!("not a refusal of the server: {other}"),
    }
}

#[tokio::test]
async fn an_admin_renames_the_household_and_changes_a_role_from_the_phone() {
    let (family, rosa) = Family::start().await;
    let grace = family.join(&rosa, "Grace", MemberRole::Adult).await;
    let id = rosa.household().id;

    let households = rosa
        .core
        .rename_household(id.clone(), "Lovelace".to_owned())
        .await
        .unwrap();
    assert_eq!(households[0].name, "Lovelace");
    let households = rosa
        .core
        .set_role(id.clone(), rosa.person("Grace"), MemberRole::Guest)
        .await
        .unwrap();
    assert!(
        households[0]
            .members
            .iter()
            .any(|m| m.name == "Grace" && m.role == MemberRole::Guest)
    );
    grace.core.refresh_households().await.unwrap();
    assert_eq!(grace.household().name, "Lovelace");
    assert_eq!(grace.household().role, MemberRole::Guest);

    // A guest does not rename, and nobody gives a stranger a role.
    let refused = grace
        .core
        .rename_household(id.clone(), "Mine".to_owned())
        .await
        .unwrap_err();
    assert_eq!(server_refusal(refused), (403, "forbidden".to_owned()));
    let refused = rosa
        .core
        .set_role(id, "nobody".to_owned(), MemberRole::Guest)
        .await
        .unwrap_err();
    assert_eq!(server_refusal(refused), (404, "not_found".to_owned()));
}

#[tokio::test]
async fn the_last_admin_is_told_why_they_cannot_leave() {
    let (family, rosa) = Family::start().await;
    let _grace = family.join(&rosa, "Grace", MemberRole::Adult).await;
    let id = rosa.household().id;

    let refused = rosa.core.leave_household(id.clone()).await.unwrap_err();
    assert_eq!(server_refusal(refused), (409, "last_admin".to_owned()));
    let refused = rosa
        .core
        .set_role(id.clone(), rosa.person("Rosa"), MemberRole::Adult)
        .await
        .unwrap_err();
    assert_eq!(server_refusal(refused), (409, "last_admin".to_owned()));
    let refused = rosa
        .core
        .remove_member(id, rosa.person("Rosa"), false)
        .await
        .unwrap_err();
    assert_eq!(server_refusal(refused), (409, "last_admin".to_owned()));
    // Nothing was forgotten on the way.
    rosa.core.refresh_households().await.unwrap();
    assert_eq!(rosa.household().members.len(), 2);
}

#[tokio::test]
async fn open_invitations_are_listed_and_withdrawn_from_the_phone() {
    let (family, rosa) = Family::start().await;
    let id = rosa.household().id;
    let kept = rosa
        .core
        .invite(id.clone(), MemberRole::Teen)
        .await
        .unwrap();
    let taken_back = rosa
        .core
        .invite(id.clone(), MemberRole::Guest)
        .await
        .unwrap();

    let open = rosa.core.invitations(id.clone()).await.unwrap();
    assert_eq!(
        open.iter().map(|i| i.role).collect::<Vec<_>>(),
        [MemberRole::Teen, MemberRole::Guest]
    );
    assert_eq!(open[0].created_by_name, "Rosa");
    assert!(open[0].expires_ms > open[0].created_ms);

    rosa.core
        .withdraw_invitation(id.clone(), open[1].id.clone())
        .await
        .unwrap();
    assert_eq!(rosa.core.invitations(id.clone()).await.unwrap().len(), 1);
    let ada = family.member("ada", "Ada", None).await;
    let refused = ada
        .core
        .accept_invitation(taken_back.code)
        .await
        .unwrap_err();
    assert_eq!(
        server_refusal(refused),
        (400, "invalid_invitation".to_owned())
    );
    // Scanning the other one takes the person in.
    let grace = family.member("grace", "Grace", Some(&kept.link)).await;
    assert_eq!(grace.household().role, MemberRole::Teen);
    assert!(rosa.core.invitations(id).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_removed_member_loses_the_familys_data_on_the_phone_with_unsent_edits() {
    let (family, rosa) = Family::start().await;
    let grace = family.join(&rosa, "Grace", MemberRole::Adult).await;
    let household = grace.household();
    let (shared, own) = (
        household.shared_space.clone(),
        household.personal_space.clone().unwrap(),
    );
    rosa.write(&shared, "milk");
    rosa.core.sync().await.unwrap();
    grace.write(&own, "diary");
    grace.core.sync().await.unwrap();
    grace.write(&shared, "unsent");
    assert_eq!((grace.records(&shared), grace.records(&own)), (2, 1));
    assert_eq!(grace.core.waiting_edits().unwrap(), 1);

    rosa.core
        .remove_member(household.id.clone(), rosa.person("Grace"), false)
        .await
        .unwrap();
    // Out of reach, nothing is known yet: nothing is removed.
    grace.offline(true);
    assert!(grace.core.refresh_households().await.is_err());
    assert_eq!((grace.records(&shared), grace.records(&own)), (2, 1));
    assert_eq!(grace.core.waiting_edits().unwrap(), 1);
    assert_eq!(grace.core.households().unwrap().len(), 1);

    // The next answer says Grace no longer belongs.
    grace.offline(false);
    grace.core.sync().await.unwrap();
    assert!(grace.core.households().unwrap().is_empty());
    assert_eq!((grace.records(&shared), grace.records(&own)), (0, 0));
    assert_eq!(grace.core.waiting_edits().unwrap(), 0);
    // Not even taking an edit back brings anything of it back.
    grace.core.undo_to(0).unwrap();
    assert_eq!(grace.records(&shared), 0);
    assert_eq!(grace.core.waiting_edits().unwrap(), 0);

    // What Grace wrote and the server had stays for the others; the
    // unsent edit was never theirs to keep.
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.records(&shared), 1);
}

#[tokio::test]
async fn leaving_forgets_the_household_on_this_phone_and_keeps_another_one() {
    let (family, rosa) = Family::start().await;
    let ada = family.join(&rosa, "Ada", MemberRole::Adult).await;
    let first = ada.household();
    // A second household of Rosa's, which Ada stays in.
    let second = rosa
        .core
        .create_household("Lovelace".to_owned())
        .await
        .unwrap();
    let code = rosa
        .core
        .invite(second.id.clone(), MemberRole::Adult)
        .await
        .unwrap();
    ada.core.accept_invitation(code.code).await.unwrap();
    ada.write(&first.shared_space, "here");
    ada.write(&second.shared_space, "there");
    ada.core.sync().await.unwrap();

    let households = ada.core.leave_household(first.id.clone()).await.unwrap();
    assert_eq!(households.len(), 1);
    assert_eq!(households[0].id, second.id);
    assert_eq!(ada.records(&first.shared_space), 0);
    assert_eq!(ada.records(&second.shared_space), 1);
    assert_eq!(ada.core.waiting_edits().unwrap(), 0);
    rosa.core.refresh_households().await.unwrap();
    let remaining = rosa
        .core
        .households()
        .unwrap()
        .into_iter()
        .find(|h| h.id == first.id)
        .unwrap();
    assert_eq!(remaining.members.len(), 1);
}

#[tokio::test]
async fn an_id_that_is_not_a_path_is_refused_before_anything_is_sent() {
    let (_family, rosa) = Family::start().await;
    let id = rosa.household().id;
    for bad in ["", "a/b", "x?y", "../me"] {
        let refused = rosa
            .core
            .remove_member(id.clone(), bad.to_owned(), false)
            .await
            .unwrap_err();
        assert!(matches!(refused, CoreError::Invalid { .. }), "{bad}");
    }
    let refused = rosa
        .core
        .withdraw_invitation(id, "a/b".to_owned())
        .await
        .unwrap_err();
    assert!(matches!(refused, CoreError::Invalid { .. }));
}
