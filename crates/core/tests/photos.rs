//! Photos from a phone's point of view: kept by name, uploaded before the
//! records that mention them, fetched by the others, and gone when their
//! space is.

mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::{Http, Phone};
use lafamilia_core::{
    Core, CoreError, HttpRequest, HttpResponse, MemberRole, Status, Transport, TransportError,
};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};
use serde_json::json;
use sha2::{Digest, Sha256};

/// A picture: JPEG magic bytes, and then `seed` for as long as `size` says.
fn jpeg(seed: u8, size: usize) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8, 0xff];
    bytes.resize(size, seed);
    bytes
}

fn name_of(bytes: &[u8]) -> String {
    sha2_hex(Sha256::digest(bytes).as_ref())
}

fn sha2_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The phone's HTTP client with a log, and switches to fail photo uploads
/// or to spoil a download.
#[derive(Default)]
struct Wire {
    inner: Arc<Http>,
    log: Mutex<Vec<String>>,
    fail_uploads: AtomicBool,
    spoil_downloads: AtomicBool,
}

impl Wire {
    fn requests(&self, what: &str) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|line| line.contains(what))
            .cloned()
            .collect()
    }

    fn position(&self, what: &str) -> Option<usize> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .position(|line| line.contains(what))
    }
}

#[async_trait::async_trait]
impl Transport for Wire {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let path = request.url.split_once("/v1/").map_or("", |(_, rest)| rest);
        let body = request
            .body
            .as_ref()
            .filter(|_| request.method == "POST" && path == "sync")
            .map(|body| String::from_utf8_lossy(body).into_owned())
            .unwrap_or_default();
        self.log
            .lock()
            .unwrap()
            .push(format!("{} {path} {body}", request.method));
        let is_photo = path.contains("/blobs/");
        if request.method == "PUT" && is_photo && self.fail_uploads.load(Ordering::Relaxed) {
            return Err(TransportError::Failed {
                reason: "the connection dropped".to_owned(),
            });
        }
        let mut response = self.inner.send(request).await?;
        if is_photo
            && response.status == 200
            && self.spoil_downloads.load(Ordering::Relaxed)
            && let Some(byte) = response.body.last_mut()
        {
            *byte ^= 1;
        }
        Ok(response)
    }
}

struct Family {
    provider: TestProvider,
    server: TestServer,
}

struct Member {
    phone: Phone,
    wire: Arc<Wire>,
    core: Arc<Core>,
}

impl Family {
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
        let wire = Arc::new(Wire {
            inner: phone.http.clone(),
            ..Wire::default()
        });
        let core = phone.start_with(wire.clone());
        let address = invitation.map_or_else(|| self.server.url.clone(), str::to_owned);
        core.connect(address).await.unwrap();
        let url = core.begin_sign_in(None).unwrap();
        let callback = Browser::new().open(&url).await.app();
        core.finish_sign_in(callback).await.unwrap();
        Member { phone, wire, core }
    }

    /// Somebody who joins Rosa's household with a role.
    async fn join(&self, rosa: &Member, subject: &str, role: MemberRole) -> Member {
        let household = rosa.core.households().unwrap().remove(0);
        let invitation = rosa.core.invite(household.id, role).await.unwrap();
        self.member(subject, subject, Some(&invitation.link)).await
    }
}

impl Member {
    fn space(&self) -> String {
        self.core.households().unwrap()[0].shared_space.clone()
    }

    fn mention(&self, record: &str, hash: &str) {
        self.core
            .set_field(
                self.space(),
                record.to_owned(),
                "photo".to_owned(),
                json!(hash).to_string(),
            )
            .unwrap();
    }

    fn sees(&self, record: &str) -> bool {
        self.core
            .records(self.space())
            .unwrap()
            .iter()
            .any(|view| view.id == record)
    }
}

#[tokio::test]
async fn a_picture_is_a_photo_when_its_bytes_say_so_and_it_is_small_enough() {
    let (_family, rosa) = Family::start().await;
    let space = rosa.space();
    let bytes = jpeg(1, 1000);
    let hash = rosa.core.add_photo(space.clone(), bytes.clone()).unwrap();
    assert_eq!(hash, name_of(&bytes));
    let path = rosa.core.photo_path(space.clone(), hash.clone()).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    // The same bytes are the same photo.
    assert_eq!(rosa.core.add_photo(space.clone(), bytes).unwrap(), hash);

    for (bad, why) in [
        (b"<svg></svg>".to_vec(), "wrong magic bytes"),
        (b"GIF89a......".to_vec(), "a GIF"),
        (Vec::new(), "nothing"),
        (jpeg(2, 8 * 1024 * 1024 + 1), "over 8 MB"),
    ] {
        let result = rosa.core.add_photo(space.clone(), bad);
        assert!(matches!(result, Err(CoreError::Invalid { .. })), "{why}");
    }
    assert!(matches!(
        rosa.core.add_photo("elsewhere".to_owned(), jpeg(3, 10)),
        Err(CoreError::Invalid { .. })
    ));
    // A name that could lead out of the folder finds nothing.
    assert_eq!(rosa.core.photo_path(space, "../../x".to_owned()), None);
}

