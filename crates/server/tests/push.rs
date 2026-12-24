//! Waking phones whose app is closed, over real HTTP: who is registered, who
//! is pushed when something changes, and that a push service never makes a
//! request slow or reaches into the house. The phones' side is played by
//! `Phone`, the push service by `FakePush` (plain http on this machine, which
//! the server calls because its address is listed in `push_hosts`).

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AcceptInvitation, Household, NewHousehold, NewInvitation, PushKey, PushTarget, Role, SpaceKind,
    SyncRequest, SyncResponse, family_paths, push_paths,
};
use lafamilia_server::testing::{FakePush, TestProvider, TestServer, TestUser};
use lafamilia_server::webpush::phone::Phone;
use lafamilia_sync::{Change, Clock, Op};
use p256::ecdsa::signature::Verifier;
use p256::ecdsa::{Signature, VerifyingKey};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;

const GAP: Duration = Duration::from_millis(400);

struct Device {
    http: reqwest::Client,
    server: String,
    token: String,
    clock: Clock,
}

impl Device {
    async fn send<B: Serialize>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<&B>,
    ) -> (u16, String) {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.server))
            .bearer_auth(&self.token);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request.send().await.unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    }

    async fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> T {
        let (status, text) = self.send(reqwest::Method::POST, path, Some(body)).await;
        assert!((200..300).contains(&status), "{status}: {text}");
        serde_json::from_str(&text).unwrap()
    }

    async fn push(&self, target: &PushTarget) -> (u16, String) {
        self.send(reqwest::Method::PUT, push_paths::PUSH, Some(target))
            .await
    }

    async fn forget_push(&self) -> u16 {
        self.send::<()>(reqwest::Method::DELETE, push_paths::PUSH, None)
            .await
            .0
    }

    /// Registers a fresh phone at the endpoint.
    async fn register(&self, endpoint: &str) -> Phone {
        let phone = Phone::new();
        let (status, text) = self.push(&phone.target(endpoint)).await;
        assert_eq!(status, 204, "{text}");
        phone
    }

    async fn person(&self) -> String {
        let (_, text) = self
            .send::<()>(reqwest::Method::GET, lafamilia_api::paths::ME, None)
            .await;
        serde_json::from_str::<lafamilia_api::Me>(&text)
            .unwrap()
            .person_id
    }

    fn set(&mut self, now: u64, record: &str, value: i64) -> Op {
        Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Set {
                field: "n".to_owned(),
                value: json!(value),
            },
        }
    }

    async fn sync(&self, space: &str, ops: Vec<Op>) -> SyncResponse {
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

    /// Opens the live stream and keeps it open for as long as the result is
    /// held.
    async fn stream(&self) -> reqwest::Response {
        let mut response = self
            .http
            .get(format!("{}{}", self.server, family_paths::LIVE))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let first = response.chunk().await.unwrap().unwrap();
        assert!(String::from_utf8_lossy(&first).contains("hello"));
        response
    }

    async fn sign_out(&self) {
        let answer = self
            .http
            .post(format!("{}{}", self.server, lafamilia_api::paths::REVOKE))
            .form(&[
                ("token", self.token.as_str()),
                ("client_id", "lafamilia-android"),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(answer.status(), 200);
    }
}

struct Family {
    provider: TestProvider,
    server: TestServer,
    next_device: u64,
}

impl Family {
    /// A server whose administrator is Rosa, that may push to `hosts`.
    async fn start(hosts: &[&str]) -> (Self, Device) {
        let provider = TestProvider::start().await;
        let server = TestServer::start_pushing(&[("test", &provider)], hosts).await;
        server.state.push.set_gap(GAP);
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

    fn now(&self) -> u64 {
        self.server.state.clock.now() as u64 * 1000
    }

    /// Rosa's household, joined by Grace with the given role.
    async fn household_with(&mut self, rosa: &Device, role: Role) -> (Household, Device) {
        let household: Household = rosa
            .post(
                family_paths::HOUSEHOLDS,
                &NewHousehold {
                    name: "Hopper".to_owned(),
                },
            )
            .await;
        let grace = self.device("grace", "Grace").await;
        let invitation: lafamilia_api::Invitation = rosa
            .post(
                &format!(
                    "{}/{}{}",
                    family_paths::HOUSEHOLDS,
                    household.id,
                    family_paths::INVITATIONS_SUFFIX
                ),
                &NewInvitation { role },
            )
            .await;
        let _: Household = grace
            .post(
                family_paths::ACCEPT_INVITATION,
                &AcceptInvitation {
                    code: invitation.code,
                },
            )
            .await;
        (household, grace)
    }

    /// How many targets the database holds.
    async fn targets(&self) -> i64 {
        self.server
            .state
            .db
            .call(|conn| conn.query_row("SELECT count(*) FROM push_targets", [], |r| r.get(0)))
            .await
            .unwrap()
    }

    async fn failures(&self, endpoint_part: &str) -> Option<i64> {
        let like = format!("%{endpoint_part}");
        self.server
            .state
            .db
            .call(move |conn| {
                conn.query_row(
                    "SELECT failures FROM push_targets WHERE endpoint LIKE ?1",
                    [like],
                    |r| r.get(0),
                )
                .map(Some)
                .or_else(|e| match e {
                    rusqlite::Error::QueryReturnedNoRows => Ok(None),
                    e => Err(e),
                })
            })
            .await
            .unwrap()
    }
}

fn household_space(household: &Household) -> String {
    household
        .spaces
        .iter()
        .find(|space| space.kind == SpaceKind::Household)
        .unwrap()
        .id
        .clone()
}

/// The names of the paths a push service was sent to, once each.
fn paths(push: &FakePush) -> BTreeSet<String> {
    push.received().into_iter().map(|r| r.path).collect()
}

async fn quiet_for(push: &FakePush, count: usize) {
    tokio::time::sleep(GAP * 2).await;
    assert_eq!(push.received().len(), count, "{:?}", paths(push));
}

fn short(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|n| format!("/{n}")).collect()
}

// --- registering ------------------------------------------------------------

#[tokio::test]
async fn a_sign_in_has_one_push_target_and_a_new_one_replaces_it() {
    let (family, rosa) = Family::start(&["127.0.0.1"]).await;
    let push = FakePush::start().await;
    rosa.register(&push.endpoint("first")).await;
    rosa.register(&push.endpoint("second")).await;
    assert_eq!(family.targets().await, 1);
    assert_eq!(family.failures("second").await, Some(0));
    assert_eq!(family.failures("first").await, None);

    // Another sign-in of the same person has its own.
    let mut family = family;
    let phone = family.device("rosa", "Rosa").await;
    phone.register(&push.endpoint("phone")).await;
    assert_eq!(family.targets().await, 2);

    // Forgetting is for this sign-in only, and having none is no error.
    assert_eq!(phone.forget_push().await, 204);
    assert_eq!(phone.forget_push().await, 204);
    assert_eq!(family.targets().await, 1);
    assert_eq!(family.failures("second").await, Some(0));
}

#[tokio::test]
async fn a_push_target_must_be_a_short_https_address_with_real_keys() {
    let provider = TestProvider::start().await;
    // Nothing is listed, so nothing on this machine is allowed either.
    let server = TestServer::start(&[("test", &provider)]).await;
    provider.set_user(TestUser::new("rosa", "Rosa"));
    server.claim().await;
    let rosa = Device {
        http: reqwest::Client::new(),
        server: server.url.clone(),
        token: server.access_token().await,
        clock: Clock::new(2),
    };
    let phone = Phone::new();
    let good = phone.target("https://push.example.org/up/abc");
    assert_eq!(rosa.push(&good).await.0, 204);

    let refused = |target: PushTarget| {
        let rosa = &rosa;
        async move { rosa.push(&target).await }
    };
    let with = |endpoint: &str| PushTarget {
        endpoint: endpoint.to_owned(),
        ..good.clone()
    };
    for endpoint in [
        "http://push.example.org/up/abc",
        "ftp://push.example.org/up",
        "push.example.org/up",
        "https://",
        "https://user:secret@push.example.org/up",
        "https://127.0.0.1/up",
        "https://[::1]/up",
        "https://10.1.2.3/up",
        "https://192.168.1.20:8443/up",
        "https://169.254.169.254/latest/meta-data",
        "https://100.64.0.7/up",
        "https://[fd00::1]/up",
        "https://[fe80::1]/up",
        "https://[::ffff:10.0.0.1]/up",
        "https://224.0.0.1/up",
    ] {
        let (status, text) = refused(with(endpoint)).await;
        assert_eq!(status, 400, "{endpoint}: {text}");
        assert!(text.contains("invalid_push_endpoint"), "{endpoint}: {text}");
    }
    let long = format!("https://push.example.org/{}", "a".repeat(1000));
    assert_eq!(refused(with(&long)).await.0, 400);
    let just = format!("https://push.example.org/{}", "a".repeat(1000 - 25));
    assert_eq!(just.len(), 1000);
    assert_eq!(refused(with(&just)).await.0, 204);

    let key = |bytes: Vec<u8>| URL_SAFE_NO_PAD.encode(bytes);
    let mut compressed = URL_SAFE_NO_PAD.decode(&good.public_key).unwrap();
    compressed.truncate(33);
    let mut off_curve = vec![4u8];
    off_curve.extend_from_slice(&[7u8; 64]);
    for (public_key, auth) in [
        (key(compressed), good.auth.clone()),
        (key(off_curve), good.auth.clone()),
        (key(vec![4u8; 65]), good.auth.clone()),
        ("not base64!".to_owned(), good.auth.clone()),
        (good.public_key.clone(), key(vec![1u8; 15])),
        (good.public_key.clone(), key(vec![1u8; 17])),
        (good.public_key.clone(), String::new()),
    ] {
        let target = PushTarget {
            endpoint: good.endpoint.clone(),
            public_key: public_key.clone(),
            auth: auth.clone(),
        };
        let (status, text) = refused(target).await;
        assert_eq!(status, 400, "{public_key} {auth}: {text}");
        assert!(text.contains("invalid_push_keys"), "{text}");
    }
    // Nothing refused replaced the good one.
    let rows: i64 = server
        .state
        .db
        .call(|conn| conn.query_row("SELECT count(*) FROM push_targets", [], |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn the_push_routes_need_a_signed_in_person_and_the_key_stays_the_same() {
    let (family, rosa) = Family::start(&[]).await;
    let anonymous = reqwest::Client::new();
    let url = |path: &str| format!("{}{path}", family.server.url);
    assert_eq!(
        anonymous
            .get(url(push_paths::KEY))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(
        anonymous
            .delete(url(push_paths::PUSH))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    let phone = Phone::new();
    assert_eq!(
        anonymous
            .put(url(push_paths::PUSH))
            .json(&phone.target("https://push.example.org/x"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );

    let (status, text) = rosa
        .send::<()>(reqwest::Method::GET, push_paths::KEY, None)
        .await;
    assert_eq!(status, 200);
    let key: PushKey = serde_json::from_str(&text).unwrap();
    let bytes = URL_SAFE_NO_PAD.decode(&key.public_key).unwrap();
    assert_eq!((bytes.len(), bytes[0]), (65, 4));
    let (_, again) = rosa
        .send::<()>(reqwest::Method::GET, push_paths::KEY, None)
        .await;
    assert_eq!(serde_json::from_str::<PushKey>(&again).unwrap(), key);
}

// --- who is pushed ----------------------------------------------------------

#[tokio::test]
async fn a_change_wakes_the_other_sign_ins_of_the_space_and_nobody_else() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let rosa_phone = family.device("rosa", "Rosa").await;
    let eve = family.device("eve", "Eve").await;
    let push = FakePush::start().await;
    for (name, device) in [
        ("rosa", &rosa),
        ("phone", &rosa_phone),
        ("grace", &grace),
        ("eve", &eve),
    ] {
        device.register(&push.endpoint(name)).await;
    }
    let now = family.now();
    let op = rosa.set(now, "note-1", 1);
    rosa.sync(&household_space(&household), vec![op]).await;

    assert!(push.wait_for(2, Duration::from_secs(5)).await);
    quiet_for(&push, 2).await;
    // Not the device that did it, not somebody who is no member.
    assert_eq!(paths(&push), short(&["phone", "grace"]));
}

#[tokio::test]
async fn a_sync_that_stores_nothing_new_wakes_nobody() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    let space = household_space(&household);
    let now = family.now();
    let op = rosa.set(now, "note-1", 1);
    rosa.sync(&space, vec![op.clone()]).await;
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    tokio::time::sleep(GAP * 2).await;
    // The same operation again is stored already.
    rosa.sync(&space, vec![op]).await;
    quiet_for(&push, 1).await;
}

#[tokio::test]
async fn a_device_with_an_open_stream_is_not_pushed() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    let space = household_space(&household);
    let open = grace.stream().await;
    let now = family.now();
    let op = rosa.set(now, "note-1", 1);
    rosa.sync(&space, vec![op]).await;
    quiet_for(&push, 0).await;

    // Closed, it is pushed again.
    drop(open);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let op = rosa.set(family.now(), "note-1", 2);
    rosa.sync(&space, vec![op]).await;
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
}

#[tokio::test]
async fn a_sign_in_that_ended_is_not_pushed() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    assert_eq!(family.targets().await, 1);
    grace.sign_out().await;
    // The target went with the sign-in.
    assert_eq!(family.targets().await, 0);
    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&household_space(&household), vec![op]).await;
    quiet_for(&push, 0).await;
}

#[tokio::test]
async fn somebody_who_was_removed_is_told_of_it_and_then_nothing_more() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    let grace_id = grace.person().await;
    let (status, text) = rosa
        .send::<()>(
            reqwest::Method::DELETE,
            &format!(
                "{}/{}{}/{grace_id}",
                family_paths::HOUSEHOLDS,
                household.id,
                family_paths::MEMBERS_SUFFIX
            ),
            None,
        )
        .await;
    assert!((200..300).contains(&status), "{status} {text}");
    // She hears that she is out, so that her phone learns it.
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    tokio::time::sleep(GAP * 2).await;

    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&household_space(&household), vec![op]).await;
    quiet_for(&push, 1).await;
}

#[tokio::test]
async fn somebody_joining_wakes_the_other_sign_ins_of_the_household() {
    let (mut family, rosa) = Family::start(&["127.0.0.1"]).await;
    let push = FakePush::start().await;
    let rosa_phone = family.device("rosa", "Rosa").await;
    rosa_phone.register(&push.endpoint("phone")).await;
    let (_household, grace) = family.household_with(&rosa, Role::Adult).await;
    grace.register(&push.endpoint("grace")).await;
    // Grace's joining came before her phone had a target; Rosa's phone has
    // one, and heard of it.
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    assert_eq!(paths(&push), short(&["phone"]));
}

// --- how it is sent ---------------------------------------------------------

#[tokio::test]
async fn a_burst_of_changes_is_one_push_now_and_one_at_the_end() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    let space = household_space(&household);
    for n in 0..6 {
        let op = rosa.set(family.now(), "note-1", n);
        rosa.sync(&space, vec![op]).await;
    }
    let sent = Instant::now();
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    assert_eq!(push.received().len(), 1, "the first goes at once");
    // The last change is not lost: one more follows when the gap is over.
    assert!(push.wait_for(2, Duration::from_secs(5)).await);
    assert!(sent.elapsed() < GAP * 3);
    quiet_for(&push, 2).await;
}

#[tokio::test]
async fn every_push_is_the_same_few_bytes_whatever_the_reason() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let push = FakePush::start().await;
    let rosa_phone = family.device("rosa", "Rosa").await;
    let phone = rosa_phone.register(&push.endpoint("phone")).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    tokio::time::sleep(GAP * 2).await;
    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&household_space(&household), vec![op]).await;
    assert!(push.wait_for(2, Duration::from_secs(5)).await);
    let _ = grace;

    let received = push.received();
    let texts: Vec<_> = received
        .iter()
        .map(|r| phone.open(&r.body).expect("it is for this phone"))
        .collect();
    // A joined household and a changed space look alike.
    assert_eq!(texts[0], texts[1]);
    assert!(texts[0].len() <= 8, "{texts:?}");
    assert_eq!(received[0].body.len(), received[1].body.len());

    let first = &received[0];
    let header = |name: &str| first.headers[name].to_str().unwrap().to_owned();
    assert_eq!(header("ttl"), "86400");
    assert_eq!(header("topic"), "sync");
    assert_eq!(header("urgency"), "normal");
    assert_eq!(header("content-encoding"), "aes128gcm");

    // The server proves who it is with the key it publishes.
    let (_, text) = rosa
        .send::<()>(reqwest::Method::GET, push_paths::KEY, None)
        .await;
    let key: PushKey = serde_json::from_str(&text).unwrap();
    let authorization = header("authorization");
    let rest = authorization.strip_prefix("vapid t=").unwrap();
    let (token, k) = rest.split_once(", k=").unwrap();
    assert_eq!(k, key.public_key);
    let parts: Vec<&str> = token.split('.').collect();
    let claims: serde_json::Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
    assert!(
        claims["aud"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    let expires = claims["exp"].as_i64().unwrap();
    let now = family.server.state.clock.now();
    assert!(
        expires > now && expires <= now + 24 * 3600,
        "{expires} {now}"
    );
    let verifying =
        VerifyingKey::from_sec1_bytes(&URL_SAFE_NO_PAD.decode(&key.public_key).unwrap()).unwrap();
    let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(parts[2]).unwrap()).unwrap();
    verifying
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
        .unwrap();
}

