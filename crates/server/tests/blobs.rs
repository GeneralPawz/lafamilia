//! Photos over real HTTP: who may store and read them, what is refused
//! while it streams in, the room a household has, and what the clean-up
//! deletes and keeps.

use lafamilia_api::{
    AcceptInvitation, ErrorBody, Household, Invitation, NewHousehold, NewInvitation, Role,
    SpaceKind, SyncRequest, SyncResponse, family_paths, hex_lower,
};
use lafamilia_server::testing::{TestProvider, TestServer, TestUser};
use lafamilia_sync::{Change, Clock, Op};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const DAY: i64 = 86_400;

struct Device {
    http: reqwest::Client,
    server: String,
    token: String,
    clock: Clock,
}

impl Device {
    async fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> T {
        let response = self
            .http
            .post(format!("{}{path}", self.server))
            .bearer_auth(&self.token)
            .json(body)
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{path}");
        response.json().await.unwrap()
    }

    fn url(&self, space: &str, hash: &str) -> String {
        format!("{}/v1/spaces/{space}/blobs/{hash}", self.server)
    }

    async fn put(&self, space: &str, hash: &str, bytes: Vec<u8>) -> (u16, String) {
        let response = self
            .http
            .put(self.url(space, hash))
            .bearer_auth(&self.token)
            .body(bytes)
            .send()
            .await
            .unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let code = serde_json::from_str::<ErrorBody>(&text).map_or(text, |e| e.code);
        (status, code)
    }

    /// Stores a picture under its own name and returns the name.
    async fn store(&self, space: &str, bytes: &[u8]) -> String {
        let hash = name_of(bytes);
        let (status, code) = self.put(space, &hash, bytes.to_vec()).await;
        assert!((200..300).contains(&status), "{status} {code}");
        hash
    }

    async fn get(&self, space: &str, hash: &str) -> reqwest::Response {
        self.http
            .get(self.url(space, hash))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap()
    }

    async fn head(&self, space: &str, hash: &str) -> reqwest::Response {
        self.http
            .head(self.url(space, hash))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap()
    }

    async fn write(&mut self, space: &str, now: u64, record: &str, field: &str, value: Value) {
        let op = Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Set {
                field: field.to_owned(),
                value,
            },
        };
        self.send(space, vec![op]).await;
    }

    async fn delete_record(&mut self, space: &str, now: u64, record: &str) {
        let op = Op {
            record: record.to_owned(),
            stamp: self.clock.tick(now),
            change: Change::Delete,
        };
        self.send(space, vec![op]).await;
    }

    async fn send(&self, space: &str, ops: Vec<Op>) {
        let _: SyncResponse = self
            .post(
                family_paths::SYNC,
                &SyncRequest {
                    space: space.to_owned(),
                    cursor: 0,
                    ops,
                },
            )
            .await;
    }
}

fn name_of(bytes: &[u8]) -> String {
    hex_lower(Sha256::digest(bytes).as_ref())
}

/// A JPEG's first bytes and then `size - 3` bytes that tell `seed` apart.
fn jpeg(seed: u8, size: usize) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8, 0xff];
    bytes.resize(size, seed);
    bytes
}

struct Family {
    provider: TestProvider,
    server: TestServer,
    next_device: u64,
}

