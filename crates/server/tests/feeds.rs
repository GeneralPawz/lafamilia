//! Secret calendar feeds over real HTTP: who may make them, what a link
//! shows, and when it stops working.

use lafamilia_api::{
    AcceptInvitation, ErrorBody, Feed, Feeds, Household, Invitation, NewFeed, NewHousehold,
    NewInvitation, Role, SpaceKind, SyncRequest, SyncResponse, family_paths,
};
use lafamilia_model::Day;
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

    async fn make_feed(
        &self,
        space: &str,
        name: &str,
        person: Option<&str>,
    ) -> Result<Feed, (u16, String)> {
        self.make_feed_with(space, name, person, false).await
    }

    async fn make_feed_with(
        &self,
        space: &str,
        name: &str,
        person: Option<&str>,
        tasks: bool,
    ) -> Result<Feed, (u16, String)> {
        self.post(
            &format!("/v1/spaces/{space}/feeds"),
            &NewFeed {
                name: name.to_owned(),
                person: person.map(str::to_owned),
                tasks,
            },
        )
        .await
    }

    async fn feeds(&self, space: &str) -> Result<Vec<Feed>, (u16, String)> {
        self.get::<Feeds>(&format!("/v1/spaces/{space}/feeds"))
            .await
            .map(|f| f.feeds)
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

    /// The link's path, read without signing in.
    async fn read(&self, url: &str) -> reqwest::Response {
        reqwest::Client::new().get(url).send().await.unwrap()
    }

    async fn read_text(&self, url: &str) -> String {
        let response = self.read(url).await;
        assert_eq!(response.status(), 200, "{url}");
        response.text().await.unwrap()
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

/// The day, `days` from the server's today, as text.
fn day_in(family: &Family, days: i64) -> String {
    let today = Day::from_epoch_days(family.server.state.clock.now() / 86_400).unwrap();
    today.plus_days(days).unwrap().to_string()
}

fn lunch(day: &str, title: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("kind", json!("event")),
        ("title", json!(title)),
        ("start_day", json!(day)),
        ("start_time", json!("12:00")),
        ("end_day", json!(day)),
        ("end_time", json!("13:00")),
        ("zone", json!("Europe/Berlin")),
    ]
}

#[tokio::test]
async fn a_feed_shows_the_calendar_with_umlauts_and_stable_uids() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let day = day_in(&family, 3);
    let mut fields = lunch(&day, "Mittagessen bei Oma Müller");
    fields.push(("note", json!("Käsekuchen, Grüße; bitte pünktlich")));
    fields.push(("place", json!("Köln")));
    rosa.write(&space, family.now(), "e1", &fields).await;
    rosa.write(
        &space,
        family.now(),
        "b1",
        &[
            ("kind", json!("birthday")),
            ("name", json!("Zoë")),
            ("born", json!(format!("2020-{}", &day[5..]))),
        ],
    )
    .await;
    // Something that is no calendar record at all.
    rosa.write(
        &space,
        family.now(),
        "t1",
        &[("kind", json!("task")), ("title", json!("Müll raus"))],
    )
    .await;

    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let url = feed.url.clone().unwrap();
    assert!(url.starts_with(&family.server.url));
    assert!(url.contains("/v1/feeds/lff_") && url.ends_with(".ics"));

    let response = family.read(&url).await;
    assert_eq!(response.status(), 200);
    let headers = response.headers().clone();
    assert_eq!(headers["content-type"], "text/calendar; charset=utf-8");
    assert_eq!(headers["cache-control"], "private, max-age=900");
    assert_eq!(headers["referrer-policy"], "no-referrer");
    let body = response.text().await.unwrap();
    assert!(body.starts_with("BEGIN:VCALENDAR\r\n"));
    assert!(body.contains("X-WR-CALNAME:Familie"));
    // Folded lines are put together again before they are compared.
    let unfolded = body.replace("\r\n ", "");
    assert!(unfolded.contains("SUMMARY:Mittagessen bei Oma Müller"));
    assert!(unfolded.contains("LOCATION:Köln"));
    assert!(unfolded.contains(r"DESCRIPTION:Käsekuchen\, Grüße\; bitte pünktlich"));
    assert!(unfolded.contains(&format!("UID:e1-{day}@lafamilia")));
    assert!(unfolded.contains(&format!("UID:b1-{day}@lafamilia")));
    assert!(unfolded.contains("SUMMARY:\u{1f382} Zoë (6)"));
    assert!(!unfolded.contains("Müll raus"));
    // The same feed twice is the same file.
    assert_eq!(family.read_text(&url).await, body);
}