#[tokio::test]
async fn photos_go_up_before_the_operations_that_mention_them() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    let hash = rosa.core.add_photo(space.clone(), jpeg(1, 5000)).unwrap();
    rosa.mention("recipe-1", &hash);
    rosa.core.sync().await.unwrap();

    let upload = rosa
        .wire
        .position(&format!("PUT spaces/{space}/blobs/{hash}"))
        .expect("the photo was uploaded");
    let record = rosa
        .wire
        .log
        .lock()
        .unwrap()
        .iter()
        .position(|line| line.starts_with("POST sync") && line.contains(&hash))
        .expect("the record was sent");
    assert!(upload < record, "the photo goes first");
    // And the other phone is shown the record only now.
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    grace.core.sync().await.unwrap();
    assert!(grace.sees("recipe-1"));
}

#[tokio::test]
async fn when_the_upload_fails_no_record_goes_before_its_photo() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    let hash = rosa.core.add_photo(space.clone(), jpeg(1, 5000)).unwrap();
    rosa.mention("recipe-1", &hash);
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;

    rosa.wire.fail_uploads.store(true, Ordering::Relaxed);
    assert!(matches!(
        rosa.core.sync().await,
        Err(CoreError::Offline { .. })
    ));
    // Nobody saw the record, and it still waits.
    assert!(
        rosa.wire
            .requests("POST sync")
            .iter()
            .all(|l| !l.contains(&hash))
    );
    grace.core.sync().await.unwrap();
    assert!(!grace.sees("recipe-1"));
    assert_eq!(rosa.core.waiting_edits().unwrap(), 1);

    rosa.wire.fail_uploads.store(false, Ordering::Relaxed);
    rosa.core.sync().await.unwrap();
    grace.core.sync().await.unwrap();
    assert!(grace.sees("recipe-1"));
    // The other phone fetches what the record names.
    assert_eq!(grace.core.photo_path(space.clone(), hash.clone()), None);
    let path = grace
        .core
        .fetch_photo(space.clone(), hash.clone())
        .await
        .unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), jpeg(1, 5000));
    assert_eq!(grace.core.photo_path(space, hash), Some(path));
}

#[tokio::test]
async fn a_photo_added_offline_waits_and_goes_up_with_the_next_sync() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    rosa.phone.http.offline.store(true, Ordering::Relaxed);
    let hash = rosa.core.add_photo(space.clone(), jpeg(7, 3000)).unwrap();
    rosa.mention("note-1", &hash);
    assert!(matches!(
        rosa.core.sync().await,
        Err(CoreError::Offline { .. })
    ));

    rosa.phone.http.offline.store(false, Ordering::Relaxed);
    rosa.core.sync().await.unwrap();
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    grace.core.sync().await.unwrap();
    assert!(grace.sees("note-1"));
    grace.core.fetch_photo(space, hash).await.unwrap();
}

#[tokio::test]
async fn a_queued_photo_survives_a_restart_of_the_app() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    let bytes = jpeg(9, 4000);
    let hash = rosa.core.add_photo(space.clone(), bytes.clone()).unwrap();
    rosa.mention("note-1", &hash);

    // The app is stopped and started again on the same files.
    let wire = Arc::new(Wire {
        inner: rosa.phone.http.clone(),
        ..Wire::default()
    });
    let again = rosa.phone.start_with(wire.clone());
    assert!(again.photo_path(space.clone(), hash.clone()).is_some());
    again.sync().await.unwrap();
    assert_eq!(wire.requests("PUT").len(), 1);

    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    let path = grace.core.fetch_photo(space, hash).await.unwrap();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[tokio::test]
async fn a_photo_the_server_has_is_not_sent_again() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    let bytes = jpeg(4, 2000);
    let hash = rosa.core.add_photo(space.clone(), bytes.clone()).unwrap();
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.wire.requests("PUT").len(), 1);

    // Added again (the same picture, so the same name): asked about, not sent.
    assert_eq!(
        rosa.core.add_photo(space.clone(), bytes.clone()).unwrap(),
        hash
    );
    rosa.core.sync().await.unwrap();
    assert_eq!(rosa.wire.requests("PUT").len(), 1);
    assert!(!rosa.wire.requests("HEAD").is_empty());

    // Another phone with the same picture does not send it either.
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    assert_eq!(grace.core.add_photo(space, bytes).unwrap(), hash);
    let summary = grace.core.sync().await.unwrap();
    assert_eq!(summary.rejected, 0);
    assert!(grace.wire.requests("PUT").is_empty());
}

