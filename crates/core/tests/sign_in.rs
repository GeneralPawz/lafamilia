//! The core against a real server: connecting, signing in through a browser,
//! staying signed in across restarts, and noticing when the sign-in is over.

mod common;

use std::sync::atomic::Ordering;

use common::Phone;
use lafamilia_core::{Core, CoreError, Status};
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser};

async fn family() -> (TestProvider, TestServer) {
    let provider = TestProvider::start().await;
    provider.set_user(TestUser::new("grace", "Grace Hopper"));
    let server = TestServer::start(&[("test", &provider)]).await;
    (provider, server)
}

async fn sign_in(core: &Core, server: &TestServer) -> lafamilia_core::Account {
    core.connect(format!("{}/connect", server.url))
        .await
        .unwrap();
    let url = core.begin_sign_in(None).unwrap();
    let callback = Browser::new().open(&url).await.app();
    core.finish_sign_in(callback).await.unwrap()
}

#[tokio::test]
async fn a_new_phone_connects_signs_in_and_remembers() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    assert_eq!(core.status().unwrap(), Status::NoServer);
    assert_eq!(core.begin_sign_in(None), Err(CoreError::NoServer));

    // The address of the scanned code is a link into the server.
    let info = core
        .connect(format!("{}/connect", server.url))
        .await
        .unwrap();
    assert_eq!(info.url, server.url);
    assert_eq!(info.name, "Test family");
    assert_eq!(info.providers.len(), 1);
    assert!(matches!(core.status().unwrap(), Status::SignedOut { .. }));

    let url = core.begin_sign_in(Some("test".to_owned())).unwrap();
    assert!(url.starts_with(&format!("{}/v1/auth/app/authorize?", server.url)));
    let callback = Browser::new().open(&url).await.app();
    let account = core.finish_sign_in(callback).await.unwrap();
    assert_eq!(account.name, "Grace Hopper");
    assert!(!account.instance_admin);
    assert_eq!(
        core.status().unwrap(),
        Status::SignedIn {
            server: info.clone(),
            account: account.clone()
        }
    );

    // The app is closed and opened again: still signed in, without a request.
    drop(core);
    let sent = phone.http.sent.load(Ordering::Relaxed);
    let core = phone.start();
    assert_eq!(
        core.status().unwrap(),
        Status::SignedIn {
            server: info,
            account: account.clone()
        }
    );
    assert_eq!(phone.http.sent.load(Ordering::Relaxed), sent);

    // The first request after a restart renews the access token by itself.
    assert_eq!(core.refresh_account().await.unwrap(), account);
}

#[tokio::test]
async fn the_sign_in_survives_the_app_being_stopped_while_the_browser_is_open() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    core.connect(server.url.clone()).await.unwrap();
    let url = core.begin_sign_in(None).unwrap();
    drop(core);

    let callback = Browser::new().open(&url).await.app();
    let core = phone.start();
    assert_eq!(
        core.finish_sign_in(callback.clone()).await.unwrap().name,
        "Grace Hopper"
    );
    // The same answer a second time is not a sign-in.
    assert!(matches!(
        core.finish_sign_in(callback).await,
        Err(CoreError::SignInFailed { .. })
    ));
}

#[tokio::test]
async fn many_requests_at_once_renew_the_token_once() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    sign_in(&phone.start(), &server).await;

    let core = phone.start();
    let before = phone.http.sent.load(Ordering::Relaxed);
    let results = tokio::join!(
        core.refresh_account(),
        core.refresh_account(),
        core.refresh_account(),
        core.refresh_account()
    );
    assert!(results.0.is_ok() && results.1.is_ok() && results.2.is_ok() && results.3.is_ok());
    // One renewal and four requests, not four renewals.
    assert_eq!(phone.http.sent.load(Ordering::Relaxed) - before, 5);
}

#[tokio::test]
async fn requests_that_are_refused_together_renew_the_token_once() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    let account = sign_in(&core, &server).await;

    // The phone slept: its token looks good to it and is dead at the server.
    server.state.clock.advance(16 * 60);
    let before = phone.http.sent.load(Ordering::Relaxed);
    let results = tokio::join!(
        core.refresh_account(),
        core.refresh_account(),
        core.refresh_account(),
        core.refresh_account()
    );
    for result in [results.0, results.1, results.2, results.3] {
        assert_eq!(result.as_ref(), Ok(&account));
    }
    // Four refusals, one renewal, four repeats. A renewal per request would
    // have each one end the token of the one before.
    assert_eq!(phone.http.sent.load(Ordering::Relaxed) - before, 9);
    assert!(matches!(core.status().unwrap(), Status::SignedIn { .. }));
}

#[tokio::test]
async fn a_token_the_server_has_let_run_out_is_renewed_and_the_request_repeated() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    let account = sign_in(&core, &server).await;

    // The server's clock runs ahead of the phone's.
    server.state.clock.advance(16 * 60);
    assert_eq!(core.refresh_account().await.unwrap(), account);
}