impl Family {
    async fn start_with(quota_mb: Option<u64>) -> (Self, Device) {
        let provider = TestProvider::start().await;
        let server = match quota_mb {
            Some(mb) => TestServer::start_with_quota(&[("test", &provider)], mb).await,
            None => TestServer::start(&[("test", &provider)]).await,
        };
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

    async fn start() -> (Self, Device) {
        Self::start_with(None).await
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

    async fn household(&self, rosa: &Device) -> Household {
        rosa.post(
            family_paths::HOUSEHOLDS,
            &NewHousehold {
                name: "Hopper".to_owned(),
            },
        )
        .await
    }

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
            .await;
        let _: Household = other
            .post(
                family_paths::ACCEPT_INVITATION,
                &AcceptInvitation {
                    code: invitation.code,
                },
            )
            .await;
        other
    }

    /// Time has passed: the phone signs in again, as it would.
    async fn renew(&self, device: &mut Device) {
        device.token = self.server.access_token().await;
    }

    fn file(&self, space: &str, hash: &str) -> std::path::PathBuf {
        self.server
            .data_dir()
            .join("blobs")
            .join(space)
            .join(&hash[..2])
            .join(hash)
    }

    fn leftovers(&self) -> usize {
        std::fs::read_dir(self.server.data_dir().join("blobs/.tmp"))
            .unwrap()
            .count()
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

#[tokio::test]
async fn a_photo_is_stored_and_read_back_with_safe_headers() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let bytes = jpeg(7, 5_000);
    let hash = name_of(&bytes);

    let (status, _) = rosa.put(&space, &hash, bytes.clone()).await;
    assert_eq!(status, 201);

    let response = rosa.get(&space, &hash).await;
    assert_eq!(response.status(), 200);
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .map(|v| v.to_str().unwrap().to_owned())
    };
    assert_eq!(header("content-type").as_deref(), Some("image/jpeg"));
    assert_eq!(header("content-disposition").as_deref(), Some("inline"));
    assert_eq!(header("x-content-type-options").as_deref(), Some("nosniff"));
    assert_eq!(
        header("cache-control").as_deref(),
        Some("private, max-age=31536000, immutable")
    );
    assert_eq!(header("etag"), Some(format!("\"{hash}\"")));
    // Nothing that lets a browser run what it was given.
    for name in ["content-security-policy", "set-cookie", "refresh", "link"] {
        assert_eq!(header(name), None, "{name}");
    }
    assert_eq!(response.bytes().await.unwrap().as_ref(), bytes.as_slice());

    // A phone that has it asks again and is told that it is current.
    let again = rosa
        .http
        .get(rosa.url(&space, &hash))
        .bearer_auth(&rosa.token)
        .header("If-None-Match", format!("\"{hash}\""))
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), 304);

    let head = rosa.head(&space, &hash).await;
    assert_eq!(head.status(), 200);
    assert_eq!(
        head.headers()
            .get("content-length")
            .unwrap()
            .to_str()
            .unwrap(),
        "5000"
    );
    assert_eq!(
        rosa.head(&space, &name_of(b"not there")).await.status(),
        404
    );
}

#[tokio::test]
async fn a_photo_lies_in_a_closed_folder_of_its_space_under_its_name() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let hash = rosa.store(&space, &jpeg(1, 100)).await;
    let path = family.file(&space, &hash);
    assert!(path.is_file(), "{}", path.display());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
        assert_eq!(mode(&family.server.data_dir().join("blobs")), 0o700);
    }
    assert_eq!(family.leftovers(), 0);
}

#[tokio::test]
async fn storing_a_photo_twice_changes_nothing() {
    let (family, rosa) = Family::start_with(Some(1)).await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let bytes = jpeg(2, 600 * 1024);
    let hash = name_of(&bytes);
    assert_eq!(rosa.put(&space, &hash, bytes.clone()).await.0, 201);
    // Even with the room nearly gone, and from another phone of the same
    // person.
    assert_eq!(rosa.put(&space, &hash, bytes.clone()).await.0, 200);
    let rows: i64 = family
        .server
        .state
        .db
        .call(|conn| conn.query_row("SELECT count(*) FROM blobs", [], |r| r.get(0)))
        .await
        .unwrap();
    assert_eq!(rows, 1);
}

#[tokio::test]
async fn a_photo_stored_under_the_wrong_name_is_refused_and_leaves_nothing() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let wrong = name_of(&jpeg(1, 100));
    let (status, code) = rosa.put(&space, &wrong, jpeg(2, 100)).await;
    assert_eq!((status, code.as_str()), (400, "wrong_hash"));
    assert_eq!(rosa.get(&space, &wrong).await.status(), 404);
    assert!(!family.file(&space, &wrong).exists());
    assert_eq!(family.leftovers(), 0);

    // A name that is not a hash never reaches the disk.
    for bad in ["..", "ABCDEF", &"a".repeat(63), &"A".repeat(64)] {
        let (status, code) = rosa.put(&space, bad, jpeg(1, 10)).await;
        assert!(status == 400 || status == 404, "{bad}: {status} {code}");
    }
}

#[tokio::test]
async fn a_photo_over_8_mb_is_refused_by_its_announced_size() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let bytes = jpeg(3, 8 * 1024 * 1024 + 1);
    let (status, code) = rosa.put(&space, &name_of(&bytes), bytes).await;
    assert_eq!((status, code.as_str()), (413, "too_large"));
}

/// Sends a request with a body of unknown length, as a phone streaming a
/// file does, and returns the status line's number.
async fn chunked_put(url: &str, token: &str, chunks: Vec<Vec<u8>>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let url = url::Url::parse(url).unwrap();
    let mut stream = tokio::net::TcpStream::connect((url.host_str().unwrap(), url.port().unwrap()))
        .await
        .unwrap();
    let head = format!(
        "PUT {} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        url.path(),
        url.host_str().unwrap()
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    for chunk in chunks {
        let _ = stream
            .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
            .await;
        let _ = stream.write_all(&chunk).await;
        let _ = stream.write_all(b"\r\n").await;
    }
    let _ = stream.write_all(b"0\r\n\r\n").await;
    let mut answer = Vec::new();
    let _ = stream.read_to_end(&mut answer).await;
    let text = String::from_utf8_lossy(&answer);
    text.split(' ').nth(1).unwrap().parse().unwrap()
}

#[tokio::test]
async fn a_photo_that_grows_past_8_mb_while_streaming_is_refused_and_leaves_nothing() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let mut whole = jpeg(4, 1024 * 1024);
    let mut chunks = Vec::new();
    for _ in 0..8 {
        chunks.push(whole.clone());
        whole[3] = 9;
    }
    chunks.push(vec![1, 2, 3]);
    let hash = name_of(&chunks.concat());
    let status = chunked_put(&rosa.url(&space, &hash), &rosa.token, chunks).await;
    assert_eq!(status, 413);
    assert_eq!(rosa.get(&space, &hash).await.status(), 404);
    assert_eq!(family.leftovers(), 0);
}

