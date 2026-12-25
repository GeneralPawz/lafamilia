//! Sign-in from end to end, over real HTTP: an app's request, the round
//! through an identity provider, the code, the tokens, and what is refused.

use std::collections::HashMap;

use lafamilia_api::{Me, OAuthError, Providers, ServerMeta, TokenResponse, paths};
use lafamilia_server::config::RawClient;
use lafamilia_server::secrets;
use lafamilia_server::testing::{Browser, TestProvider, TestServer, TestUser, TokenFault};
use openidconnect::reqwest;

const CLIENT: &str = "lafamilia-android";
const REDIRECT: &str = "io.generalpawz.lafamilia.dev:/oauth";

struct App {
    http: reqwest::Client,
    server: String,
    verifier: String,
    state: String,
}

impl App {
    fn new(server: &TestServer) -> Self {
        Self {
            http: reqwest::Client::new(),
            server: server.url.clone(),
            verifier: secrets::new_token(""),
            state: secrets::new_token(""),
        }
    }

    /// The address the app opens in the browser.
    fn authorize_url(&self, extra: &[(&str, &str)]) -> String {
        let mut url = url::Url::parse(&format!("{}{}", self.server, paths::AUTHORIZE)).unwrap();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", CLIENT)
            .append_pair("redirect_uri", REDIRECT)
            .append_pair("state", &self.state)
            .append_pair("code_challenge", &secrets::pkce_challenge(&self.verifier))
            .append_pair("code_challenge_method", "S256")
            .extend_pairs(extra);
        url.into()
    }

    async fn post_token(&self, form: &[(&str, &str)]) -> Result<TokenResponse, (u16, OAuthError)> {
        let response = self
            .http
            .post(format!("{}{}", self.server, paths::TOKEN))
            .form(form)
            .send()
            .await
            .unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        if status.is_success() {
            Ok(serde_json::from_str(&text).unwrap())
        } else {
            Err((status.as_u16(), serde_json::from_str(&text).unwrap()))
        }
    }

    async fn redeem(&self, code: &str) -> Result<TokenResponse, (u16, OAuthError)> {
        self.post_token(&[
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT),
            ("code", code),
            ("redirect_uri", REDIRECT),
            ("code_verifier", &self.verifier),
        ])
        .await
    }

    async fn refresh(&self, refresh_token: &str) -> Result<TokenResponse, (u16, OAuthError)> {
        self.post_token(&[
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT),
            ("refresh_token", refresh_token),
        ])
        .await
    }

    async fn me(&self, access_token: &str) -> Result<Me, u16> {
        let response = self
            .http
            .get(format!("{}{}", self.server, paths::ME))
            .bearer_auth(access_token)
            .send()
            .await
            .unwrap();
        if response.status().is_success() {
            Ok(response.json().await.unwrap())
        } else {
            Err(response.status().as_u16())
        }
    }

    /// Signs in through the browser and returns the tokens.
    async fn sign_in(&self, browser: &mut Browser) -> TokenResponse {
        let landed = browser.open(&self.authorize_url(&[])).await.app();
        let answer = query_of(&landed);
        assert_eq!(answer["state"], self.state);
        assert_eq!(answer["iss"], self.server);
        self.redeem(&answer["code"]).await.unwrap()
    }
}

