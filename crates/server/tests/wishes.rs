//! Shared wishlists over real HTTP: who may share one, what the page shows,
//! who can read the promises, and when a link stops working.

use lafamilia_api::{
    AcceptInvitation, ErrorBody, Household, Invitation, NewHousehold, NewInvitation, Reservations,
    Reserve, Role, SpaceKind, SyncRequest, SyncResponse, WishShare, WishShares, family_paths,
};
use lafamilia_server::testing::{TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Clock, Op};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

struct Device {
    http: reqwest::Client,
    server: String,
    token: String,
    clock: Clock,
    person: String,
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
        answer(response).await
    }

    /// Sends a request that is answered with no body, and says how.
    async fn send<B: Serialize>(&self, path: &str, body: &B) -> u16 {
        self.http
            .post(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, (u16, String)> {
        let response = self
            .http
            .get(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        answer(response).await
    }

    async fn delete(&self, path: &str) -> u16 {
        self.http
            .delete(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap()
            .status()
            .as_u16()
    }

    /// Writes a record, field by field, into a space.
    async fn write(&mut self, space: &str, now: u64, record: &str, fields: &[(&str, Value)]) {
        let ops: Vec<Op> = fields
            .iter()
            .map(|(field, value)| Op {
                record: record.to_owned(),
                stamp: self.clock.tick(now),
                change: Change::Set {
                    field: (*field).to_owned(),
                    value: value.clone(),
                },
            })
            .collect();
        let _: SyncResponse = self
            .post(
                family_paths::SYNC,
                &SyncRequest {
                    space: space.to_owned(),
                    cursor: 0,
                    ops,
                },
            )
            .await
            .unwrap();
    }

    async fn delete_record(&mut self, space: &str, now: u64, record: &str) {
        let op = Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Delete,
        };
        let _: SyncResponse = self
            .post(
                family_paths::SYNC,
                &SyncRequest {
                    space: space.to_owned(),
                    cursor: 0,
                    ops: vec![op],
                },
            )
            .await
            .unwrap();
    }
}

async fn answer<T: DeserializeOwned>(response: reqwest::Response) -> Result<T, (u16, String)> {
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

struct Family {
    provider: TestProvider,
    server: TestServer,
    next_device: u64,
}

impl Family {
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
        let me: lafamilia_api::Me = device.get("/v1/me").await.unwrap();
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

    /// Somebody who joins with the given role.
    async fn join(
        &mut self,
        rosa: &Device,
        household: &Household,
        subject: &str,
        role: Role,
    ) -> Device {
        let other = self.device(subject, subject).await;
        let invitation: Invitation = rosa
            .post(
                &format!("/v1/households/{}/invitations", household.id),
                &NewInvitation { role },
            )
            .await
            .unwrap();
        let _: Household = other
            .post(
                family_paths::ACCEPT_INVITATION,
                &AcceptInvitation {
                    code: invitation.code,
                },
            )
            .await
            .unwrap();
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

/// A browser: no redirects followed, cookies kept by hand.
struct Visitor {
    http: reqwest::Client,
    cookie: Option<String>,
    source: Option<&'static str>,
}

struct Seen {
    status: u16,
    headers: reqwest::header::HeaderMap,
    body: String,
}

impl Visitor {
    fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            cookie: None,
            source: None,
        }
    }

    /// Asks from another address, as a proxy would say.
    fn from(mut self, source: &'static str) -> Self {
        self.source = Some(source);
        self
    }

    async fn get(&self, url: &str, language: Option<&str>) -> Seen {
        let mut request = self.http.get(url);
        if let Some(cookie) = &self.cookie {
            request = request.header("cookie", cookie);
        }
        if let Some(language) = language {
            request = request.header("accept-language", language);
        }
        self.finish(request).await
    }

    async fn post(&mut self, url: &str, form: &[(&str, &str)], extra: &[(&str, &str)]) -> Seen {
        let mut request = self.http.post(url).form(form);
        if let Some(cookie) = &self.cookie {
            request = request.header("cookie", cookie);
        }
        for (name, value) in extra {
            request = request.header(*name, *value);
        }
        let seen = self.finish(request).await;
        if let Some(set) = seen.headers.get("set-cookie") {
            let set = set.to_str().unwrap();
            self.cookie = Some(set.split(';').next().unwrap().to_owned());
        }
        seen
    }

    async fn finish(&self, mut request: reqwest::RequestBuilder) -> Seen {
        if let Some(source) = self.source {
            request = request.header("x-forwarded-for", source);
        }
        let response = request.send().await.unwrap();
        Seen {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.text().await.unwrap(),
        }
    }
}

/// A household with Rosa (admin, the list's owner), Opa (adult) and a
/// wishlist of Rosa's with some wishes.
struct Wishes {
    family: Family,
    rosa: Device,
    opa: Device,
    household: Household,
    space: String,
    list: String,
    /// Entry ids, in the order of the list.
    bike: String,
    book: String,
}

impl Wishes {
    async fn start() -> Self {
        let (mut family, mut rosa) = Family::start().await;
        let household = family.household(&rosa).await;
        let space = space_of(&household, SpaceKind::Household);
        let opa = family
            .join(&rosa, &household, "grossvater", Role::Adult)
            .await;
        let now = family.now();
        let owner = rosa.person.clone();
        rosa.write(
            &space,
            now,
            "list1",
            &[
                ("kind", json!("list")),
                ("name", json!("Weihnachten")),
                ("type", json!("wishes")),
                ("owner", json!(owner)),
                ("icon", json!("gift")),
            ],
        )
        .await;
        rosa.write(
            &space,
            now,
            "e-bike",
            &[
                ("kind", json!("entry")),
                ("list", json!("list1")),
                ("name", json!("Fahrradhelm")),
                ("note", json!("Größe M, am liebsten blau")),
                ("link", json!("https://example.org/helm?a=1&b=2")),
                ("price", json!(49.9)),
                ("stars", json!(3)),
                ("order", json!(1)),
            ],
        )
        .await;
        rosa.write(
            &space,
            now,
            "e-book",
            &[
                ("kind", json!("entry")),
                ("list", json!("list1")),
                ("name", json!("Ein Buch")),
                ("stars", json!(1)),
                ("order", json!(2)),
            ],
        )
        .await;
        // Another list of the household, and its entry, that the page must
        // never show.
        rosa.write(
            &space,
            now,
            "list2",
            &[
                ("kind", json!("list")),
                ("name", json!("Einkauf")),
                ("type", json!("shopping")),
            ],
        )
        .await;
        rosa.write(
            &space,
            now,
            "e-milk",
            &[
                ("kind", json!("entry")),
                ("list", json!("list2")),
                ("name", json!("Vollmilch")),
                ("order", json!(1)),
            ],
        )
        .await;
        Self {
            family,
            rosa,
            opa,
            household,
            space,
            list: "list1".to_owned(),
            bike: "e-bike".to_owned(),
            book: "e-book".to_owned(),
        }
    }

    fn shares_path(&self) -> String {
        format!("/v1/spaces/{}/wishlists/{}/shares", self.space, self.list)
    }

    fn reservations_path(&self) -> String {
        format!(
            "/v1/spaces/{}/wishlists/{}/reservations",
            self.space, self.list
        )
    }

    /// A link by the given person.
    async fn share(&self, by: &Device) -> Result<WishShare, (u16, String)> {
        by.post(&self.shares_path(), &serde_json::json!({})).await
    }

    /// The link of a new share (made by Opa: the owner makes none) and the
    /// part that is the token.
    async fn link(&self) -> (WishShare, String, String) {
        let share = self.share(&self.opa).await.unwrap();
        let url = share.url.clone().unwrap();
        let token = url.rsplit('/').next().unwrap().to_owned();
        (share, url, token)
    }

    fn page_of(&self, token: &str, what: &str) -> String {
        format!("{}/w/{token}{what}", self.family.server.url)
    }
}

#[tokio::test]
async fn the_page_shows_the_open_wishes_of_one_list_and_nothing_else() {
    let w = Wishes::start().await;
    let (_, url, _) = w.link().await;
    assert!(url.starts_with(&w.family.server.url));
    assert!(url.contains("/w/lfw_"));
    let seen = Visitor::new().get(&url, None).await;
    assert_eq!(seen.status, 200);
    let body = &seen.body;
    assert!(body.contains("Wishlist of Rosa"), "{body}");
    assert!(body.contains("Fahrradhelm"));
    assert!(body.contains("Größe M, am liebsten blau"));
    assert!(body.contains("49.90 €"));
    assert!(body.contains("♥♥♥"));
    assert!(body.contains("Ein Buch"));
    assert!(body.contains("I&#39;ll give this") || body.contains("I'll give this"));
    // Not the other list, nor a member, nor an id.
    assert!(!body.contains("Vollmilch"));
    assert!(!body.contains("Einkauf"));
    assert!(!body.contains("Opa"));
    assert!(!body.contains("grossvater"));
    assert!(!body.contains("list2"));
    assert!(!body.contains(&w.opa.person));
    // No script at all.
    assert!(!body.to_lowercase().contains("<script"));
    assert!(!body.contains("onclick"));
}

#[tokio::test]
async fn the_page_is_private_and_stays_out_of_search_engines() {
    let w = Wishes::start().await;
    let (_, url, _) = w.link().await;
    let seen = Visitor::new().get(&url, None).await;
    assert_eq!(seen.headers["cache-control"], "no-store");
    assert_eq!(seen.headers["referrer-policy"], "no-referrer");
    assert_eq!(seen.headers["x-robots-tag"], "noindex, nofollow");
    assert_eq!(seen.headers["x-content-type-options"], "nosniff");
    assert_eq!(
        seen.headers["x-frame-options"].to_str().unwrap_or("DENY"),
        "DENY"
    );
    assert!(
        seen.body
            .contains(r#"<meta name="robots" content="noindex">"#)
    );
    let csp = seen.headers["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("default-src 'none'"));
    assert!(csp.contains("form-action 'self'"));
}

#[tokio::test]
async fn the_page_speaks_german_to_a_german_browser() {
    let w = Wishes::start().await;
    let (_, url, _) = w.link().await;
    let seen = Visitor::new().get(&url, Some("de-DE,de;q=0.9")).await;
    assert!(seen.body.contains("Wunschliste von Rosa"));
    assert!(seen.body.contains("Das schenke ich"));
    assert!(seen.body.contains("49,90 €"));
    assert!(seen.body.contains(r#"lang="de""#));
}

#[tokio::test]
async fn a_link_goes_to_http_and_https_only_and_with_a_safe_rel() {
    let mut w = Wishes::start().await;
    let (now, space) = (w.family.now(), w.space.clone());
    let cases = [
        ("e-js", "javascript:alert(document.cookie)"),
        ("e-js2", "  JaVaScRiPt:alert(1)"),
        ("e-data", "data:text/html;base64,PHNjcmlwdD4="),
        ("e-ftp", "ftp://example.org/file"),
        ("e-rel", "//evil.example/x"),
    ];
    for (id, link) in cases {
        w.rosa
            .write(
                &space,
                now,
                id,
                &[
                    ("kind", json!("entry")),
                    ("list", json!("list1")),
                    ("name", json!(format!("Wunsch {id}"))),
                    ("link", json!(link)),
                    ("order", json!(10)),
                ],
            )
            .await;
    }
    let (_, url, _) = w.link().await;
    let body = Visitor::new().get(&url, None).await.body;
    for (id, _) in cases {
        assert!(body.contains(&format!("Wunsch {id}")), "{id}");
    }
    assert!(!body.to_lowercase().contains("javascript:"));
    assert!(!body.contains("data:text"));
    assert!(!body.contains("ftp://"));
    assert!(!body.contains("evil.example"));
    // The one good link, with the ampersand written as it must be.
    assert!(
        body.contains(r#"href="https://example.org/helm?a=1&amp;b=2""#),
        "{body}"
    );
    assert!(body.contains(r#"rel="noopener noreferrer nofollow""#));
    assert_eq!(body.matches("<a ").count(), 1);
}

#[tokio::test]
async fn what_a_wish_says_cannot_break_out_of_the_page() {
    let mut w = Wishes::start().await;
    let (now, space) = (w.family.now(), w.space.clone());
    w.rosa
        .write(
            &space,
            now,
            "e-xss",
            &[
                ("kind", json!("entry")),
                ("list", json!("list1")),
                ("name", json!("<script>alert(1)</script>")),
                (
                    "note",
                    json!("\"><img src=x onerror=alert(2)> & <b>fett</b>"),
                ),
                (
                    "link",
                    json!("https://example.org/\"onmouseover=\"alert(3)"),
                ),
                ("order", json!(10)),
            ],
        )
        .await;
    // Even the list's name and its owner's name are text.
    w.rosa
        .write(&space, now, "list1", &[("name", json!("<i>Liste</i>"))])
        .await;
    let (_, url, _) = w.link().await;
    let body = Visitor::new().get(&url, None).await.body;
    assert!(!body.contains("<script"));
    assert!(!body.contains("<img"));
    assert!(!body.contains("<b>fett"));
    assert!(!body.contains(r#"" onmouseover"#));
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(body.contains("&lt;img src=x onerror=alert(2)&gt; &amp; &lt;b&gt;fett&lt;/b&gt;"));
}

#[tokio::test]
async fn the_name_of_the_owner_is_text_in_the_header() {
    let provider = TestProvider::start().await;
    let server = TestServer::start(&[("test", &provider)]).await;
    provider.set_user(TestUser::new("rosa", "<u>Rosa</u> & Co"));
    server.claim().await;
    let mut family = Family {
        provider,
        server,
        next_device: 1,
    };
    let mut rosa = family.device("rosa", "<u>Rosa</u> & Co").await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let now = family.now();
    let owner = rosa.person.clone();
    rosa.write(
        &space,
        now,
        "l",
        &[
            ("kind", json!("list")),
            ("type", json!("wishes")),
            ("name", json!("x")),
            ("owner", json!(owner)),
        ],
    )
    .await;
    // The owner makes no link of their own list: Opa does.
    let opa = family.join(&rosa, &household, "opa", Role::Adult).await;
    let share: WishShare = opa
        .post(
            &format!("/v1/spaces/{space}/wishlists/l/shares"),
            &serde_json::json!({}),
        )
        .await
        .unwrap();
    let body = Visitor::new().get(&share.url.unwrap(), None).await.body;
    assert!(body.contains("&lt;u&gt;Rosa&lt;/u&gt; &amp; Co"), "{body}");
    assert!(!body.contains("<u>"));
}

#[tokio::test]
async fn a_wrong_a_revoked_and_a_dead_link_are_answered_alike() {
    let mut w = Wishes::start().await;
    let (share, url, token) = w.link().await;
    let visitor = Visitor::new();
    assert_eq!(visitor.get(&url, None).await.status, 200);

    // Ended by its creator.
    assert_eq!(
        w.rosa
            .delete(&format!("{}/{}", w.shares_path(), share.id))
            .await,
        204
    );
    let ended = visitor.get(&url, None).await;
    let unknown = visitor
        .get(&w.page_of(&format!("lfw_{}", "A".repeat(43)), ""), None)
        .await;
    let nonsense = visitor.get(&w.page_of("whatever", ""), None).await;
    let too_long = visitor
        .get(&w.page_of(&format!("lfw_{}", "A".repeat(80)), ""), None)
        .await;
    let other_kind = visitor
        .get(&w.page_of(&token.replace("lfw_", "lff_"), ""), None)
        .await;
    for seen in [&ended, &unknown, &nonsense, &too_long, &other_kind] {
        assert_eq!(seen.status, 404);
        assert_eq!(seen.headers["cache-control"], "no-store");
        assert_eq!(seen.headers["referrer-policy"], "no-referrer");
        assert_eq!(seen.body, ended.body);
    }

    // A list that is deleted.
    let (_, url, _) = w.link().await;
    assert_eq!(visitor.get(&url, None).await.status, 200);
    let (now, space) = (w.family.now(), w.space.clone());
    w.rosa.delete_record(&space, now + 10, "list1").await;
    assert_eq!(visitor.get(&url, None).await.status, 404);
    // A list that comes back, comes back with its link.
    w.rosa
        .write(
            &space,
            now + 20_000,
            "list1",
            &[
                ("kind", json!("list")),
                ("name", json!("Weihnachten")),
                ("type", json!("wishes")),
                ("owner", json!(w.rosa.person.clone())),
            ],
        )
        .await;
    assert_eq!(visitor.get(&url, None).await.status, 200);
    // A list that is no wishlist has no page, though the entries are there.
    w.rosa
        .write(&space, now + 30_000, "list1", &[("type", json!("custom"))])
        .await;
    assert_eq!(visitor.get(&url, None).await.status, 404);
}

#[tokio::test]
async fn a_link_stops_when_its_creator_leaves_or_may_no_longer_share() {
    let w = Wishes::start().await;
    let opas = w.share(&w.opa).await.unwrap();
    let url = opas.url.unwrap();
    let visitor = Visitor::new();
    assert_eq!(visitor.get(&url, None).await.status, 200);
    let (household_id, person) = (w.household.id.clone(), w.opa.person.clone());
    let db = w.family.server.state.db.clone();
    let set_role = |role: &'static str| {
        let (household_id, person, db) = (household_id.clone(), person.clone(), db.clone());
        async move {
            db.call(move |conn| {
                conn.execute(
                    "UPDATE members SET role = ?3 WHERE household_id = ?1 AND person_id = ?2",
                    [&household_id, &person, role],
                )
            })
            .await
            .unwrap();
        }
    };
    set_role("child").await;
    assert_eq!(visitor.get(&url, None).await.status, 404);
    set_role("adult").await;
    assert_eq!(visitor.get(&url, None).await.status, 200);
    db.call(move |conn| {
        conn.execute(
            "DELETE FROM members WHERE household_id = ?1 AND person_id = ?2",
            [&household_id, &person],
        )
    })
    .await
    .unwrap();
    assert_eq!(visitor.get(&url, None).await.status, 404);
}

#[tokio::test]
async fn the_link_is_shown_once_and_the_database_keeps_only_a_digest() {
    let w = Wishes::start().await;
    let (share, url, token) = w.link().await;
    let listed: WishShares = w.rosa.get(&w.shares_path()).await.unwrap();
    assert_eq!(listed.shares.len(), 1);
    assert_eq!(listed.shares[0].id, share.id);
    assert_eq!(listed.shares[0].url, None);
    assert_eq!(listed.shares[0].last_read_ms, None);
    Visitor::new().get(&url, None).await;
    let listed: WishShares = w.rosa.get(&w.shares_path()).await.unwrap();
    assert!(listed.shares[0].last_read_ms.is_some());
    let token_in_db = token.clone();
    let dump = w
        .family
        .server
        .state
        .db
        .call(move |conn| {
            let mut all = String::new();
            for table in ["wish_shares", "wish_reservations", "wish_attempts"] {
                let mut statement = conn.prepare(&format!("SELECT * FROM {table}"))?;
                let columns = statement.column_count();
                let mut rows = statement.query([])?;
                while let Some(row) = rows.next()? {
                    for i in 0..columns {
                        if let rusqlite::types::ValueRef::Text(t)
                        | rusqlite::types::ValueRef::Blob(t) = row.get_ref(i)?
                        {
                            all.push_str(&String::from_utf8_lossy(t));
                        }
                    }
                }
            }
            Ok(all)
        })
        .await
        .unwrap();
    assert!(!dump.is_empty());
    assert!(!dump.contains(&token_in_db));
}

#[tokio::test]
async fn guests_and_children_make_no_links_and_outsiders_see_no_list() {
    let mut w = Wishes::start().await;
    let guest = w
        .family
        .join(&w.rosa, &w.household, "guest", Role::Guest)
        .await;
    let child = w
        .family
        .join(&w.rosa, &w.household, "kid", Role::Child)
        .await;
    assert_eq!(w.share(&guest).await.unwrap_err().0, 403);
    assert_eq!(w.share(&child).await.unwrap_err().0, 403);
    // Somebody in no household of this space.
    let stranger = w.family.device("stranger", "Stranger").await;
    assert_eq!(w.share(&stranger).await.unwrap_err().0, 404);
    assert_eq!(
        stranger
            .get::<Reservations>(&w.reservations_path())
            .await
            .unwrap_err()
            .0,
        404
    );
    // A list that is none, and one that is no wishlist.
    for list in ["nothing", "list2"] {
        let path = format!("/v1/spaces/{}/wishlists/{list}/shares", w.space);
        let result: Result<WishShare, _> = w.rosa.post(&path, &serde_json::json!({})).await;
        assert_eq!(result.unwrap_err().0, 404, "{list}");
    }
}

#[tokio::test]
async fn shares_are_listed_to_their_makers_and_to_an_admin_and_ended_by_them() {
    let mut w = Wishes::start().await;
    let papa = w
        .family
        .join(&w.rosa, &w.household, "papa", Role::Admin)
        .await;
    let opas = w.share(&w.opa).await.unwrap();
    let rosas = w.share(&papa).await.unwrap();
    let ids =
        |shares: WishShares| -> Vec<String> { shares.shares.into_iter().map(|s| s.id).collect() };
    assert_eq!(
        ids(w.opa.get(&w.shares_path()).await.unwrap()),
        vec![opas.id.clone()]
    );
    assert_eq!(
        ids(w.rosa.get(&w.shares_path()).await.unwrap()),
        [opas.id.clone(), rosas.id.clone()]
    );
    // Opa cannot end Papa's share, Rosa (an admin) can end Opa's.
    assert_eq!(
        w.opa
            .delete(&format!("{}/{}", w.shares_path(), rosas.id))
            .await,
        404
    );
    assert_eq!(
        w.rosa
            .delete(&format!("{}/{}", w.shares_path(), opas.id))
            .await,
        204
    );
    assert_eq!(
        w.rosa
            .delete(&format!("{}/{}", w.shares_path(), opas.id))
            .await,
        404
    );
}

#[tokio::test]
async fn a_wishlist_has_at_most_ten_shares() {
    let w = Wishes::start().await;
    for _ in 0..10 {
        w.share(&w.opa).await.unwrap();
    }
    assert_eq!(w.share(&w.opa).await.unwrap_err().1, "too_many_shares");
}

#[tokio::test]
async fn somebody_on_the_page_promises_a_wish_and_the_page_then_says_taken_not_by_whom() {
    let w = Wishes::start().await;
    let (_, url, token) = w.link().await;
    let mut oma = Visitor::new();
    let seen = oma
        .post(
            &w.page_of(&token, "/reserve"),
            &[("entry", &w.bike), ("name", "Oma Müller")],
            &[],
        )
        .await;
    assert_eq!(seen.status, 303);
    assert_eq!(seen.headers["location"], format!("/w/{token}"));
    let cookie = seen.headers["set-cookie"].to_str().unwrap();
    assert!(cookie.starts_with("lafamilia_gift="));
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    assert!(cookie.contains(&format!("Path=/w/{token}")));

    // Oma sees it is hers, with a way back.
    let page = oma.get(&url, None).await.body;
    assert!(page.contains("You are giving this"));
    assert!(page.contains("Not after all"));
    assert!(!page.contains("Oma Müller"));
    // Everybody else sees "taken" and no name, and no way back.
    let other = Visitor::new().get(&url, None).await.body;
    assert!(other.contains("Already taken"));
    assert!(!other.contains("Oma Müller"));
    assert!(!other.contains("Not after all"));
    assert!(!other.contains("You are giving this"));
    // The wish that is still free has its form.
    assert_eq!(
        other.matches("I&#39;ll give this").count() + other.matches("I'll give this").count(),
        1
    );
}

#[tokio::test]
async fn a_wish_is_given_by_one_and_a_second_try_is_told_so() {
    let w = Wishes::start().await;
    let (_, url, token) = w.link().await;
    let reserve = w.page_of(&token, "/reserve");
    let mut first = Visitor::new();
    assert_eq!(
        first
            .post(&reserve, &[("entry", &w.bike), ("name", "Oma")], &[])
            .await
            .status,
        303
    );
    let mut second = Visitor::new();
    let again = second
        .post(&reserve, &[("entry", &w.bike), ("name", "Tante")], &[])
        .await;
    assert_eq!(again.status, 409);
    assert!(again.body.contains("Somebody has just taken this wish."));
    assert!(again.headers.get("set-cookie").is_none());
    // The first giver may send it again: nothing changes.
    assert_eq!(
        first
            .post(&reserve, &[("entry", &w.bike), ("name", "Oma")], &[])
            .await
            .status,
        303
    );
    // A wish that is not on this list cannot be promised.
    let foreign = second
        .post(&reserve, &[("entry", "e-milk"), ("name", "Tante")], &[])
        .await;
    assert_eq!(foreign.status, 409);
    let missing = second.post(&reserve, &[("name", "Tante")], &[]).await;
    assert_eq!(missing.status, 409);
    let page = Visitor::new().get(&url, None).await.body;
    assert_eq!(page.matches("Already taken").count(), 1);
}

#[tokio::test]
async fn only_the_browser_that_promised_can_take_it_back() {
    let w = Wishes::start().await;
    let (url, token) = {
        let (_, url, token) = w.link().await;
        (url, token)
    };
    let mut oma = Visitor::new();
    oma.post(
        &w.page_of(&token, "/reserve"),
        &[("entry", &w.bike), ("name", "Oma")],
        &[],
    )
    .await;
    let undo = w.page_of(&token, "/undo");

    let mut stranger = Visitor::new();
    assert_eq!(
        stranger
            .post(&undo, &[("entry", &w.bike)], &[])
            .await
            .status,
        303
    );
    assert!(
        Visitor::new()
            .get(&url, None)
            .await
            .body
            .contains("Already taken")
    );
    // A made-up cookie is no better.
    let mut forger = Visitor::new();
    forger.cookie = Some(format!("lafamilia_gift={}", "x".repeat(43)));
    forger.post(&undo, &[("entry", &w.bike)], &[]).await;
    assert!(
        Visitor::new()
            .get(&url, None)
            .await
            .body
            .contains("Already taken")
    );

    assert_eq!(
        oma.post(&undo, &[("entry", &w.bike)], &[]).await.status,
        303
    );
    let page = Visitor::new().get(&url, None).await.body;
    assert!(!page.contains("Already taken"));
    // Free again: somebody else may take it.
    let mut other = Visitor::new();
    assert_eq!(
        other
            .post(
                &w.page_of(&token, "/reserve"),
                &[("entry", &w.bike), ("name", "Tante")],
                &[]
            )
            .await
            .status,
        303
    );
}

#[tokio::test]
async fn one_browser_can_give_several_wishes_and_take_back_each() {
    let w = Wishes::start().await;
    let (url, token) = {
        let (_, url, token) = w.link().await;
        (url, token)
    };
    let mut oma = Visitor::new();
    for entry in [&w.bike, &w.book] {
        assert_eq!(
            oma.post(
                &w.page_of(&token, "/reserve"),
                &[("entry", entry), ("name", "Oma")],
                &[]
            )
            .await
            .status,
            303
        );
    }
    let page = oma.get(&url, None).await.body;
    assert_eq!(page.matches("You are giving this").count(), 2);
    oma.post(&w.page_of(&token, "/undo"), &[("entry", &w.book)], &[])
        .await;
    let page = oma.get(&url, None).await.body;
    assert_eq!(page.matches("You are giving this").count(), 1);
}

#[tokio::test]
async fn a_name_is_one_to_sixty_plain_characters() {
    let w = Wishes::start().await;
    let (_, _, token) = w.link().await;
    let reserve = w.page_of(&token, "/reserve");
    let mut visitor = Visitor::new();
    let long = "x".repeat(61);
    for name in ["", "   ", "a\u{7}b", long.as_str()] {
        let seen = visitor
            .post(&reserve, &[("entry", &w.bike), ("name", name)], &[])
            .await;
        assert_eq!(seen.status, 400, "{name:?}");
        assert!(seen.body.contains("Please enter your name"));
    }
    let no_name = visitor.post(&reserve, &[("entry", &w.bike)], &[]).await;
    assert_eq!(no_name.status, 400);
    let exactly = "y".repeat(60);
    assert_eq!(
        visitor
            .post(&reserve, &[("entry", &w.bike), ("name", &exactly)], &[])
            .await
            .status,
        303
    );
}

#[tokio::test]
async fn the_name_a_visitor_gives_is_text_wherever_a_member_sees_it() {
    let w = Wishes::start().await;
    let (_, _, token) = w.link().await;
    let mut visitor = Visitor::new();
    visitor
        .post(
            &w.page_of(&token, "/reserve"),
            &[("entry", &w.bike), ("name", "<script>alert(1)</script>")],
            &[],
        )
        .await;
    let seen = visitor.get(&w.page_of(&token, ""), None).await.body;
    assert!(!seen.contains("<script>alert"));
    let held: Reservations = w.opa.get(&w.reservations_path()).await.unwrap();
    assert_eq!(held.reservations[0].name, "<script>alert(1)</script>");
}

fn promise(on: bool, entry: &str) -> Reserve {
    Reserve {
        entry: entry.to_owned(),
        on,
    }
}

#[tokio::test]
async fn the_owner_cannot_read_who_gives_what_but_the_rest_of_the_household_can() {
    let w = Wishes::start().await;
    let (_, _, token) = w.link().await;
    let mut oma = Visitor::new();
    oma.post(
        &w.page_of(&token, "/reserve"),
        &[("entry", &w.bike), ("name", "Oma")],
        &[],
    )
    .await;
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(true, &w.book))
            .await,
        204
    );

    // The owner is refused, whatever they ask and in whichever way.
    assert_eq!(
        w.rosa
            .get::<Reservations>(&w.reservations_path())
            .await
            .unwrap_err()
            .0,
        403
    );
    assert_eq!(
        w.rosa
            .send(&w.reservations_path(), &promise(false, &w.book))
            .await,
        403
    );
    assert_eq!(
        w.rosa
            .send(&w.reservations_path(), &promise(true, &w.book))
            .await,
        403
    );

    // The others see all promises.
    let held: Reservations = w.opa.get(&w.reservations_path()).await.unwrap();
    let mut names: Vec<(String, String)> = held
        .reservations
        .into_iter()
        .map(|r| (r.entry, r.name))
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            ("e-bike".to_owned(), "Oma".to_owned()),
            ("e-book".to_owned(), "grossvater".to_owned()),
        ]
    );
    // And what the owner's phone syncs holds none of it.
    let synced: SyncResponse = w
        .rosa
        .post(
            family_paths::SYNC,
            &SyncRequest {
                space: w.space.clone(),
                cursor: 0,
                ops: Vec::new(),
            },
        )
        .await
        .unwrap();
    let everything = serde_json::to_string(&synced).unwrap();
    assert!(!everything.contains("Oma"));
    assert!(!everything.contains("reserv"));
}

#[tokio::test]
async fn a_member_promises_and_the_page_shows_it_taken_without_the_name() {
    let w = Wishes::start().await;
    let (_, url, token) = w.link().await;
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(true, &w.bike))
            .await,
        204
    );
    // The same again is fine, a wish that is not there is not.
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(true, &w.bike))
            .await,
        204
    );
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(true, "e-milk"))
            .await,
        404
    );
    let page = Visitor::new().get(&url, None).await.body;
    assert_eq!(page.matches("Already taken").count(), 1);
    assert!(!page.contains("grossvater"));
    let mut oma = Visitor::new();
    assert_eq!(
        oma.post(
            &w.page_of(&token, "/reserve"),
            &[("entry", &w.bike), ("name", "Oma")],
            &[]
        )
        .await
        .status,
        409
    );
}

#[tokio::test]
async fn only_who_promised_a_wish_takes_it_back_among_members() {
    let mut w = Wishes::start().await;
    let (_, _, token) = w.link().await;
    let guest = w
        .family
        .join(&w.rosa, &w.household, "tante", Role::Guest)
        .await;
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(true, &w.bike))
            .await,
        204
    );
    // The aunt, a guest, may read promises and make her own.
    let held: Reservations = guest.get(&w.reservations_path()).await.unwrap();
    assert_eq!(held.reservations.len(), 1);
    assert_eq!(
        guest
            .send(&w.reservations_path(), &promise(true, &w.bike))
            .await,
        409
    );
    assert_eq!(
        guest
            .send(&w.reservations_path(), &promise(false, &w.bike))
            .await,
        403
    );
    assert_eq!(
        guest
            .send(&w.reservations_path(), &promise(true, &w.book))
            .await,
        204
    );
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(false, &w.bike))
            .await,
        204
    );
    // Taking back what is not promised is nothing.
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(false, &w.bike))
            .await,
        204
    );
    // A promise from the page has no member behind it: a member (not the
    // owner) takes it back, for when its giver has lost the browser.
    let mut oma = Visitor::new();
    oma.post(
        &w.page_of(&token, "/reserve"),
        &[("entry", &w.bike), ("name", "Oma")],
        &[],
    )
    .await;
    assert_eq!(
        w.rosa
            .send(&w.reservations_path(), &promise(false, &w.bike))
            .await,
        403
    );
    assert_eq!(
        w.opa
            .send(&w.reservations_path(), &promise(false, &w.bike))
            .await,
        204
    );
    let held: Reservations = w.opa.get(&w.reservations_path()).await.unwrap();
    assert_eq!(held.reservations.len(), 1, "only the guest's own is left");
}