#[tokio::test]
async fn a_file_that_is_no_photo_is_refused_whatever_it_claims() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    for bytes in [
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>1</script></svg>".to_vec(),
        b"GIF89a\x01\0\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x01D\0;".to_vec(),
        b"%PDF-1.7 not a picture".to_vec(),
        b"RIFF\x04\0\0\0WAVEfmt ".to_vec(),
        Vec::new(),
        vec![0xff],
    ] {
        let hash = name_of(&bytes);
        let response = rosa
            .http
            .put(rosa.url(&space, &hash))
            .bearer_auth(&rosa.token)
            .header("Content-Type", "image/jpeg")
            .body(bytes)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 415);
        assert_eq!(rosa.get(&space, &hash).await.status(), 404);
    }
    assert_eq!(family.leftovers(), 0);
}

#[tokio::test]
async fn a_png_and_a_webp_keep_their_own_types() {
    let (family, rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let png = rosa.store(&space, b"\x89PNG\r\n\x1a\n and the rest").await;
    let webp = rosa.store(&space, b"RIFF\x10\0\0\0WEBPVP8 more").await;
    let kind = |response: &reqwest::Response| {
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .to_owned()
    };
    assert_eq!(kind(&rosa.get(&space, &png).await), "image/png");
    assert_eq!(kind(&rosa.get(&space, &webp).await), "image/webp");
}

#[tokio::test]
async fn a_guest_reads_photos_and_cannot_add_one() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let guest = family.join(&rosa, &household, "gast", Role::Guest).await;
    let hash = rosa.store(&space, &jpeg(5, 100)).await;
    assert_eq!(guest.get(&space, &hash).await.status(), 200);
    assert_eq!(guest.head(&space, &hash).await.status(), 200);
    let other = jpeg(6, 100);
    let (status, code) = guest.put(&space, &name_of(&other), other).await;
    assert_eq!((status, code.as_str()), (403, "forbidden"));
}