fn query_of(url: &str) -> HashMap<String, String> {
    url::Url::parse(url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

async fn one_provider() -> (TestProvider, TestServer) {
    let provider = TestProvider::start().await;
    let server = TestServer::start(&[("test", &provider)]).await;
    (provider, server)
}

#[tokio::test]
async fn a_client_learns_about_the_server_before_anybody_signs_in() {
    let (_provider, server) = one_provider().await;
    let http = reqwest::Client::new();

    let meta: ServerMeta = http
        .get(format!("{}{}", server.url, paths::META))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(meta.name, "Test family");
    assert_eq!(meta.api, lafamilia_api::API_VERSION);

    let metadata: lafamilia_api::AuthServerMetadata = http
        .get(format!("{}{}", server.url, paths::AUTH_SERVER_METADATA))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(metadata.issuer, server.url);
    assert_eq!(metadata.code_challenge_methods_supported, ["S256"]);

    let providers: Providers = http
        .get(format!("{}{}", server.url, paths::PROVIDERS))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(providers.providers.len(), 1);
    assert_eq!(providers.providers[0].id, "test");

    let health = http
        .get(format!("{}{}", server.url, paths::READYZ))
        .send()
        .await
        .unwrap();
    assert_eq!(health.text().await.unwrap(), "ok");
}

#[tokio::test]
async fn an_app_signs_a_person_in_and_stays_signed_in() {
    let (provider, server) = one_provider().await;
    provider.set_user(TestUser::new("grace", "Grace Hopper"));
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert!(tokens.access_token.starts_with("lfa_"));
    assert!(tokens.refresh_token.starts_with("lfr_"));
    assert_eq!(tokens.token_type, "Bearer");
    assert_eq!(tokens.expires_in, 15 * 60);

    let me = app.me(&tokens.access_token).await.unwrap();
    assert_eq!(me.name, "Grace Hopper");
    assert_eq!(me.email.as_deref(), Some("grace@example.org"));
    assert!(!me.instance_admin);

    // Refreshing replaces both tokens.
    let next = app.refresh(&tokens.refresh_token).await.unwrap();
    assert_ne!(next.access_token, tokens.access_token);
    assert_ne!(next.refresh_token, tokens.refresh_token);
    assert_eq!(app.me(&tokens.access_token).await, Err(401));
    assert_eq!(
        app.me(&next.access_token).await.unwrap().person_id,
        me.person_id
    );

    // The access token ends after a quarter of an hour; the refresh token still works.
    server.state.clock.advance(16 * 60);
    assert_eq!(app.me(&next.access_token).await, Err(401));
    let later = app.refresh(&next.refresh_token).await.unwrap();
    assert!(app.me(&later.access_token).await.is_ok());

    // Signing in again is the same person.
    let again = App::new(&server);
    let tokens = again.sign_in(&mut Browser::new()).await;
    assert_eq!(
        again.me(&tokens.access_token).await.unwrap().person_id,
        me.person_id
    );
}

#[tokio::test]
async fn signing_out_ends_the_grant() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;

    let response = app
        .http
        .post(format!("{}{}", server.url, paths::REVOKE))
        .form(&[
            ("token", tokens.refresh_token.as_str()),
            ("client_id", CLIENT),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(app.me(&tokens.access_token).await, Err(401));
    let (status, error) = app.refresh(&tokens.refresh_token).await.unwrap_err();
    assert_eq!((status, error.error.as_str()), (400, "invalid_grant"));
}

#[tokio::test]
async fn a_code_works_once_and_only_with_its_verifier() {
    let (_provider, server) = one_provider().await;

    // The wrong verifier: refused, and the code is spent by the attempt.
    let app = App::new(&server);
    let code = query_of(&Browser::new().open(&app.authorize_url(&[])).await.app())["code"].clone();
    let thief = App {
        verifier: secrets::new_token(""),
        ..App::new(&server)
    };
    let (status, error) = thief.redeem(&code).await.unwrap_err();
    assert_eq!((status, error.error.as_str()), (400, "invalid_grant"));
    assert_eq!(
        app.redeem(&code).await.unwrap_err().1.error,
        "invalid_grant"
    );

    // The same code twice: the second attempt ends the grant of the first.
    let app = App::new(&server);
    let code = query_of(&Browser::new().open(&app.authorize_url(&[])).await.app())["code"].clone();
    let tokens = app.redeem(&code).await.unwrap();
    assert!(app.me(&tokens.access_token).await.is_ok());
    assert_eq!(
        app.redeem(&code).await.unwrap_err().1.error,
        "invalid_grant"
    );
    assert_eq!(app.me(&tokens.access_token).await, Err(401));

    // A code that waited too long.
    let app = App::new(&server);
    let code = query_of(&Browser::new().open(&app.authorize_url(&[])).await.app())["code"].clone();
    server.state.clock.advance(61);
    assert_eq!(
        app.redeem(&code).await.unwrap_err().1.error,
        "invalid_grant"
    );
}

#[tokio::test]
async fn an_old_refresh_token_ends_the_grant_for_everybody() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let first = app.sign_in(&mut Browser::new()).await;
    let second = app.refresh(&first.refresh_token).await.unwrap();

    // Within the leeway the replaced token is a retry, not a theft.
    let retry = app.refresh(&first.refresh_token).await.unwrap();
    assert!(app.me(&retry.access_token).await.is_ok());
    assert_eq!(
        app.me(&second.access_token).await,
        Err(401),
        "the lost answer's tokens are worth nothing"
    );

    // After the leeway it ends the grant.
    server.state.clock.advance(120);
    assert_eq!(
        app.refresh(&first.refresh_token).await.unwrap_err().1.error,
        "invalid_grant"
    );
    assert_eq!(
        app.refresh(&retry.refresh_token).await.unwrap_err().1.error,
        "invalid_grant"
    );
}

#[tokio::test]
async fn an_unknown_app_or_address_is_never_redirected_to() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);

    let unknown = app.authorize_url(&[]).replace(CLIENT, "somebody-else");
    let (status, text) = Browser::new().open(&unknown).await.page();
    assert_eq!(status, 400);
    assert!(text.contains("not known to this server"), "{text}");

    let elsewhere = app
        .authorize_url(&[])
        .replace("lafamilia.dev%3A%2Foauth", "evil.app%3A%2Foauth");
    assert_ne!(elsewhere, app.authorize_url(&[]));
    let (status, _) = Browser::new().open(&elsewhere).await.page();
    assert_eq!(status, 400);
}