#[tokio::test]
async fn a_promise_for_a_wish_that_is_ticked_or_deleted_is_dropped() {
    let mut w = Wishes::start().await;
    let (_, url, token) = w.link().await;
    let mut oma = Visitor::new();
    for entry in [&w.bike, &w.book] {
        oma.post(
            &w.page_of(&token, "/reserve"),
            &[("entry", entry), ("name", "Oma")],
            &[],
        )
        .await;
    }
    let held: Reservations = w.opa.get(&w.reservations_path()).await.unwrap();
    assert_eq!(held.reservations.len(), 2);
    let (now, space) = (w.family.now(), w.space.clone());
    // The owner has had the book: ticked.
    w.rosa
        .write(&space, now + 10_000, "e-book", &[("done_at", json!(now))])
        .await;
    // The bike is not wanted any more: deleted.
    w.rosa.delete_record(&space, now + 20_000, "e-bike").await;
    let held: Reservations = w.opa.get(&w.reservations_path()).await.unwrap();
    assert!(held.reservations.is_empty());
    let page = oma.get(&url, None).await.body;
    assert!(!page.contains("Fahrradhelm"));
    assert!(!page.contains("Ein Buch"));
    assert!(page.contains("There is nothing on this list yet."));
    // The rows are gone, not only hidden.
    let rows = w
        .family
        .server
        .state
        .db
        .call(|conn| {
            conn.query_row("SELECT count(*) FROM wish_reservations", [], |r| {
                r.get::<_, i64>(0)
            })
        })
        .await
        .unwrap();
    assert_eq!(rows, 0);
    // A wish that comes back is free.
    w.rosa
        .write(&space, now + 30_000, "e-book", &[("done_at", json!(null))])
        .await;
    let page = Visitor::new().get(&url, None).await.body;
    assert!(page.contains("Ein Buch"));
    assert!(!page.contains("Already taken"));
}