#[tokio::test]
async fn a_push_service_that_forgot_the_endpoint_ends_the_target() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    push.answer_with(410);
    let space = household_space(&household);
    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&space, vec![op]).await;
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    for _ in 0..50 {
        if family.targets().await == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(family.targets().await, 0);
    // The person's sign-in is untouched: only the target went.
    assert!(!grace.person().await.is_empty());
    tokio::time::sleep(GAP).await;
    let op = rosa.set(family.now(), "note-1", 2);
    rosa.sync(&space, vec![op]).await;
    quiet_for(&push, 1).await;
}

#[tokio::test]
async fn other_failures_are_counted_and_a_success_starts_the_count_again() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    grace.register(&push.endpoint("grace")).await;
    let space = household_space(&household);
    push.answer_with(503);
    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&space, vec![op]).await;
    for _ in 0..50 {
        if family.failures("grace").await == Some(1) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(family.failures("grace").await, Some(1));

    push.answer_with(201);
    tokio::time::sleep(GAP * 2).await;
    let op = rosa.set(family.now(), "note-1", 2);
    rosa.sync(&space, vec![op]).await;
    for _ in 0..50 {
        if family.failures("grace").await == Some(0) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(family.failures("grace").await, Some(0));
    assert_eq!(push.received().len(), 2);
}

#[tokio::test]
async fn a_dead_push_service_does_not_slow_the_request_that_caused_the_push() {
    let (mut family, mut rosa) = Family::start(&["127.0.0.1"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    push.hang(true);
    grace.register(&push.endpoint("grace")).await;
    let space = household_space(&household);
    let started = Instant::now();
    for n in 0..5 {
        let op = rosa.set(family.now(), "note-1", n);
        rosa.sync(&space, vec![op]).await;
    }
    // The service took the first request and never answers; the five
    // requests did not wait for it.
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
}

// --- the house stays closed ---------------------------------------------------

#[tokio::test]
async fn a_name_that_leads_into_the_house_is_never_called() {
    // Nothing is listed: `localhost` is a name that people choose and that
    // resolves to this machine, as the name of a device at home would.
    let provider = TestProvider::start().await;
    let server = TestServer::start_pushing(&[("test", &provider)], &[]).await;
    server.state.push.set_gap(GAP);
    provider.set_user(TestUser::new("rosa", "Rosa"));
    server.claim().await;
    let mut family = Family {
        provider,
        server,
        next_device: 1,
    };
    let mut rosa = family.device("rosa", "Rosa").await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    // https at registration: a name is no reason to refuse yet.
    let phone = Phone::new();
    let endpoint = push.named_endpoint("grace").replace("http://", "https://");
    assert_eq!(grace.push(&phone.target(&endpoint)).await.0, 204);
    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&household_space(&household), vec![op]).await;
    for _ in 0..60 {
        if family.failures("grace").await == Some(1) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        family.failures("grace").await,
        Some(1),
        "it was tried and refused"
    );
    assert!(push.received().is_empty());
}

#[tokio::test]
async fn a_listed_name_is_called_though_it_leads_into_the_house() {
    let (mut family, mut rosa) = Family::start(&["localhost"]).await;
    let (household, grace) = family.household_with(&rosa, Role::Adult).await;
    let push = FakePush::start().await;
    // Plain http is for listed hosts of a development server only.
    grace.register(&push.named_endpoint("grace")).await;
    let op = rosa.set(family.now(), "note-1", 1);
    rosa.sync(&household_space(&household), vec![op]).await;
    assert!(push.wait_for(1, Duration::from_secs(5)).await);
    // A host that is not listed does not get that.
    let phone = Phone::new();
    let (status, _) = grace.push(&phone.target("http://127.0.0.1:9/up")).await;
    assert_eq!(status, 400);
}