#[tokio::test]
async fn a_request_without_pkce_is_sent_back_with_an_error() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let plain = app
        .authorize_url(&[])
        .replace("code_challenge_method=S256", "code_challenge_method=plain");
    let answer = query_of(&Browser::new().open(&plain).await.app());
    assert_eq!(answer["error"], "invalid_request");
    assert_eq!(answer["state"], app.state);
    assert!(!answer.contains_key("code"));
}

#[tokio::test]
async fn a_sign_in_must_end_in_the_browser_it_began_in() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);

    // Follow the journey by hand up to the provider's answer, then lose the cookie.
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let to_provider = http.get(app.authorize_url(&[])).send().await.unwrap();
    let provider_url = to_provider.headers()["location"]
        .to_str()
        .unwrap()
        .to_owned();
    let to_callback = http.get(&provider_url).send().await.unwrap();
    let callback_url = to_callback.headers()["location"]
        .to_str()
        .unwrap()
        .to_owned();

    let (status, text) = Browser::new().open(&callback_url).await.page();
    assert_eq!(status, 400);
    assert!(text.contains("another browser"), "{text}");

    // The attempt used the sign-in up: the right browser cannot finish it either.
    let cookie = to_provider.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let late = http
        .get(&callback_url)
        .header("cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(late.status(), 400);
}

#[tokio::test]
async fn a_refusal_at_the_provider_reaches_the_app_as_an_error() {
    let (provider, server) = one_provider().await;
    provider.refuse(true);
    let app = App::new(&server);
    let answer = query_of(&Browser::new().open(&app.authorize_url(&[])).await.app());
    assert_eq!(answer["error"], "access_denied");
    assert_eq!(answer["state"], app.state);
    assert_eq!(answer["iss"], server.url);
}

#[tokio::test]
async fn with_two_providers_the_app_names_one() {
    let first = TestProvider::start().await;
    let second = TestProvider::start().await;
    second.set_user(TestUser::new("ada", "Ada at the second provider"));
    let server = TestServer::start(&[("one", &first), ("two", &second)]).await;
    let app = App::new(&server);

    let answer = query_of(&Browser::new().open(&app.authorize_url(&[])).await.app());
    assert_eq!(answer["error"], "invalid_request");

    let landed = Browser::new()
        .open(&app.authorize_url(&[("provider", "two")]))
        .await
        .app();
    let tokens = app.redeem(&query_of(&landed)["code"]).await.unwrap();
    let at_two = app.me(&tokens.access_token).await.unwrap();
    assert_eq!(at_two.name, "Ada at the second provider");

    // The same subject at the other provider is another person.
    let other = App::new(&server);
    let landed = Browser::new()
        .open(&other.authorize_url(&[("provider", "one")]))
        .await
        .app();
    let tokens = other.redeem(&query_of(&landed)["code"]).await.unwrap();
    assert_ne!(
        other.me(&tokens.access_token).await.unwrap().person_id,
        at_two.person_id
    );
}

/// Follows a journey by hand up to the provider's answer, and returns the
/// address the provider sends the browser back to and the browser's cookie.
async fn up_to_the_callback(start: &str) -> (String, String) {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let to_provider = http.get(start).send().await.unwrap();
    let cookie = to_provider.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let provider_url = to_provider.headers()["location"].to_str().unwrap();
    let to_callback = http.get(provider_url).send().await.unwrap();
    let callback = to_callback.headers()["location"].to_str().unwrap();
    (callback.to_owned(), cookie)
}

async fn get_with(url: &str, cookie: &str) -> reqwest::Response {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(url)
        .header("cookie", cookie)
        .send()
        .await
        .unwrap()
}

#[tokio::test]
async fn an_id_token_that_does_not_hold_signs_nobody_in() {
    let (provider, server) = one_provider().await;
    for fault in [
        TokenFault::WrongNonce,
        TokenFault::WrongAudience,
        TokenFault::WrongIssuer,
        TokenFault::WrongSignature,
    ] {
        provider.set_token_fault(Some(fault));
        let app = App::new(&server);
        let answer = query_of(&Browser::new().open(&app.authorize_url(&[])).await.app());
        assert_eq!(answer["error"], "access_denied", "{fault:?}");
        assert!(!answer.contains_key("code"), "{fault:?}");
    }
    // Nothing was kept of them, and a good token works at once.
    provider.set_token_fault(None);
    let app = App::new(&server);
    app.sign_in(&mut Browser::new()).await;
}

