//! Wishlists through the core and a real server: a phone shares a list, the
//! page shows it, a member promises a gift, and the owner's phone cannot
//! learn of it.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{Core, CoreError, EntryDraft, ListDraft, ListKind, MemberRole};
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

/// Rosa's wishlist with a bike helmet on it, synced.
struct Wishes {
    family: Family,
    _rosa_phone: Phone,
    rosa: Arc<Core>,
    space: String,
    list: String,
    wish: String,
}

impl Wishes {
    async fn start() -> Self {
        let (family, rosa_phone, rosa) = Family::start().await;
        let space = space(&rosa);
        let owner = rosa.refresh_account().await.unwrap().person_id;
        let list = rosa
            .save_list(
                space.clone(),
                ListDraft {
                    id: String::new(),
                    name: "Weihnachten".to_owned(),
                    kind: ListKind::Wishes,
                    owner: Some(owner.clone()),
                    icon: "gift".to_owned(),
                },
            )
            .unwrap();
        let wish = rosa
            .save_entry(
                space.clone(),
                EntryDraft {
                    id: String::new(),
                    list: list.clone(),
                    name: "Fahrradhelm".to_owned(),
                    quantity: None,
                    unit: String::new(),
                    note: "Größe M".to_owned(),
                    link: "https://example.org/helm".to_owned(),
                    price: Some(49.9),
                    stars: 3,
                    section: String::new(),
                    item: None,
                    by: owner,
                },
            )
            .unwrap();
        rosa.sync().await.unwrap();
        Self {
            family,
            _rosa_phone: rosa_phone,
            rosa,
            space,
            list,
            wish,
        }
    }

    /// Opa joins and has the list.
    async fn opa(&self) -> (Phone, Arc<Core>) {
        let household = self.rosa.households().unwrap().remove(0);
        let invitation = self
            .rosa
            .invite(household.id, MemberRole::Adult)
            .await
            .unwrap();
        let (phone, opa) = self
            .family
            .phone("opa", "Opa", Some(&invitation.link))
            .await;
        opa.sync().await.unwrap();
        (phone, opa)
    }
}

#[tokio::test]
async fn a_wishlist_is_shared_shown_and_ended_from_the_phone() {
    let w = Wishes::start().await;
    // The owner makes no link of their own list: another adult does.
    assert!(matches!(
        w.rosa.share_wishlist(w.space.clone(), w.list.clone()).await,
        Err(CoreError::Server { status: 403, .. })
    ));
    let (_opa_phone, opa) = w.opa().await;
    let share = opa
        .share_wishlist(w.space.clone(), w.list.clone())
        .await
        .unwrap();
    let url = share.url.clone().expect("the link comes with its creation");
    assert!(url.starts_with(&w.family.server.url) && url.contains("/w/lfw_"));

    let page = reqwest::get(&url).await.unwrap().text().await.unwrap();
    assert!(page.contains("Wishlist of Rosa") && page.contains("Fahrradhelm"));
    assert!(page.contains("Größe M") && page.contains("49.90 €"));

    let listed = opa
        .wishlist_shares(w.space.clone(), w.list.clone())
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].id.as_str(), listed[0].url.as_deref()),
        (share.id.as_str(), None)
    );
    assert!(listed[0].last_read_ms.is_some());

    opa.unshare_wishlist(w.space.clone(), w.list.clone(), share.id.clone())
        .await
        .unwrap();
    assert_eq!(reqwest::get(&url).await.unwrap().status(), 404);
    assert!(
        opa.wishlist_shares(w.space.clone(), w.list.clone())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        opa.unshare_wishlist(w.space.clone(), w.list.clone(), share.id)
            .await,
        Err(CoreError::Server { status: 404, .. })
    ));
}