#[tokio::test]
async fn an_unknown_link_and_an_ended_one_are_answered_alike() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let url = feed.url.clone().unwrap();
    assert_eq!(family.read(&url).await.status(), 200);

    assert_eq!(
        rosa.delete(&format!("/v1/spaces/{space}/feeds/{}", feed.id))
            .await,
        204
    );
    let ended = family.read(&url).await;
    let unknown = family
        .read(&format!(
            "{}/v1/feeds/lff_{}.ics",
            family.server.url,
            "A".repeat(43)
        ))
        .await;
    let nonsense = family
        .read(&format!("{}/v1/feeds/whatever.ics", family.server.url))
        .await;
    let no_suffix = family
        .read(&format!("{}/v1/feeds/{}", family.server.url, "lff_abc"))
        .await;
    for response in [ended, unknown, nonsense, no_suffix] {
        assert_eq!(response.status(), 404);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["referrer-policy"], "no-referrer");
        assert_eq!(response.text().await.unwrap(), "not found");
    }
    assert!(rosa.feeds(&space).await.unwrap().is_empty());
    assert_eq!(
        rosa.delete(&format!("/v1/spaces/{space}/feeds/{}", feed.id))
            .await,
        404
    );
}

#[tokio::test]
async fn the_link_is_shown_once_and_the_database_keeps_only_a_digest() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let url = feed.url.clone().unwrap();
    let token = url
        .rsplit('/')
        .next()
        .unwrap()
        .strip_suffix(".ics")
        .unwrap()
        .to_owned();

    let listed = rosa.feeds(&space).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, feed.id);
    assert_eq!(listed[0].url, None);
    assert_eq!(listed[0].last_read_ms, None);
    family.read_text(&url).await;
    assert!(rosa.feeds(&space).await.unwrap()[0].last_read_ms.is_some());

    let token_in_db = token.clone();
    let stored = family
        .server
        .state
        .db
        .call(move |conn| {
            let rows: Vec<String> = conn
                .prepare("SELECT * FROM feeds")?
                .query_map([], |row| {
                    let mut all = String::new();
                    for i in 0..row.as_ref().column_count() {
                        match row.get_ref(i)? {
                            rusqlite::types::ValueRef::Text(t)
                            | rusqlite::types::ValueRef::Blob(t) => {
                                all.push_str(&String::from_utf8_lossy(t))
                            }
                            _ => {}
                        }
                    }
                    Ok(all)
                })?
                .collect::<Result<_, _>>()?;
            Ok(rows.iter().filter(|r| r.contains(&token_in_db)).count())
        })
        .await
        .unwrap();
    assert_eq!(stored, 0);
}

#[tokio::test]
async fn guests_and_children_make_no_links_and_outsiders_see_no_space() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let guest = family.join(&rosa, &household, "guest", Role::Guest).await;
    let child = family.join(&rosa, &household, "child", Role::Child).await;
    let teen = family.join(&rosa, &household, "teen", Role::Teen).await;
    let outsider = family.device("outsider", "Outsider").await;

    for refused in [&guest, &child] {
        assert_eq!(
            refused.make_feed(&space, "x", None).await.unwrap_err(),
            (403, "forbidden".to_owned())
        );
        assert_eq!(refused.feeds(&space).await.unwrap_err().0, 403);
        assert_eq!(
            refused
                .delete(&format!("/v1/spaces/{space}/feeds/some"))
                .await,
            403
        );
    }
    assert_eq!(
        outsider.make_feed(&space, "x", None).await.unwrap_err(),
        (404, "not_found".to_owned())
    );
    assert_eq!(outsider.feeds(&space).await.unwrap_err().0, 404);
    // Not even somebody else's personal space.
    let personal = space_of(&household, SpaceKind::Personal);
    assert_eq!(
        teen.make_feed(&personal, "x", None).await.unwrap_err().0,
        404
    );
    assert!(teen.make_feed(&space, "Meins", None).await.is_ok());
    // No token, no feed.
    let anonymous = reqwest::Client::new()
        .get(format!("{}/v1/spaces/{space}/feeds", family.server.url))
        .send()
        .await
        .unwrap();
    assert_eq!(anonymous.status(), 401);
}