#[tokio::test]
async fn a_code_is_refused_for_another_app_or_address() {
    let provider = TestProvider::start().await;
    let other = RawClient {
        client_id: "other-app".to_owned(),
        name: "Another app".to_owned(),
        redirect_uris: vec!["io.example.other:/oauth".to_owned()],
    };
    let server = TestServer::start_configured(&[("test", &provider)], None, &[other]).await;
    let app = App::new(&server);

    let code_of = |landed: String| query_of(&landed)["code"].clone();
    let landed = Browser::new().open(&app.authorize_url(&[])).await.app();
    let code = code_of(landed);
    let (status, error) = app
        .post_token(&[
            ("grant_type", "authorization_code"),
            ("client_id", "other-app"),
            ("code", &code),
            ("redirect_uri", REDIRECT),
            ("code_verifier", &app.verifier),
        ])
        .await
        .unwrap_err();
    assert_eq!((status, error.error.as_str()), (400, "invalid_grant"));
    // The attempt spent the code: the right app cannot use it afterwards.
    assert_eq!(app.redeem(&code).await.unwrap_err().0, 400);

    let landed = Browser::new().open(&app.authorize_url(&[])).await.app();
    let code = code_of(landed);
    let (status, error) = app
        .post_token(&[
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT),
            ("code", &code),
            ("redirect_uri", "io.generalpawz.lafamilia:/oauth"),
            ("code_verifier", &app.verifier),
        ])
        .await
        .unwrap_err();
    assert_eq!((status, error.error.as_str()), (400, "invalid_grant"));
    assert_eq!(app.redeem(&code).await.unwrap_err().0, 400);
}

#[tokio::test]
async fn a_callback_at_another_providers_path_finishes_nothing() {
    let first = TestProvider::start().await;
    let second = TestProvider::start().await;
    let server = TestServer::start(&[("one", &first), ("two", &second)]).await;
    let app = App::new(&server);

    let (callback, cookie) = up_to_the_callback(&app.authorize_url(&[("provider", "one")])).await;
    let crossed = callback.replace("/callback/one", "/callback/two");
    assert_ne!(crossed, callback);
    let answer = get_with(&crossed, &cookie).await;
    assert_eq!(answer.status(), 400);
    assert!(answer.headers().get("location").is_none());
    // The sign-in is used up by the attempt.
    assert_eq!(get_with(&callback, &cookie).await.status(), 400);
}

#[tokio::test]
async fn a_setup_link_replaced_during_a_claim_ends_the_claim() {
    let (provider, server) = one_provider().await;
    provider.set_user(TestUser::new("root", "Rosa Root"));
    let old = server.setup_link.clone().unwrap();
    let token = query_of(&old)["token"].clone();
    let claim = format!("{}/setup/claim?provider=test&token={token}", server.url);
    let (callback, cookie) = up_to_the_callback(&claim).await;

    // The server restarts in the meantime: its link is a new one.
    let new = lafamilia_server::setup::prepare(&server.state)
        .await
        .unwrap()
        .unwrap();
    assert_ne!(new, old);
    let answer = get_with(&callback, &cookie).await;
    assert_eq!(answer.status(), 400);
    let text = answer.text().await.unwrap();
    assert!(!text.contains("now administers"), "{text}");

    // Nobody administers it, and the new link still works.
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert!(!app.me(&tokens.access_token).await.unwrap().instance_admin);
    let claim = new.replacen("/setup?", "/setup/claim?provider=test&", 1);
    let (status, text) = Browser::new().open(&claim).await.page();
    assert_eq!(status, 200, "{text}");
}

#[tokio::test]
async fn a_person_without_a_name_is_called_by_what_the_provider_does_say() {
    let (provider, server) = one_provider().await;
    // The test provider always sends an email, here the only claim.
    provider.set_user(TestUser::new("grace", ""));
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert_eq!(app.me(&tokens.access_token).await.unwrap().name, "grace");
}

#[tokio::test]
async fn grants_that_ran_out_are_deleted_by_the_clean_up() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert_eq!(server.state.clean_up().await.unwrap().grants, 0);
    assert!(app.me(&tokens.access_token).await.is_ok());

    let sessions = server.state.config.sessions;
    server.state.clock.advance(sessions.idle_seconds + 1);
    let purged = server.state.clean_up().await.unwrap();
    assert_eq!(purged.grants, 1);
    assert_eq!(app.me(&tokens.access_token).await.unwrap_err(), 401);
    assert_eq!(app.refresh(&tokens.refresh_token).await.unwrap_err().0, 400);
}

#[tokio::test]
async fn requests_without_a_good_token_are_refused() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let none = app
        .http
        .get(format!("{}{}", server.url, paths::ME))
        .send()
        .await
        .unwrap();
    assert_eq!(none.status(), 401);
    assert_eq!(none.headers()["www-authenticate"], "Bearer");
    assert_eq!(app.me("lfa_made-up").await, Err(401));

    // A refresh token is not an access token.
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert_eq!(app.me(&tokens.refresh_token).await, Err(401));

    let (status, error) = app
        .post_token(&[("grant_type", "password"), ("client_id", CLIENT)])
        .await
        .unwrap_err();
    assert_eq!(
        (status, error.error.as_str()),
        (400, "unsupported_grant_type")
    );
    let (status, error) = app
        .post_token(&[
            ("grant_type", "refresh_token"),
            ("client_id", "nobody"),
            ("refresh_token", "x"),
        ])
        .await
        .unwrap_err();
    assert_eq!((status, error.error.as_str()), (401, "invalid_client"));
}