#[tokio::test]
async fn a_list_that_is_deleted_ends_its_link() {
    let w = Wishes::start().await;
    let (_opa_phone, opa) = w.opa().await;
    let url = opa
        .share_wishlist(w.space.clone(), w.list.clone())
        .await
        .unwrap()
        .url
        .unwrap();
    assert_eq!(reqwest::get(&url).await.unwrap().status(), 200);
    w.rosa.delete_list(w.space.clone(), w.list.clone()).unwrap();
    w.rosa.sync().await.unwrap();
    assert_eq!(reqwest::get(&url).await.unwrap().status(), 404);
}

#[tokio::test]
async fn only_a_wishlist_is_shared_and_a_bad_id_never_leaves_the_phone() {
    let w = Wishes::start().await;
    let shopping = w
        .rosa
        .shopping_list(w.space.clone(), "Einkauf".to_owned())
        .unwrap();
    assert!(matches!(
        w.rosa.share_wishlist(w.space.clone(), shopping).await,
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        w.rosa
            .share_wishlist(w.space.clone(), "no-list".to_owned())
            .await,
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        w.rosa.reservations("../x".to_owned(), w.list.clone()).await,
        Err(CoreError::Invalid { .. })
    ));
    assert!(matches!(
        w.rosa
            .reserve(w.space.clone(), w.list.clone(), "a/b".to_owned(), true)
            .await,
        Err(CoreError::Invalid { .. })
    ));
}

#[tokio::test]
async fn a_member_promises_a_gift_and_the_owners_phone_cannot_learn_of_it() {
    let w = Wishes::start().await;
    let (_opa_phone, opa) = w.opa().await;
    let space = space(&opa);
    let url = opa
        .share_wishlist(space.clone(), w.list.clone())
        .await
        .unwrap()
        .url
        .unwrap();

    opa.reserve(space.clone(), w.list.clone(), w.wish.clone(), true)
        .await
        .unwrap();
    let held = opa
        .reservations(space.clone(), w.list.clone())
        .await
        .unwrap();
    assert_eq!(held.len(), 1);
    assert_eq!(
        (held[0].entry.as_str(), held[0].name.as_str()),
        (w.wish.as_str(), "Opa")
    );
    let page = reqwest::get(&url).await.unwrap().text().await.unwrap();
    assert!(page.contains("Already taken") && !page.contains("Opa"));

    // The owner is refused by the server, in both ways.
    assert!(matches!(
        w.rosa.reservations(w.space.clone(), w.list.clone()).await,
        Err(CoreError::Server { status: 403, .. })
    ));
    assert!(matches!(
        w.rosa
            .reserve(w.space.clone(), w.list.clone(), w.wish.clone(), false)
            .await,
        Err(CoreError::Server { status: 403, .. })
    ));
    // After a sync her phone holds the records of the space, and none of
    // them says who gives what.
    w.rosa.sync().await.unwrap();
    for record in w.rosa.records(w.space.clone()).unwrap() {
        assert!(
            !record.fields_json.contains("Opa"),
            "{}",
            record.fields_json
        );
    }
    let view = w.rosa.list(w.space.clone(), w.list.clone()).unwrap();
    assert_eq!(view.info.open, 1);

    opa.reserve(space.clone(), w.list.clone(), w.wish.clone(), false)
        .await
        .unwrap();
    assert!(
        opa.reservations(space, w.list.clone())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_wish_that_is_ticked_loses_its_promise() {
    let w = Wishes::start().await;
    let (_opa_phone, opa) = w.opa().await;
    let space = space(&opa);
    opa.reserve(space.clone(), w.list.clone(), w.wish.clone(), true)
        .await
        .unwrap();
    w.rosa
        .tick_entry(w.space.clone(), w.wish.clone(), "rosa".to_owned(), true)
        .unwrap();
    w.rosa.sync().await.unwrap();
    assert!(
        opa.reservations(space.clone(), w.list.clone())
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        opa.reserve(space, w.list.clone(), w.wish.clone(), true)
            .await,
        Err(CoreError::Server { status: 404, .. })
    ));
}
