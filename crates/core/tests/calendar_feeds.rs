//! Calendar feeds through the core: a phone makes a link, reads what its own
//! events look like in the file, and ends the link.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{Core, CoreError, EventDraft, MemberRole, RepeatRule};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};

struct Family {
    provider: TestProvider,
    server: TestServer,
}

impl Family {
    async fn start() -> (Self, Phone, Arc<Core>) {
        let provider = TestProvider::start().await;
        let server = TestServer::start(&[("test", &provider)]).await;
        provider.set_user(TestUser::new("rosa", "Rosa"));
        server.claim().await;
        let family = Self { provider, server };
        let (phone, core) = family.phone("rosa", "Rosa", None).await;
        core.create_household("Hopper".to_owned()).await.unwrap();
        (family, phone, core)
    }

    async fn phone(
        &self,
        subject: &str,
        name: &str,
        invitation: Option<&str>,
    ) -> (Phone, Arc<Core>) {
        self.provider.set_user(TestUser::new(subject, name));
        let phone = Phone::new();
        let core = phone.start();
        let address = invitation.map_or_else(|| self.server.url.clone(), str::to_owned);
        core.connect(address).await.unwrap();
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
        (phone, core)
    }
}

fn space(core: &Core) -> String {
    core.households().unwrap()[0].shared_space.clone()
}

#[tokio::test]
async fn a_feed_is_made_listed_read_and_ended_from_the_phone() {
    let (family, _phone, core) = Family::start().await;
    let space = space(&core);
    let day = {
        let epoch = family.server.state.clock.now() / 86_400 + 2;
        lafamilia_model::Day::from_epoch_days(epoch)
            .unwrap()
            .to_string()
    };
    core.save_event(
        space.clone(),
        EventDraft {
            id: String::new(),
            title: "Elternabend".to_owned(),
            note: String::new(),
            place: "Schule".to_owned(),
            start_day: day.clone(),
            start_time: Some("19:00".to_owned()),
            end_day: day.clone(),
            end_time: Some("20:30".to_owned()),
            zone: "Europe/Berlin".to_owned(),
            repeat: RepeatRule::Never,
            until: None,
            who: Vec::new(),
            remind: Vec::new(),
        },
    )
    .unwrap();
    core.sync().await.unwrap();

    let feed = core
        .create_calendar_feed(space.clone(), "Handy".to_owned(), None, false)
        .await
        .unwrap();
    let url = feed.url.clone().expect("the link comes with its creation");
    assert!(url.starts_with(&family.server.url));

    let listed = core.calendar_feeds(space.clone()).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].id.as_str(), listed[0].url.as_deref()),
        (feed.id.as_str(), None)
    );
    assert!(!listed[0].tasks && listed[0].person.is_none());

    let body = reqwest::get(&url).await.unwrap().text().await.unwrap();
    assert!(body.contains("SUMMARY:Elternabend") && body.contains("LOCATION:Schule"));
    assert!(
        core.calendar_feeds(space.clone()).await.unwrap()[0]
            .last_read_ms
            .is_some()
    );

    core.delete_calendar_feed(space.clone(), feed.id.clone())
        .await
        .unwrap();
    assert_eq!(reqwest::get(&url).await.unwrap().status(), 404);
    assert!(core.calendar_feeds(space.clone()).await.unwrap().is_empty());
    assert!(matches!(
        core.delete_calendar_feed(space, feed.id).await,
        Err(CoreError::Server { status: 404, .. })
    ));
}

#[tokio::test]
async fn a_guest_is_refused_a_feed_and_a_bad_id_never_leaves_the_phone() {
    let (family, _phone, rosa) = Family::start().await;
    let household = rosa.households().unwrap().remove(0);
    let invitation = rosa
        .invite(household.id.clone(), MemberRole::Guest)
        .await
        .unwrap();
    let (_guest_phone, guest) = family.phone("grace", "Grace", Some(&invitation.link)).await;
    let space = space(&guest);
    let refused = guest
        .create_calendar_feed(space.clone(), "x".to_owned(), None, false)
        .await;
    assert!(matches!(
        refused,
        Err(CoreError::Server { status: 403, .. })
    ));
    assert!(matches!(
        guest.calendar_feeds("../x".to_owned()).await,
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        rosa.create_calendar_feed(space, " ".to_owned(), None, false)
            .await,
        Err(CoreError::Invalid { .. })
    ));
}