#[tokio::test]
async fn a_form_from_another_site_cannot_promise_or_undo() {
    let w = Wishes::start().await;
    let (_, url, token) = w.link().await;
    let reserve = w.page_of(&token, "/reserve");
    let undo = w.page_of(&token, "/undo");
    let mut visitor = Visitor::new();
    let attacks: [&[(&str, &str)]; 4] = [
        &[("origin", "https://evil.example")],
        &[("origin", "null")],
        &[("sec-fetch-site", "cross-site")],
        &[("sec-fetch-site", "same-site")],
    ];
    for headers in attacks {
        let seen = visitor
            .post(&reserve, &[("entry", &w.bike), ("name", "Evil")], headers)
            .await;
        assert_eq!(seen.status, 400, "{headers:?}");
        assert!(seen.headers.get("set-cookie").is_none());
        assert_eq!(
            visitor
                .post(&undo, &[("entry", &w.bike)], headers)
                .await
                .status,
            400
        );
    }
    assert!(
        !Visitor::new()
            .get(&url, None)
            .await
            .body
            .contains("Already taken")
    );

    // Our own page's form is let through, with either header.
    let own = w.family.server.url.clone();
    let ok = visitor
        .post(
            &reserve,
            &[("entry", &w.bike), ("name", "Oma")],
            &[("origin", &own), ("sec-fetch-site", "same-origin")],
        )
        .await;
    assert_eq!(ok.status, 303);
    // Then a cross-site form cannot take that promise back, though the
    // browser sends the cookie.
    let attack = visitor
        .post(
            &undo,
            &[("entry", &w.bike)],
            &[("sec-fetch-site", "cross-site")],
        )
        .await;
    assert_eq!(attack.status, 400);
    assert!(
        Visitor::new()
            .get(&url, None)
            .await
            .body
            .contains("Already taken")
    );
}