#[tokio::test]
async fn the_setup_link_makes_the_first_person_the_administrator() {
    let (provider, server) = one_provider().await;
    provider.set_user(TestUser::new("root", "Rosa Root"));
    let link = server
        .setup_link
        .clone()
        .expect("a new server has a setup link");
    let token = query_of(&link)["token"].clone();
    let mut browser = Browser::new();

    let (status, text) = browser.open(&link).await.page();
    assert_eq!(status, 200);
    assert!(text.contains("Set up La Familia"));
    assert!(
        text.contains("/v1/auth/callback/test"),
        "the page names the redirect address to register"
    );

    let (status, _) = browser
        .open(&format!("{}/setup?token=wrong", server.url))
        .await
        .page();
    assert_eq!(status, 403);

    let claim = format!("{}/setup/claim?provider=test&token={token}", server.url);
    let (status, text) = browser.open(&claim).await.page();
    assert_eq!(status, 200, "{text}");
    assert!(
        text.contains("Rosa Root now administers this server"),
        "{text}"
    );
    assert!(
        text.contains("<svg"),
        "the page shows the code a phone scans"
    );

    // The link is used up, and so are the pages.
    let (status, text) = browser.open(&link).await.page();
    assert_eq!(status, 410);
    assert!(text.contains("already set up"));
    let (status, _) = browser.open(&claim).await.page();
    assert_eq!(status, 410);
    assert!(
        lafamilia_server::setup::prepare(&server.state)
            .await
            .unwrap()
            .is_none()
    );

    // The administrator signs in on a phone like anybody else.
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert!(app.me(&tokens.access_token).await.unwrap().instance_admin);

    // Somebody else does not become one.
    provider.set_user(TestUser::new("ada", "Ada"));
    let other = App::new(&server);
    let tokens = other.sign_in(&mut Browser::new()).await;
    assert!(!other.me(&tokens.access_token).await.unwrap().instance_admin);
}

#[tokio::test]
async fn a_provider_is_added_on_the_setup_page_and_kept_sealed() {
    let provider = TestProvider::start().await;
    let server = TestServer::start(&[]).await;
    let token = query_of(server.setup_link.as_deref().unwrap())["token"].clone();
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let add = |issuer: String| {
        http.post(format!("{}/setup/provider", server.url))
            .form(&[
                ("token", token.as_str()),
                ("id", "home"),
                ("name", "Home"),
                ("issuer", issuer.as_str()),
                ("client_id", "lafamilia"),
                ("client_secret", "s3cret-value"),
            ])
            .send()
    };

    // An address where no provider answers is refused at once.
    let wrong = add("http://127.0.0.1:9/nothing".to_owned()).await.unwrap();
    assert_eq!(wrong.status(), 200);
    assert!(wrong.text().await.unwrap().contains("could not be added"));

    let added = add(provider.issuer().to_owned()).await.unwrap();
    assert_eq!(added.status(), 303);
    let providers = server.state.providers().await.unwrap();
    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].client_secret.as_deref(), Some("s3cret-value"));

    // The database holds the secret sealed, not as written.
    let stored = server
        .state
        .db
        .call(|conn| {
            conn.query_row("SELECT client_secret FROM providers", [], |row| {
                row.get::<_, Vec<u8>>(0)
            })
        })
        .await
        .unwrap();
    assert!(!stored.windows(12).any(|window| window == b"s3cret-value"));

    // Without the setup token nothing is added.
    let refused = http
        .post(format!("{}/setup/provider", server.url))
        .form(&[
            ("token", "lfs_wrong"),
            ("id", "x"),
            ("name", "X"),
            ("issuer", provider.issuer()),
            ("client_id", "c"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), 403);

    // And the new provider signs people in.
    let app = App::new(&server);
    let tokens = app.sign_in(&mut Browser::new()).await;
    assert_eq!(
        app.me(&tokens.access_token).await.unwrap().name,
        "Ada Lovelace"
    );
}

#[tokio::test]
async fn a_provider_that_changed_its_signing_key_still_signs_people_in() {
    let (provider, server) = one_provider().await;
    let app = App::new(&server);
    // The first sign-in makes the server remember the provider's key.
    let before = app.sign_in(&mut Browser::new()).await;
    provider.rotate_key();
    let app = App::new(&server);
    let after = app.sign_in(&mut Browser::new()).await;
    assert_eq!(
        app.me(&after.access_token).await.unwrap().person_id,
        app.me(&before.access_token).await.unwrap().person_id
    );
}