#[tokio::test]
async fn members_see_their_own_feeds_and_an_admin_all() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let grace = family.join(&rosa, &household, "grace", Role::Adult).await;
    let ada = family.join(&rosa, &household, "ada", Role::Adult).await;
    let graces = grace.make_feed(&space, "Grace", None).await.unwrap();
    let adas = ada.make_feed(&space, "Ada", None).await.unwrap();
    let rosas = rosa.make_feed(&space, "Rosa", None).await.unwrap();

    let names = |feeds: Vec<Feed>| feeds.into_iter().map(|f| f.name).collect::<Vec<_>>();
    assert_eq!(names(grace.feeds(&space).await.unwrap()), ["Grace"]);
    assert_eq!(
        names(rosa.feeds(&space).await.unwrap()),
        ["Grace", "Ada", "Rosa"]
    );

    // Grace cannot end Ada's feed, and finds out nothing about it.
    assert_eq!(
        grace
            .delete(&format!("/v1/spaces/{space}/feeds/{}", adas.id))
            .await,
        404
    );
    assert_eq!(family.read(adas.url.as_ref().unwrap()).await.status(), 200);
    // The admin ends Grace's.
    assert_eq!(
        rosa.delete(&format!("/v1/spaces/{space}/feeds/{}", graces.id))
            .await,
        204
    );
    assert_eq!(
        family.read(graces.url.as_ref().unwrap()).await.status(),
        404
    );
    assert_eq!(
        ada.delete(&format!("/v1/spaces/{space}/feeds/{}", adas.id))
            .await,
        204
    );
    assert_eq!(names(rosa.feeds(&space).await.unwrap()), ["Rosa"]);
    assert_eq!(family.read(rosas.url.as_ref().unwrap()).await.status(), 200);
}

#[tokio::test]
async fn a_person_has_at_most_twenty_feeds_in_a_space() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    for i in 0..20 {
        rosa.make_feed(&space, &format!("Feed {i}"), None)
            .await
            .unwrap();
    }
    assert_eq!(
        rosa.make_feed(&space, "One more", None).await.unwrap_err(),
        (409, "too_many_feeds".to_owned())
    );
    // Her personal space has a count of its own.
    let personal = space_of(&household, SpaceKind::Personal);
    assert!(rosa.make_feed(&personal, "Mine", None).await.is_ok());
    assert_eq!(
        rosa.make_feed(&space, " ", None).await.unwrap_err().1,
        "invalid_name"
    );
}

#[tokio::test]
async fn a_feed_stops_when_its_creator_leaves_the_household_or_is_demoted() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let grace = family.join(&rosa, &household, "grace", Role::Adult).await;
    let feed = grace.make_feed(&space, "Grace", None).await.unwrap();
    let url = feed.url.unwrap();
    assert_eq!(family.read(&url).await.status(), 200);

    let (household_id, person) = (household.id.clone(), grace.person.clone());
    let set_role = |role: &'static str| {
        let (household_id, person) = (household_id.clone(), person.clone());
        let db = family.server.state.db.clone();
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
    set_role("guest").await;
    assert_eq!(family.read(&url).await.status(), 404);
    set_role("adult").await;
    assert_eq!(family.read(&url).await.status(), 200);

    family
        .server
        .state
        .db
        .call(move |conn| {
            conn.execute(
                "DELETE FROM members WHERE household_id = ?1 AND person_id = ?2",
                [&household_id, &person],
            )
        })
        .await
        .unwrap();
    assert_eq!(family.read(&url).await.status(), 404);
}