#[tokio::test]
async fn a_source_may_try_thirty_times_an_hour_and_then_waits() {
    let w = Wishes::start().await;
    let (_, _, token) = w.link().await;
    let reserve = w.page_of(&token, "/reserve");
    let mut busy = Visitor::new().from("198.51.100.7");
    for _ in 0..30 {
        let seen = busy
            .post(&reserve, &[("entry", &w.bike), ("name", "")], &[])
            .await;
        assert_eq!(seen.status, 400);
    }
    let blocked = busy
        .post(&reserve, &[("entry", &w.bike), ("name", "Oma")], &[])
        .await;
    assert_eq!(blocked.status, 429);
    let wait: i64 = blocked.headers["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=3600).contains(&wait));
    assert!(blocked.body.contains("a lot of tries"));
    // Nothing was promised, and another source is not held up.
    let mut other = Visitor::new().from("198.51.100.8");
    assert_eq!(
        other
            .post(&reserve, &[("entry", &w.bike), ("name", "Tante")], &[])
            .await
            .status,
        303
    );
    // Undoing is no try, and an hour later the first source may again.
    w.family.server.state.clock.advance(3601);
    assert_eq!(
        busy.post(&reserve, &[("entry", &w.book), ("name", "Oma")], &[])
            .await
            .status,
        303
    );
}

#[tokio::test]
async fn a_visitor_behind_a_proxy_is_counted_by_the_address_the_proxy_saw() {
    let w = Wishes::start().await;
    let (_, _, token) = w.link().await;
    let reserve = w.page_of(&token, "/reserve");
    // Thirty tries from one address in an IPv6 network of a /64, then
    // another address of the same network.
    let mut one = Visitor::new().from("2001:db8:1:2::1");
    for _ in 0..30 {
        one.post(&reserve, &[("entry", &w.bike), ("name", "")], &[])
            .await;
    }
    let mut same_network = Visitor::new().from("2001:db8:1:2:aaaa::7");
    assert_eq!(
        same_network
            .post(&reserve, &[("entry", &w.bike), ("name", "Oma")], &[])
            .await
            .status,
        429
    );
}

#[tokio::test]
async fn the_page_of_a_list_with_no_open_wish_says_so() {
    let mut w = Wishes::start().await;
    let (now, space) = (w.family.now(), w.space.clone());
    for id in ["e-bike", "e-book"] {
        w.rosa.delete_record(&space, now + 10_000, id).await;
    }
    let (_, url, _) = w.link().await;
    let page = Visitor::new().get(&url, None).await.body;
    assert!(page.contains("There is nothing on this list yet."));
    assert!(!page.contains("<form"));
}

#[tokio::test]
async fn the_owner_stays_the_owner_after_writing_the_field_away() {
    let mut w = Wishes::start().await;
    let path = w.reservations_path();
    assert_eq!(w.opa.send(&path, &promise(true, &w.bike)).await, 204);
    let now = w.family.now();
    let space = w.space.clone();
    let me = w.rosa.person.clone();
    // The merged owner is empty for a moment, and then somebody else's.
    w.rosa
        .write(&space, now, "list1", &[("owner", json!(""))])
        .await;
    assert_eq!(w.rosa.get::<Reservations>(&path).await.unwrap_err().0, 403);
    assert_eq!(w.rosa.send(&path, &promise(false, &w.bike)).await, 403);
    let opa = w.opa.person.clone();
    w.rosa
        .write(&space, now, "list1", &[("owner", json!(opa))])
        .await;
    assert_eq!(w.rosa.get::<Reservations>(&path).await.unwrap_err().0, 403);
    // Back again, and the previous owner (Opa now) is refused as well.
    w.rosa
        .write(&space, now, "list1", &[("owner", json!(me))])
        .await;
    assert_eq!(w.opa.get::<Reservations>(&path).await.unwrap_err().0, 403);
}

#[tokio::test]
async fn the_owner_makes_no_link_to_their_own_list_but_another_adult_does() {
    let mut w = Wishes::start().await;
    let refused = w.share(&w.rosa).await.unwrap_err();
    assert_eq!(refused.0, 403);
    assert!(w.share(&w.opa).await.is_ok());
    // Not by emptying the field either.
    let now = w.family.now();
    let space = w.space.clone();
    w.rosa
        .write(&space, now, "list1", &[("owner", json!(""))])
        .await;
    assert_eq!(w.share(&w.rosa).await.unwrap_err().0, 403);
    // The owner still sees and ends the shares there are.
    let shares: WishShares = w.rosa.get(&w.shares_path()).await.unwrap();
    assert_eq!(shares.shares.len(), 1);
}