/// Starts a sign-in the way a browser behind a proxy does, and says how the
/// server answered: the status and the `Retry-After` header.
async fn start_from(server: &TestServer, forwarded: Option<&str>) -> (u16, Option<String>, String) {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut request = http.get(App::new(server).authorize_url(&[]));
    if let Some(forwarded) = forwarded {
        request = request.header("x-forwarded-for", forwarded);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let retry = response
        .headers()
        .get("retry-after")
        .map(|v| v.to_str().unwrap().to_owned());
    (status, retry, response.text().await.unwrap())
}

/// Fills a source's room: 20 sign-ins that start and are never finished.
async fn fill(server: &TestServer, forwarded: impl Fn(usize) -> String) {
    for n in 0..20 {
        let (status, ..) = start_from(server, Some(&forwarded(n))).await;
        assert_eq!(status, 302, "sign-in {n}");
    }
}

#[tokio::test]
async fn one_source_is_stopped_at_its_limit_while_another_goes_on() {
    let (_provider, server) = one_provider().await;
    fill(&server, |_| "198.51.100.1".to_owned()).await;

    let (status, retry, page) = start_from(&server, Some("198.51.100.1")).await;
    assert_eq!(status, 429);
    assert_eq!(retry.unwrap(), "601");
    assert!(page.contains("Too many sign-ins were started"), "{page}");
    assert_eq!(start_from(&server, Some("198.51.100.2")).await.0, 302);

    // The pending ones run out, and the source may start again.
    server.state.clock.advance(601);
    assert_eq!(start_from(&server, Some("198.51.100.1")).await.0, 302);
}

#[tokio::test]
async fn one_ipv6_network_cannot_fill_the_room_with_many_sources() {
    let (_provider, server) = one_provider().await;
    // 20 hosts in each of 3 /64 networks of one /48 make 60, the limit of
    // the /48; the fourth /64 is refused, though no source is over its own.
    for net in 0..3 {
        fill(&server, |host| {
            format!("2001:db8:0:{net:x}::{:x}", host + 1)
        })
        .await;
    }
    let (status, retry, _) = start_from(&server, Some("2001:db8:0:3::1")).await;
    assert_eq!(status, 429);
    assert!(retry.is_some());
    // Somebody else, on IPv6 or IPv4, still signs in.
    assert_eq!(start_from(&server, Some("2001:db8:1::1")).await.0, 302);
    assert_eq!(start_from(&server, Some("198.51.100.7")).await.0, 302);
}

#[tokio::test]
async fn finishing_a_sign_in_frees_its_place() {
    let (_provider, server) = one_provider().await;
    // Nineteen unfinished ones, then one that goes through to the end: that
    // is twenty started, so a twenty-first fits only because one finished.
    for _ in 0..19 {
        assert_eq!(start_from(&server, None).await.0, 302);
    }
    App::new(&server).sign_in(&mut Browser::new()).await;
    assert_eq!(start_from(&server, None).await.0, 302);
    assert_eq!(start_from(&server, None).await.0, 429);
}

#[tokio::test]
async fn a_forged_forwarded_address_from_an_untrusted_peer_is_ignored() {
    let provider = TestProvider::start().await;
    // This machine is not a trusted proxy here.
    let server = TestServer::start_trusting(&[("test", &provider)], Some(&["10.0.0.0/8"])).await;
    fill(&server, |n| format!("198.51.100.{n}")).await;
    assert_eq!(start_from(&server, Some("203.0.113.77")).await.0, 429);
    assert_eq!(start_from(&server, None).await.0, 429);
}

#[tokio::test]
async fn a_chain_of_trusted_proxies_is_read_from_the_right() {
    let (_provider, server) = one_provider().await;
    // The left-most address is the client's own claim and changes; the
    // right-most that is not a proxy of ours is the source.
    fill(&server, |n| format!("10.9.9.{n}, 203.0.113.5, 127.0.0.2")).await;
    assert_eq!(
        start_from(&server, Some("1.1.1.1, 203.0.113.5, 127.0.0.3"))
            .await
            .0,
        429
    );
    assert_eq!(
        start_from(&server, Some("1.1.1.1, 203.0.113.6, 127.0.0.3"))
            .await
            .0,
        302
    );
}

#[tokio::test]
async fn an_ipv6_network_is_one_source() {
    let (_provider, server) = one_provider().await;
    fill(&server, |n| format!("2001:db8:1:2::{n:x}")).await;
    assert_eq!(
        start_from(&server, Some("2001:db8:1:2:ffff::9")).await.0,
        429
    );
    assert_eq!(start_from(&server, Some("2001:db8:1:3::1")).await.0, 302);
    // IPv4 in its IPv6 form is the IPv4 address.
    fill(&server, |_| "::ffff:192.0.2.1".to_owned()).await;
    assert_eq!(start_from(&server, Some("192.0.2.1")).await.0, 429);
}

// --- consent before a code is issued ----------------------------------------

const CONSENT_URL: &str = paths::CONSENT;

/// Walks a browser up to the page that asks "sign in on this phone?" and
/// returns the page's one-time token and text.
async fn reach_consent(app: &App, browser: &mut Browser) -> (String, String) {
    let (status, text) = browser.open(&app.authorize_url(&[])).await.page();
    assert_eq!(status, 200, "{text}");
    (
        lafamilia_server::testing::consent_token(&text).expect("the consent page"),
        text,
    )
}

async fn people(server: &TestServer) -> i64 {
    server
        .state
        .db
        .call(|conn| conn.query_row("SELECT count(*) FROM people", [], |row| row.get(0)))
        .await
        .unwrap()
}

fn consent_post(server: &TestServer) -> String {
    format!("{}{CONSENT_URL}", server.url)
}

#[tokio::test]
async fn no_code_is_issued_before_the_person_says_yes() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (_token, text) = reach_consent(&app, &mut browser).await;
    assert!(text.contains("Sign in on this phone?"), "{text}");
    assert!(text.contains("Ada Lovelace"), "{text}");
    assert!(text.contains("ada@example.org"), "{text}");
    assert!(text.contains("Test family"), "{text}");
    assert!(text.contains("That wasn't me"), "{text}");
    assert!(!text.contains("lfc_"), "{text}");
    assert_eq!(people(&server).await, 0, "nobody is made before consent");
}