#[tokio::test]
async fn when_the_server_ends_the_sign_in_the_phone_notices() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    sign_in(&core, &server).await;

    server
        .state
        .db
        .call(|conn| conn.execute("DELETE FROM grants", []))
        .await
        .unwrap();
    assert_eq!(core.refresh_account().await, Err(CoreError::SignInRequired));
    assert!(matches!(core.status().unwrap(), Status::SignedOut { .. }));
    assert_eq!(core.refresh_account().await, Err(CoreError::SignInRequired));

    // Signing in again works.
    assert_eq!(sign_in(&core, &server).await.name, "Grace Hopper");
}

#[tokio::test]
async fn signing_out_ends_the_sign_in_at_the_server_too() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    sign_in(&core, &server).await;
    let grants = || {
        server
            .state
            .db
            .call(|conn| conn.query_row("SELECT count(*) FROM grants", [], |r| r.get::<_, i64>(0)))
    };
    assert_eq!(grants().await.unwrap(), 1);

    core.sign_out().await.unwrap();
    assert_eq!(grants().await.unwrap(), 0);
    assert!(matches!(core.status().unwrap(), Status::SignedOut { .. }));
    assert!(phone.secrets.values.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_answer_that_is_not_ours_is_refused() {
    let (provider, server) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    core.connect(server.url.clone()).await.unwrap();

    let failed = |result| matches!(result, Err(CoreError::SignInFailed { .. }));

    // Another sign-in's state, as any web page could send it: refused, and
    // the real answer still finishes the sign-in.
    let url = core.begin_sign_in(None).unwrap();
    let callback = Browser::new().open(&url).await.app();
    let tampered = callback.replacen("state=", "state=x", 1);
    assert!(failed(core.finish_sign_in(tampered).await));
    assert!(failed(
        core.finish_sign_in("io.evil.app:/oauth?code=x&state=y".to_owned())
            .await
    ));
    assert!(core.finish_sign_in(callback.clone()).await.is_ok());
    // The same answer a second time is not a sign-in.
    assert!(failed(core.finish_sign_in(callback).await));
    core.sign_out().await.unwrap();

    // Another server's name on the answer.
    let url = core.begin_sign_in(None).unwrap();
    let callback = Browser::new().open(&url).await.app();
    let elsewhere = callback.replace(&urlencode(&server.url), &urlencode("http://127.0.0.1:1"));
    assert_ne!(elsewhere, callback);
    assert!(failed(core.finish_sign_in(elsewhere).await));

    // An address that is not the app's.
    core.begin_sign_in(None).unwrap();
    assert!(failed(
        core.finish_sign_in("io.evil.app:/oauth?code=x&state=y".to_owned())
            .await
    ));

    // The provider says no.
    provider.refuse(true);
    let url = core.begin_sign_in(None).unwrap();
    let callback = Browser::new().open(&url).await.app();
    assert_eq!(
        core.finish_sign_in(callback).await,
        Err(CoreError::SignInFailed {
            reason: "access_denied".to_owned()
        })
    );
    assert!(matches!(core.status().unwrap(), Status::SignedOut { .. }));
}

fn urlencode(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

#[tokio::test]
async fn an_address_without_a_la_familia_server_is_told_apart_from_no_answer() {
    let (provider, _server) = family().await;
    let core = Phone::new().start();
    // Something answers there, but it is not La Familia.
    assert_eq!(
        core.connect(provider.issuer().to_owned()).await,
        Err(CoreError::NotLaFamilia)
    );
    // Nothing answers there.
    assert!(matches!(
        core.connect("http://127.0.0.1:9".to_owned()).await,
        Err(CoreError::Offline { .. })
    ));
    assert_eq!(
        core.connect("not an address".to_owned()).await,
        Err(CoreError::BadAddress)
    );
    assert_eq!(core.status().unwrap(), Status::NoServer);
}

#[tokio::test]
async fn connecting_to_another_server_signs_out() {
    let (_provider, first) = family().await;
    let (_other_provider, second) = family().await;
    let phone = Phone::new();
    let core = phone.start();
    sign_in(&core, &first).await;

    // The same server again changes nothing.
    core.connect(first.url.clone()).await.unwrap();
    assert!(matches!(core.status().unwrap(), Status::SignedIn { .. }));

    core.connect(second.url.clone()).await.unwrap();
    match core.status().unwrap() {
        Status::SignedOut { server } => assert_eq!(server.url, second.url),
        other => panic!("unexpected {other:?}"),
    }

    core.forget_server().await.unwrap();
    assert_eq!(core.status().unwrap(), Status::NoServer);
}

#[tokio::test]
async fn a_refresh_token_the_keystore_would_not_take_is_not_lost() {
    let (_provider, server) = family().await;
    let phone = Phone::new();
    sign_in(&phone.start(), &server).await;

    // After a restart the first request renews the tokens, and the keystore fails.
    let core = phone.start();
    phone.secrets.refuse_writes.store(true, Ordering::Relaxed);
    assert!(matches!(
        core.refresh_account().await,
        Err(CoreError::Storage { .. })
    ));
    // The new token is held in memory and stored at the next chance.
    phone.secrets.refuse_writes.store(false, Ordering::Relaxed);
    assert!(core.refresh_account().await.is_ok());

    // It was stored: a restarted app is still signed in after the leeway.
    server.state.clock.advance(3_600);
    assert!(phone.start().refresh_account().await.is_ok());
}