#[tokio::test]
async fn a_feed_of_a_person_shows_what_concerns_them_and_every_birthday() {
    let (mut family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let grace = family.join(&rosa, &household, "grace", Role::Adult).await;
    let day = day_in(&family, 5);
    let now = family.now();
    let mut mine = lunch(&day, "Rosas Termin");
    mine.push(("who", json!([rosa.person])));
    let mut hers = lunch(&day, "Graces Termin");
    hers.push(("who", json!([grace.person])));
    rosa.write(&space, now, "mine", &mine).await;
    rosa.write(&space, now, "hers", &hers).await;
    rosa.write(&space, now, "all", &lunch(&day, "Für alle"))
        .await;
    rosa.write(
        &space,
        now,
        "b",
        &[
            ("kind", json!("birthday")),
            ("name", json!("Oma")),
            ("born", json!("--01-02")),
        ],
    )
    .await;

    let for_grace = rosa
        .make_feed(&space, "Grace", Some(&grace.person))
        .await
        .unwrap();
    assert_eq!(for_grace.person.as_deref(), Some(grace.person.as_str()));
    let text = family.read_text(for_grace.url.as_ref().unwrap()).await;
    assert!(text.contains("Graces Termin") && text.contains("Für alle"));
    assert!(!text.contains("Rosas Termin"));
    assert!(text.contains("Oma"));

    let everything = rosa.make_feed(&space, "Alle", None).await.unwrap();
    let text = family.read_text(everything.url.as_ref().unwrap()).await;
    assert!(text.contains("Rosas Termin") && text.contains("Graces Termin"));

    // A person who is not in the household cannot be filtered by.
    let stranger = family.device("stranger", "Stranger").await;
    assert_eq!(
        rosa.make_feed(&space, "x", Some(&stranger.person))
            .await
            .unwrap_err(),
        (400, "invalid_person".to_owned())
    );
}

#[tokio::test]
async fn a_feed_shows_nothing_of_other_spaces_and_nothing_deleted_or_skipped() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let personal = space_of(&household, SpaceKind::Personal);
    let other = family.household(&rosa).await;
    let elsewhere = space_of(&other, SpaceKind::Household);
    let now = family.now();
    let day = day_in(&family, 2);
    rosa.write(&space, now, "here", &lunch(&day, "Hier")).await;
    rosa.write(&elsewhere, now, "there", &lunch(&day, "Anderswo"))
        .await;
    rosa.write(&personal, now, "mine", &lunch(&day, "Privat"))
        .await;
    // The same record id in two spaces is two records.
    rosa.write(&elsewhere, now, "here", &lunch(&day, "Gleiche Nummer"))
        .await;
    rosa.write(&space, now, "gone", &lunch(&day, "Gelöscht"))
        .await;
    rosa.delete_record(&space, now, "gone").await;
    let mut repeating = lunch(&day, "Täglich");
    repeating.push(("repeat", json!({"unit": "day", "every": 1})));
    rosa.write(&space, now, "daily", &repeating).await;
    let skipped = format!("skip_{}", day_in(&family, 3));
    rosa.write(&space, now, "daily", &[(skipped.as_str(), json!(true))])
        .await;

    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let text = family.read_text(feed.url.as_ref().unwrap()).await;
    assert!(text.contains("SUMMARY:Hier"));
    for hidden in ["Anderswo", "Privat", "Gleiche Nummer", "Gelöscht"] {
        assert!(!text.contains(hidden), "{hidden}");
    }
    assert!(text.contains(&format!("UID:daily-{day}@lafamilia")));
    assert!(!text.contains(&format!("UID:daily-{}@lafamilia", day_in(&family, 3))));
    assert!(text.contains(&format!("UID:daily-{}@lafamilia", day_in(&family, 4))));
    // The window: 31 days back and 400 ahead, from the day the series began.
    assert!(text.contains(&format!("UID:daily-{}@lafamilia", day_in(&family, 400))));
    assert!(!text.contains(&format!("UID:daily-{}@lafamilia", day_in(&family, 401))));

    // Her personal space is a feed of its own.
    let own = rosa.make_feed(&personal, "Privat", None).await.unwrap();
    let text = family.read_text(own.url.as_ref().unwrap()).await;
    assert!(text.contains("Privat") && !text.contains("SUMMARY:Hier"));
}