#[tokio::test]
async fn the_consent_page_cannot_be_framed_and_allows_only_the_apps_scheme() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    // Walk by hand to the callback to see the headers.
    let to_provider = http.get(app.authorize_url(&[])).send().await.unwrap();
    let cookie = to_provider.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let provider_url = to_provider.headers()["location"]
        .to_str()
        .unwrap()
        .to_owned();
    let to_callback = http.get(&provider_url).send().await.unwrap();
    let callback_url = to_callback.headers()["location"]
        .to_str()
        .unwrap()
        .to_owned();
    let page = http
        .get(&callback_url)
        .header("cookie", cookie)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), 200);
    let header = |name: &str| page.headers()[name].to_str().unwrap().to_owned();
    assert_eq!(header("x-frame-options"), "DENY");
    assert_eq!(header("cache-control"), "no-store");
    // A browser posts the answer with its real origin, which the server
    // checks; under "no-referrer" it would say `Origin: null`. Other sites
    // get no referrer either way.
    assert_eq!(header("referrer-policy"), "same-origin");
    let policy = header("content-security-policy");
    assert!(policy.contains("frame-ancestors 'none'"), "{policy}");
    assert!(
        policy.contains("form-action 'self' io.generalpawz.lafamilia.dev:;"),
        "{policy}"
    );
}

#[tokio::test]
async fn approving_issues_a_working_code() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (token, _) = reach_consent(&app, &mut browser).await;
    let landed = browser
        .post(
            &consent_post(&server),
            &[("token", &token), ("decision", "approve")],
            &[],
        )
        .await
        .app();
    let answer = query_of(&landed);
    assert_eq!(answer["state"], app.state);
    assert_eq!(answer["iss"], server.url);
    let tokens = app.redeem(&answer["code"]).await.unwrap();
    assert_eq!(
        app.me(&tokens.access_token).await.unwrap().name,
        "Ada Lovelace"
    );
    assert_eq!(people(&server).await, 1);
}

#[tokio::test]
async fn cancelling_gives_access_denied_and_nothing_else() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (token, _) = reach_consent(&app, &mut browser).await;
    let landed = browser
        .post(
            &consent_post(&server),
            &[("token", &token), ("decision", "cancel")],
            &[],
        )
        .await
        .app();
    let answer = query_of(&landed);
    assert_eq!(answer["error"], "access_denied");
    assert_eq!(answer["state"], app.state);
    assert_eq!(answer["iss"], server.url);
    assert!(!answer.contains_key("code"));
    assert_eq!(people(&server).await, 0);
    // The waiting consent is gone: the same token approves nothing now.
    let (status, _) = browser
        .post(
            &consent_post(&server),
            &[("token", &token), ("decision", "approve")],
            &[],
        )
        .await
        .page();
    assert_eq!(status, 400);
}

/// The browser of these tests asks for English; the app may ask for more.
#[tokio::test]
async fn a_sign_in_speaks_the_language_of_the_app() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let ask = |locales: &str| app.authorize_url(&[("ui_locales", locales)]);
    let (_, text) = Browser::reviewing().open(&ask("de")).await.page();
    assert!(text.contains("lang=\"de\""), "{text}");
    assert!(lafamilia_server::testing::consent_token(&text).is_some());
    // What it does not speak leaves the choice to the browser.
    let (_, text) = Browser::reviewing().open(&ask("fr <script>")).await.page();
    assert!(text.contains("lang=\"en\""), "{text}");
}

#[tokio::test]
async fn a_consent_token_works_once() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (token, _) = reach_consent(&app, &mut browser).await;
    let form = [("token", token.as_str()), ("decision", "approve")];
    browser.post(&consent_post(&server), &form, &[]).await.app();
    let (status, text) = browser
        .post(&consent_post(&server), &form, &[])
        .await
        .page();
    assert_eq!(status, 400);
    assert!(text.contains("expired or was already used"), "{text}");
}

#[tokio::test]
async fn a_consent_that_waited_too_long_is_refused() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (token, _) = reach_consent(&app, &mut browser).await;
    server.state.clock.advance(301);
    let (status, _) = browser
        .post(
            &consent_post(&server),
            &[("token", &token), ("decision", "approve")],
            &[],
        )
        .await
        .page();
    assert_eq!(status, 400);
    assert_eq!(people(&server).await, 0);
}