#[tokio::test]
async fn somebody_outside_the_household_finds_no_space_and_no_photo() {
    let (mut family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let hash = rosa.store(&space, &jpeg(5, 100)).await;
    let stranger = family.device("fremd", "Fremd").await;
    assert_eq!(stranger.get(&space, &hash).await.status(), 404);
    assert_eq!(stranger.head(&space, &hash).await.status(), 404);
    let bytes = jpeg(8, 100);
    assert_eq!(stranger.put(&space, &name_of(&bytes), bytes).await.0, 404);
    assert_eq!(
        stranger.get("no-such-space", &hash).await.status(),
        404,
        "an unknown space answers like a foreign one"
    );

    // A member does not see the personal space of another.
    let sibling = family
        .join(&rosa, &household, "geschwister", Role::Adult)
        .await;
    let personal = space_of(&household, SpaceKind::Personal);
    let mine = rosa.store(&personal, &jpeg(9, 100)).await;
    assert_eq!(sibling.get(&personal, &mine).await.status(), 404);
    // The same bytes in another space are another photo.
    assert_eq!(sibling.get(&space, &mine).await.status(), 404);

    // And without signing in nothing is answered.
    let plain = reqwest::Client::new()
        .get(rosa.url(&space, &hash))
        .send()
        .await
        .unwrap();
    assert_eq!(plain.status(), 401);
}

#[tokio::test]
async fn a_household_cannot_keep_more_than_its_quota() {
    let (family, rosa) = Family::start_with(Some(1)).await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    rosa.store(&space, &jpeg(1, 600 * 1024)).await;
    let more = jpeg(2, 600 * 1024);
    let (status, code) = rosa.put(&space, &name_of(&more), more.clone()).await;
    assert_eq!((status, code.as_str()), (507, "quota"));
    assert!(!family.file(&space, &name_of(&more)).exists());
    assert_eq!(family.leftovers(), 0);
    // A small one still fits.
    rosa.store(&space, &jpeg(3, 100 * 1024)).await;
}

async fn has_row(family: &Family, hash: &str) -> bool {
    let hash = hash.to_owned();
    family
        .server
        .state
        .db
        .call(move |conn| {
            conn.query_row("SELECT count(*) FROM blobs WHERE hash = ?1", [hash], |r| {
                r.get::<_, i64>(0)
            })
        })
        .await
        .unwrap()
        == 1
}

#[tokio::test]
async fn a_photo_no_record_mentions_is_deleted_after_30_days() {
    let (family, mut rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let kept = rosa.store(&space, &jpeg(1, 100)).await;
    let listed = rosa.store(&space, &jpeg(2, 100)).await;
    let lost = rosa.store(&space, &jpeg(3, 100)).await;
    let dropped = rosa.store(&space, &jpeg(4, 100)).await;
    rosa.write(&space, family.now(), "recipe", "photo", json!(kept))
        .await;
    rosa.write(
        &space,
        family.now(),
        "note",
        "photos",
        json!([listed, "junk"]),
    )
    .await;
    rosa.write(&space, family.now(), "gone", "photo", json!(dropped))
        .await;
    rosa.delete_record(&space, family.now(), "gone").await;

    let clock = &family.server.state.clock;
    // The first look starts the 30 days; nothing goes yet.
    assert_eq!(family.server.state.clean_up().await.unwrap().blobs, 0);
    clock.advance(29 * DAY);
    family.renew(&mut rosa).await;
    assert_eq!(family.server.state.clean_up().await.unwrap().blobs, 0);
    assert_eq!(rosa.get(&space, &lost).await.status(), 200);

    clock.advance(2 * DAY);
    family.renew(&mut rosa).await;
    assert_eq!(family.server.state.clean_up().await.unwrap().blobs, 2);
    for hash in [&lost, &dropped] {
        assert_eq!(rosa.get(&space, hash).await.status(), 404);
        assert!(!family.file(&space, hash).exists());
        assert!(!has_row(&family, hash).await);
    }
    for hash in [&kept, &listed] {
        assert_eq!(rosa.get(&space, hash).await.status(), 200);
        assert!(family.file(&space, hash).is_file());
    }
}

#[tokio::test]
async fn a_photo_mentioned_again_before_30_days_stays() {
    let (family, mut rosa) = Family::start().await;
    let space = space_of(&family.household(&rosa).await, SpaceKind::Household);
    let hash = rosa.store(&space, &jpeg(1, 100)).await;
    let clock = &family.server.state.clock;

    family.server.state.clean_up().await.unwrap();
    clock.advance(20 * DAY);
    family.renew(&mut rosa).await;
    family.server.state.clean_up().await.unwrap();
    rosa.write(&space, family.now(), "recipe", "photo", json!(hash))
        .await;
    family.server.state.clean_up().await.unwrap();

    // The record is deleted again; the 30 days begin anew from the next look.
    rosa.delete_record(&space, family.now(), "recipe").await;
    clock.advance(20 * DAY);
    family.renew(&mut rosa).await;
    family.server.state.clean_up().await.unwrap();
    clock.advance(20 * DAY);
    family.renew(&mut rosa).await;
    assert_eq!(family.server.state.clean_up().await.unwrap().blobs, 0);
    assert_eq!(rosa.get(&space, &hash).await.status(), 200);

    clock.advance(11 * DAY);
    family.renew(&mut rosa).await;
    assert_eq!(family.server.state.clean_up().await.unwrap().blobs, 1);
    assert_eq!(rosa.get(&space, &hash).await.status(), 404);
}

#[tokio::test]
async fn the_photos_of_a_removed_household_go_with_it() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    let hash = rosa.store(&space, &jpeg(1, 100)).await;
    let id = household.id.clone();
    family
        .server
        .state
        .db
        .call(move |conn| conn.execute("DELETE FROM households WHERE id = ?1", [id]))
        .await
        .unwrap();
    assert!(!has_row(&family, &hash).await);
    family.server.state.clean_up().await.unwrap();
    assert!(!family.server.data_dir().join("blobs").join(&space).exists());
}

#[tokio::test]
async fn photos_are_deleted_at_once_when_the_last_member_leaves() {
    let (family, rosa) = Family::start().await;
    let household = family.household(&rosa).await;
    let space = space_of(&household, SpaceKind::Household);
    rosa.store(&space, &jpeg(1, 100)).await;
    let folder = family.server.data_dir().join("blobs").join(&space);
    assert!(folder.exists());
    let left = rosa
        .http
        .delete(format!(
            "{}{}/{}/members/{}",
            rosa.server,
            family_paths::HOUSEHOLDS,
            household.id,
            household.members[0].person_id
        ))
        .bearer_auth(&rosa.token)
        .send()
        .await
        .unwrap();
    assert_eq!(left.status(), 204);
    assert!(!folder.exists());
}
