//! A family on a real server, for the health tests: Rosa's household, and
//! the members and phones that join it.
#![allow(dead_code)]

use std::sync::Arc;
use std::sync::atomic::Ordering;

use lafamilia_core::{Core, HealthArea, HealthState, MemberRole, Status};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};

use super::Phone;

pub struct Family {
    pub provider: TestProvider,
    pub server: TestServer,
}

pub struct Member {
    pub phone: Phone,
    pub core: Arc<Core>,
    pub subject: String,
    pub name: String,
}

impl Family {
    /// A server whose administrator is Rosa, and Rosa's phone with a
    /// household on it.
    pub async fn start() -> (Self, Member) {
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

    async fn sign_in(&self, core: &Core, subject: &str, name: &str) {
        self.provider.set_user(TestUser::new(subject, name));
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
    }

    async fn member(&self, subject: &str, name: &str, invitation: Option<&str>) -> Member {
        let phone = Phone::new();
        let core = phone.start();
        let address = invitation.map_or_else(|| self.server.url.clone(), str::to_owned);
        core.connect(address).await.unwrap();
        self.sign_in(&core, subject, name).await;
        Member {
            phone,
            core,
            subject: subject.to_owned(),
            name: name.to_owned(),
        }
    }

    /// Somebody who joins Rosa's household with the given role.
    pub async fn join(&self, rosa: &Member, name: &str, role: MemberRole) -> Member {
        let household = rosa.core.households().unwrap().remove(0);
        let invitation = rosa.core.invite(household.id, role).await.unwrap();
        self.member(&name.to_lowercase(), name, Some(&invitation.link))
            .await
    }

    /// A second phone of somebody, signed in, and given the keys by the
    /// first.
    pub async fn another_phone(&self, of: &Member) -> Member {
        let two = self.member(&of.subject, &of.name, None).await;
        two.core.health_refresh().await.unwrap();
        let HealthState::WaitingForLink { qr, .. } = two.core.health_begin_link().unwrap() else {
            panic!("a phone without keys waits for a link")
        };
        of.core.health_approve_link(qr).await.unwrap();
        two.core.health_poll_link().await.unwrap();
        two
    }
}

impl Member {
    pub fn id(&self) -> String {
        match self.core.status().unwrap() {
            Status::SignedIn { account, .. } => account.person_id,
            other => panic!("not signed in: {other:?}"),
        }
    }

    pub async fn set_up(&self) -> String {
        self.core.health_set_up().await.unwrap()
    }

    pub async fn sync(&self) {
        self.core.sync().await.unwrap();
    }

    pub fn offline(&self, offline: bool) {
        self.phone.http.offline.store(offline, Ordering::Relaxed);
    }

    /// Reads what the server and the household say, so that sharing and
    /// vaults of others are known.
    pub async fn refresh(&self) {
        self.core.refresh_households().await.unwrap();
        self.core.health_refresh().await.unwrap();
    }

    /// Hands out the keys of `person`'s `area` to `with`.
    pub async fn share(&self, person: &str, area: HealthArea, with: &Member) {
        self.core
            .health_share(person.to_owned(), area, with.id())
            .await
            .unwrap();
    }
}

/// Rosa and Ben, both with keys and knowing each other.
pub async fn rosa_and_ben() -> (Family, Member, Member) {
    let (family, rosa) = Family::start().await;
    let ben = family.join(&rosa, "Ben", MemberRole::Adult).await;
    rosa.set_up().await;
    ben.set_up().await;
    rosa.refresh().await;
    ben.refresh().await;
    (family, rosa, ben)
}

/// Rosa and Ben, and Tom, a child without a phone whom both look after.
pub async fn guardians_of_tom() -> (Family, Member, Member, String) {
    let (family, rosa, ben) = rosa_and_ben().await;
    let household = rosa.core.households().unwrap().remove(0);
    rosa.core
        .add_managed_member(household.id, "Tom".to_owned())
        .await
        .unwrap();
    let tom = rosa
        .core
        .households()
        .unwrap()
        .remove(0)
        .members
        .into_iter()
        .find(|member| member.name == "Tom")
        .unwrap()
        .person_id;
    rosa.refresh().await;
    ben.refresh().await;
    rosa.core
        .health_set_up_child(tom.clone(), vec![ben.id()])
        .await
        .unwrap();
    rosa.sync().await;
    ben.sync().await;
    ben.core.health_refresh().await.unwrap();
    (family, rosa, ben, tom)
}