#[tokio::test]
async fn a_repeating_event_keeps_its_time_through_summer_time_in_the_file() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let now = family.now();
    // Clocks go forward in Berlin on 2027-03-28.
    let mut weekly = lunch("2027-03-22", "Chor");
    weekly.push(("repeat", json!({"unit": "week", "every": 1})));
    rosa.write(&space, now, "chor", &weekly).await;
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let url = feed.url.unwrap();

    let target = Day::new(2027, 3, 20).unwrap().epoch_days() * 86_400;
    family
        .server
        .state
        .clock
        .advance(target - family.server.state.clock.now());
    let text = family.read_text(&url).await;
    // 12:00 in Berlin is 11:00 UTC in winter and 10:00 UTC in summer.
    assert!(text.contains("UID:chor-2027-03-22@lafamilia"));
    let start = |day: &str| {
        let at = text.find(&format!("UID:chor-{day}@lafamilia")).unwrap();
        let rest = &text[at..];
        let line = rest.lines().find(|l| l.starts_with("DTSTART:")).unwrap();
        line.trim().to_owned()
    };
    assert_eq!(start("2027-03-22"), "DTSTART:20270322T110000Z");
    assert_eq!(start("2027-03-29"), "DTSTART:20270329T100000Z");
    assert_eq!(start("2027-04-05"), "DTSTART:20270405T100000Z");
}

#[tokio::test]
async fn a_part_of_a_link_is_no_key() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let token = feed.url.unwrap();
    let token = token
        .rsplit('/')
        .next()
        .unwrap()
        .trim_end_matches(".ics")
        .to_owned();
    // A copy of the token that is not the whole token is no key.
    for cut in [&token[..token.len() - 1], &token[..10], "lff_"] {
        let response = family
            .read(&format!("{}/v1/feeds/{cut}.ics", family.server.url))
            .await;
        assert_eq!(response.status(), 404);
    }
}

fn chore(name: &str, day: &str, who: &[&str]) -> Vec<(&'static str, Value)> {
    vec![
        ("kind", json!("task")),
        ("name", json!(name)),
        ("day", json!(day)),
        ("repeat", json!({"unit": "week", "every": 1})),
        ("who", json!(who)),
    ]
}

#[tokio::test]
async fn a_feed_with_tasks_lists_their_occurrences_for_the_person() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let grace = family.join(&rosa, &household, "grace", Role::Adult).await;
    let mut rosa = rosa;
    let (today, soon, week) = (day_in(&family, 0), day_in(&family, 2), day_in(&family, 7));
    // Open since three days: it shows today.
    let overdue = day_in(&family, -3);
    rosa.write(&space, family.now(), "t1", &chore("Müll", &overdue, &[]))
        .await;
    let mut timed = chore("Bad", &soon, &[&grace.person]);
    timed.push(("time", json!("17:00")));
    rosa.write(&space, family.now(), "t2", &timed).await;
    rosa.write(&space, family.now(), "t3", &chore("Erledigt", &today, &[]))
        .await;
    rosa.write(
        &space,
        family.now(),
        "d3",
        &[
            ("kind", json!("done")),
            ("task", json!("t3")),
            ("by", json!("rosa")),
            ("at", json!(family.now())),
            ("day", json!(today)),
            ("on", json!(today)),
        ],
    )
    .await;
    rosa.write(&space, family.now(), "t4", &chore("Weg", &today, &[]))
        .await;
    rosa.delete_record(&space, family.now(), "t4").await;

    let without = rosa.make_feed(&space, "Ohne", None).await.unwrap();
    let all = rosa
        .make_feed_with(&space, "Alles", None, true)
        .await
        .unwrap();
    let mine = rosa
        .make_feed_with(&space, "Meine", Some(&rosa.person), true)
        .await
        .unwrap();
    let read = |feed: &Feed| {
        let url = feed.url.clone().unwrap();
        let family = &family;
        async move { family.read_text(&url).await.replace("\r\n ", "") }
    };
    let none = read(&without).await;
    assert!(!none.contains("Müll") && !none.contains("Bad"));

    let everything = read(&all).await;
    assert!(everything.contains("SUMMARY:\u{2610} Müll"));
    assert!(everything.contains("SUMMARY:\u{2610} 17:00 Bad"));
    assert!(everything.contains("SUMMARY:\u{2611} Erledigt"));
    assert!(!everything.contains("Weg"));
    // The overdue one is on today, named by the day it was due.
    let compact = |day: &str| day.replace('-', "");
    assert!(everything.contains(&format!("UID:t1-{overdue}@lafamilia")));
    assert!(everything.contains(&format!("DTSTART;VALUE=DATE:{}", compact(&today))));
    assert!(everything.contains(&format!("UID:t3-{today}@lafamilia")));
    assert!(everything.contains(&format!("UID:t3-{week}@lafamilia")));
    assert_eq!(read(&all).await, everything, "the same file twice");

    // Bad is grace's: rosa's own feed has only what is anybody's.
    let own = read(&mine).await;
    assert!(own.contains("Müll") && own.contains("Erledigt"));
    assert!(!own.contains("Bad"));
}

