//! Telling the server where to wake a phone: what the core sends, what it
//! does not send twice, and what it forgets with the sign-in.

mod common;

use std::sync::Arc;

use common::Phone;
use lafamilia_core::{Core, CoreError};
use lafamilia_server::testing::{Browser, FakePush, TestProvider, TestServer, TestUser};
use lafamilia_server::webpush::phone::Phone as Distributor;

struct Setup {
    server: TestServer,
    phone: Phone,
    core: Arc<Core>,
}

async fn signed_in() -> Setup {
    let provider = TestProvider::start().await;
    let server = TestServer::start_pushing(&[("test", &provider)], &["127.0.0.1"]).await;
    provider.set_user(TestUser::new("rosa", "Rosa"));
    server.claim().await;
    let phone = Phone::new();
    let core = phone.start();
    core.connect(server.url.clone()).await.unwrap();
    let url = core.begin_sign_in(None).unwrap();
    let callback = Browser::new().open(&url).await.app();
    core.finish_sign_in(callback).await.unwrap();
    Setup {
        server,
        phone,
        core,
    }
}

async fn targets(server: &TestServer) -> i64 {
    server
        .state
        .db
        .call(|conn| conn.query_row("SELECT count(*) FROM push_targets", [], |r| r.get(0)))
        .await
        .unwrap()
}

#[tokio::test]
async fn the_servers_key_is_asked_for_and_stays() {
    let Setup { core, .. } = signed_in().await;
    let key = core.push_key().await.unwrap();
    assert_eq!(key.len(), 87, "65 bytes in base64url");
    assert_eq!(core.push_key().await.unwrap(), key);
}

#[tokio::test]
async fn an_endpoint_is_given_once_and_saying_it_again_sends_nothing() {
    let Setup {
        server,
        phone,
        core,
    } = signed_in().await;
    let push = FakePush::start().await;
    let distributor = Distributor::new();
    let target = distributor.target(&push.endpoint("rosa"));
    core.set_push(
        target.endpoint.clone(),
        target.public_key.clone(),
        target.auth.clone(),
    )
    .await
    .unwrap();
    assert_eq!(targets(&server).await, 1);
    assert_eq!(phone.http.sent_to("/v1/push").len(), 1);

    for _ in 0..3 {
        core.set_push(
            target.endpoint.clone(),
            target.public_key.clone(),
            target.auth.clone(),
        )
        .await
        .unwrap();
    }
    assert_eq!(phone.http.sent_to("/v1/push").len(), 1);

    // A new endpoint is news again.
    let moved = distributor.target(&push.endpoint("moved"));
    core.set_push(moved.endpoint, moved.public_key, moved.auth)
        .await
        .unwrap();
    assert_eq!(phone.http.sent_to("/v1/push").len(), 2);
    assert_eq!(targets(&server).await, 1);
}

#[tokio::test]
async fn an_endpoint_the_server_refuses_is_an_error_and_is_not_remembered() {
    let Setup { phone, core, .. } = signed_in().await;
    let target = Distributor::new().target("http://push.example.org/up");
    let error = core
        .set_push(
            target.endpoint.clone(),
            target.public_key.clone(),
            target.auth.clone(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, CoreError::Server { status: 400, code, .. } if code == "invalid_push_endpoint"),
        "{error:?}"
    );
    // Asked again, it asks the server again.
    let _ = core
        .set_push(target.endpoint, target.public_key, target.auth)
        .await;
    assert_eq!(phone.http.sent_to("/v1/push").len(), 2);
}

#[tokio::test]
async fn clearing_tells_the_server_once_and_a_sign_out_forgets_what_it_knew() {
    let Setup {
        server,
        phone,
        core,
    } = signed_in().await;
    // Nothing was given, so nothing is taken back.
    core.clear_push().await.unwrap();
    assert!(phone.http.sent_to("/v1/push").is_empty());

    let target = Distributor::new().target("https://push.example.org/up");
    core.set_push(
        target.endpoint.clone(),
        target.public_key.clone(),
        target.auth.clone(),
    )
    .await
    .unwrap();
    assert_eq!(targets(&server).await, 1);
    core.clear_push().await.unwrap();
    core.clear_push().await.unwrap();
    assert_eq!(targets(&server).await, 0);
    assert_eq!(
        phone.http.sent_to("/v1/push").len(),
        2,
        "one PUT, one DELETE"
    );

    // Signed out and in again, the same endpoint is given anew: the server
    // lost the target with the first sign-in.
    core.set_push(
        target.endpoint.clone(),
        target.public_key.clone(),
        target.auth.clone(),
    )
    .await
    .unwrap();
    core.sign_out().await.unwrap();
    assert_eq!(targets(&server).await, 0);
    let url = core.begin_sign_in(None).unwrap();
    let callback = Browser::new().open(&url).await.app();
    core.finish_sign_in(callback).await.unwrap();
    let before = phone.http.sent_to("/v1/push").len();
    core.set_push(target.endpoint, target.public_key, target.auth)
        .await
        .unwrap();
    assert_eq!(phone.http.sent_to("/v1/push").len(), before + 1);
    assert_eq!(targets(&server).await, 1);
}