#[tokio::test]
async fn a_photo_the_server_refuses_for_good_is_given_up_and_counted_once() {
    let (family, rosa) = Family::start().await;
    let guest = family.join(&rosa, "gast", MemberRole::Guest).await;
    guest.core.sync().await.unwrap();
    let space = guest.space();
    let hash = guest.core.add_photo(space, jpeg(5, 1500)).unwrap();
    guest.mention("note-1", &hash);

    // A guest reads and does not add; the records are refused too, and the
    // photo does not keep them waiting for ever.
    let summary = guest.core.sync().await.unwrap();
    assert!(summary.rejected >= 1);
    assert_eq!(guest.wire.requests("PUT").len(), 1);
    let again = guest.core.sync().await.unwrap();
    assert_eq!(again.rejected, 0);
    assert_eq!(guest.wire.requests("PUT").len(), 1);
    assert_eq!(guest.core.waiting_edits().unwrap(), 0);
}

#[tokio::test]
async fn however_many_ask_for_a_photo_at_once_it_is_downloaded_once() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    let hash = rosa.core.add_photo(space.clone(), jpeg(6, 6000)).unwrap();
    rosa.core.sync().await.unwrap();
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    grace.core.sync().await.unwrap();

    let (a, b, c) = tokio::join!(
        grace.core.fetch_photo(space.clone(), hash.clone()),
        grace.core.fetch_photo(space.clone(), hash.clone()),
        grace.core.fetch_photo(space.clone(), hash.clone()),
    );
    let (a, b, c) = (a.unwrap(), b.unwrap(), c.unwrap());
    assert!(a == b && b == c);
    assert_eq!(grace.wire.requests("GET spaces/").len(), 1);
    // And a photo that is here is not downloaded again.
    grace.core.fetch_photo(space, hash).await.unwrap();
    assert_eq!(grace.wire.requests("GET spaces/").len(), 1);
}

#[tokio::test]
async fn bytes_that_are_not_the_named_photo_are_not_kept() {
    let (family, rosa) = Family::start().await;
    let space = rosa.space();
    let hash = rosa.core.add_photo(space.clone(), jpeg(6, 600)).unwrap();
    rosa.core.sync().await.unwrap();
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    grace.core.sync().await.unwrap();

    grace.wire.spoil_downloads.store(true, Ordering::Relaxed);
    let result = grace.core.fetch_photo(space.clone(), hash.clone()).await;
    assert!(matches!(result, Err(CoreError::Invalid { .. })));
    assert_eq!(grace.core.photo_path(space.clone(), hash.clone()), None);

    // A photo the server does not have is the server's refusal.
    grace.wire.spoil_downloads.store(false, Ordering::Relaxed);
    let missing = name_of(b"nobody has this");
    assert!(matches!(
        grace.core.fetch_photo(space.clone(), missing).await,
        Err(CoreError::Server { status: 404, .. })
    ));
    assert!(grace.core.fetch_photo(space, hash).await.is_ok());
}

#[tokio::test]
async fn signing_out_deletes_the_photos_of_the_phone() {
    let (_family, rosa) = Family::start().await;
    let space = rosa.space();
    let hash = rosa.core.add_photo(space.clone(), jpeg(8, 900)).unwrap();
    let path = rosa.core.photo_path(space.clone(), hash.clone()).unwrap();
    rosa.core.sync().await.unwrap();
    rosa.core.sign_out().await.unwrap();
    assert!(!std::path::Path::new(&path).exists());
    assert_eq!(rosa.core.photo_path(space, hash), None);
    assert!(matches!(
        rosa.core.status().unwrap(),
        Status::SignedOut { .. }
    ));
}

#[tokio::test]
async fn leaving_a_household_deletes_its_photos_but_not_the_others() {
    let (family, rosa) = Family::start().await;
    let grace = family.join(&rosa, "grace", MemberRole::Adult).await;
    grace.core.sync().await.unwrap();
    let shared = grace.space();
    let personal = grace.core.households().unwrap()[0]
        .personal_space
        .clone()
        .unwrap();
    let in_shared = grace.core.add_photo(shared.clone(), jpeg(1, 500)).unwrap();
    let in_personal = grace
        .core
        .add_photo(personal.clone(), jpeg(2, 500))
        .unwrap();
    grace.core.sync().await.unwrap();

    // The server's administrator removes Grace's membership of the household.
    let person = grace.core.refresh_account().await.unwrap().person_id;
    family
        .server
        .state
        .db
        .call(move |conn| conn.execute("DELETE FROM members WHERE person_id = ?1", [person]))
        .await
        .unwrap();
    grace.core.refresh_households().await.unwrap();
    assert_eq!(grace.core.photo_path(shared, in_shared), None);
    assert_eq!(grace.core.photo_path(personal, in_personal), None);
    // Rosa's phone still has hers.
    let rosa_space = rosa.space();
    let own = rosa
        .core
        .add_photo(rosa_space.clone(), jpeg(3, 500))
        .unwrap();
    assert!(rosa.core.photo_path(rosa_space, own).is_some());
}