/// A repeating all-day event from long ago, every day, with texts of the
/// given size.
fn daily(text: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("kind", json!("event")),
        ("title", json!(text)),
        ("note", json!(text)),
        ("place", json!(text)),
        ("start_day", json!("2020-01-01")),
        ("end_day", json!("2020-01-01")),
        ("repeat", json!({"unit": "day", "every": 1})),
    ]
}

fn count(body: &str) -> usize {
    body.matches("BEGIN:VEVENT").count()
}

#[tokio::test]
async fn the_texts_of_an_entry_are_cut_to_a_sensible_size() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    // 65,000 characters each is what one operation may hold.
    rosa.write(&space, family.now(), "ev", &daily(&"x".repeat(65_000)))
        .await;
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let body = family.read_text(&feed.url.unwrap()).await;
    let unfolded = body.replace("\r\n ", "");
    let longest = |label: &str| {
        unfolded
            .lines()
            .filter_map(|line| line.strip_prefix(label))
            .map(str::len)
            .max()
            .unwrap()
    };
    assert_eq!(longest("SUMMARY:"), 200);
    assert_eq!(longest("LOCATION:"), 200);
    assert_eq!(longest("DESCRIPTION:"), 1000);
    assert!(count(&body) > 400);
    assert!(body.len() < 1024 * 1024, "{}", body.len());
}

#[tokio::test]
async fn a_feed_has_at_most_twenty_thousand_entries() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    // 60 series of 431 days are 25,860 entries.
    for n in 0..60 {
        rosa.write(&space, family.now(), &format!("ev{n}"), &daily("Turnen"))
            .await;
    }
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let body = family.read_text(&feed.url.unwrap()).await;
    assert_eq!(count(&body), 20_000);
    assert!(body.ends_with("END:VCALENDAR\r\n"));
    // The earliest days are what stays: the file starts a month back and
    // does not reach the last days of the window.
    let last = day_in(&family, 400).replace('-', "");
    assert!(body.contains(&format!(
        "DTSTART;VALUE=DATE:{}",
        day_in(&family, -31).replace('-', "")
    )));
    assert!(!body.contains(&format!("DTSTART;VALUE=DATE:{last}")));
}

#[tokio::test]
async fn a_feed_is_at_most_eight_megabytes() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    // Entries of the largest size the texts allow, 60 series of them.
    for n in 0..60 {
        rosa.write(
            &space,
            family.now(),
            &format!("ev{n}"),
            &daily(&",".repeat(60_000)),
        )
        .await;
    }
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let body = family.read_text(&feed.url.unwrap()).await;
    assert!(body.len() <= 8 * 1024 * 1024, "{}", body.len());
    assert!(body.len() > 2 * 1024 * 1024, "{}", body.len());
    assert!(count(&body) < 20_000);
    assert!(body.ends_with("END:VCALENDAR\r\n"));
}

#[tokio::test]
async fn a_feed_that_was_just_made_is_served_again_but_never_stale() {
    let (family, mut rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let day = day_in(&family, 3);
    rosa.write(&space, family.now(), "e1", &lunch(&day, "Erstes"))
        .await;
    let feed = rosa.make_feed(&space, "Familie", None).await.unwrap();
    let url = feed.url.clone().unwrap();
    let first = family.read_text(&url).await;
    assert_eq!(family.read_text(&url).await, first);

    // A change to the calendar shows at once, and so does an ended link.
    rosa.write(&space, family.now(), "e2", &lunch(&day, "Zweites"))
        .await;
    let second = family.read_text(&url).await;
    assert!(second.contains("Zweites") && !first.contains("Zweites"));
    assert_eq!(
        rosa.delete(&format!("/v1/spaces/{space}/feeds/{}", feed.id))
            .await,
        204
    );
    assert_eq!(family.read(&url).await.status(), 404);
}