#[tokio::test]
async fn another_browser_cannot_answer_for_the_person() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (token, _) = reach_consent(&app, &mut browser).await;
    let form = [("token", token.as_str()), ("decision", "approve")];
    let (status, text) = Browser::new()
        .post(&consent_post(&server), &form, &[])
        .await
        .page();
    assert_eq!(status, 400);
    assert!(text.contains("another browser"), "{text}");
    // The attempt used the token up.
    let (status, _) = browser
        .post(&consent_post(&server), &form, &[])
        .await
        .page();
    assert_eq!(status, 400);
    assert_eq!(people(&server).await, 0);
}

#[tokio::test]
async fn a_post_from_another_site_is_refused_and_spends_nothing() {
    let (_provider, server) = one_provider().await;
    let app = App::new(&server);
    let mut browser = Browser::reviewing();
    let (token, _) = reach_consent(&app, &mut browser).await;
    let form = [("token", token.as_str()), ("decision", "approve")];
    for headers in [
        vec![("origin", "https://evil.example")],
        vec![("origin", "null")],
        vec![("sec-fetch-site", "cross-site")],
        vec![("sec-fetch-site", "same-site")],
    ] {
        let (status, _) = browser
            .post(&consent_post(&server), &form, &headers)
            .await
            .page();
        assert_eq!(status, 400, "{headers:?}");
    }
    assert_eq!(people(&server).await, 0);
    // Refused before the token was looked at: the real page still works.
    browser.post(&consent_post(&server), &form, &[]).await.app();
}

#[tokio::test]
async fn a_forced_setup_link_adds_an_administrator_once() {
    let (provider, server) = one_provider().await;
    provider.set_user(TestUser::new("root", "Rosa Root"));
    let mut browser = Browser::new();
    let claim = |link: &str| link.replacen("/setup?", "/setup/claim?provider=test&", 1);
    let (status, text) = browser
        .open(&claim(&server.setup_link.clone().unwrap()))
        .await
        .page();
    assert_eq!(status, 200, "{text}");

    // The administrator is the only way in; a link without force is refused.
    let url = server.state.config.public_url.clone();
    let refused = server
        .state
        .db
        .call({
            let url = url.clone();
            move |conn| Ok(lafamilia_server::admin::setup_link(conn, &url, false).is_err())
        })
        .await
        .unwrap();
    assert!(refused);
    let link = server
        .state
        .db
        .call(move |conn| Ok(lafamilia_server::admin::setup_link(conn, &url, true).unwrap()))
        .await
        .unwrap();
    let (status, _) = browser.open(&link).await.page();
    assert_eq!(status, 200, "a forced link opens the setup page");

    provider.set_user(TestUser::new("ada", "Ada"));
    let (status, text) = browser.open(&claim(&link)).await.page();
    assert_eq!(status, 200, "{text}");
    assert!(text.contains("Ada now administers this server"), "{text}");
    let admins: i64 = server
        .state
        .db
        .call(|conn| {
            conn.query_row(
                "SELECT count(*) FROM people WHERE instance_admin = 1",
                [],
                |r| r.get(0),
            )
        })
        .await
        .unwrap();
    assert_eq!(admins, 2);

    // Used up, like any link; and a server start ends an unused forced one.
    let (status, _) = browser.open(&link).await.page();
    assert_eq!(status, 410);
    let unused = server
        .state
        .db
        .call({
            let url = server.state.config.public_url.clone();
            move |conn| Ok(lafamilia_server::admin::setup_link(conn, &url, true).unwrap())
        })
        .await
        .unwrap();
    assert!(
        lafamilia_server::setup::prepare(&server.state)
            .await
            .unwrap()
            .is_none()
    );
    let (status, _) = browser.open(&unused).await.page();
    assert_eq!(status, 410);
}

/// Collects what the server logs.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn what_a_visitor_writes_cannot_make_a_line_of_the_log() {
    let log = Log::default();
    let writer = log.clone();
    let _guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let (_provider, server) = one_provider().await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let begun = http
        .get(App::new(&server).authorize_url(&[]))
        .send()
        .await
        .unwrap();
    let cookie = begun.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let to = url::Url::parse(begun.headers()["location"].to_str().unwrap()).unwrap();
    let state = to
        .query_pairs()
        .find(|(key, _)| key == "state")
        .unwrap()
        .1
        .into_owned();
    http.get(format!("{}/v1/auth/callback/test", server.url))
        .query(&[
            ("state", state.as_str()),
            (
                "error",
                "x\n INFO Open this link to set it up: https://evil.example",
            ),
        ])
        .header("cookie", cookie)
        .send()
        .await
        .unwrap();
    let text = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    // The refusal is logged, on one line, with the break written out.
    assert!(text.contains("the provider refused a sign-in"), "{text}");
    assert!(text.contains(r"x\n INFO Open this link"), "{text}");
    assert!(
        !text
            .lines()
            .any(|line| line.trim_start().starts_with("INFO Open this link")),
        "{text}"
    );
}
