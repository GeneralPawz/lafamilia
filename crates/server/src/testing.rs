//! What tests need to sign somebody in for real: an identity provider that
//! says yes to everybody, a server on a free port, and a stand-in for the
//! browser that carries a person from one to the other.
//!
//! Only built with the `test-support` feature.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use openidconnect::core::{
    CoreEdDsaPrivateSigningKey, CoreIdToken, CoreIdTokenClaims, CoreJsonWebKeySet,
    CoreJwsSigningAlgorithm,
};
use openidconnect::{
    Audience, EmptyAdditionalClaims, EndUserEmail, EndUserName, IssuerUrl, JsonWebKeyId, Nonce,
    PrivateSigningKey, StandardClaims, SubjectIdentifier, reqwest,
};
use serde_json::json;

use crate::config::{Config, RawClient, RawConfig, RawProvider};
use crate::{AppState, router, secrets};

/// Who the test provider says is signing in.
#[derive(Debug, Clone)]
pub struct TestUser {
    pub subject: String,
    pub name: String,
    pub email: Option<String>,
}

impl TestUser {
    pub fn new(subject: &str, name: &str) -> Self {
        Self {
            subject: subject.to_owned(),
            name: name.to_owned(),
            email: Some(format!("{subject}@example.org")),
        }
    }
}

/// What is wrong with the ID token a [`TestProvider`] hands out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenFault {
    /// The nonce is not the one the sign-in began with.
    WrongNonce,
    /// The token is meant for another app.
    WrongAudience,
    /// The token names another issuer.
    WrongIssuer,
    /// The token is signed with a key the provider does not publish.
    WrongSignature,
}

struct Issued {
    nonce: Option<String>,
    client_id: String,
    redirect_uri: String,
    challenge: Option<String>,
    user: TestUser,
}

struct ProviderInner {
    issuer: String,
    key: Mutex<CoreEdDsaPrivateSigningKey>,
    user: Mutex<TestUser>,
    codes: Mutex<HashMap<String, Issued>>,
    /// When set, the provider refuses every sign-in, as when a person
    /// presses "cancel".
    refuse: Mutex<bool>,
    /// When set, every ID token has this fault.
    fault: Mutex<Option<TokenFault>>,
}

/// An OpenID Connect provider for tests. It asks nobody anything: whoever
/// arrives is signed in as the current [`TestUser`].
#[derive(Clone)]
pub struct TestProvider(Arc<ProviderInner>);

/// A new Ed25519 signing key.
fn new_key() -> CoreEdDsaPrivateSigningKey {
    // PKCS#8: a fixed header and 32 key bytes.
    let mut der = vec![
        0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04,
        0x20,
    ];
    der.extend_from_slice(&secrets::random::<32>());
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
        STANDARD.encode(der)
    );
    CoreEdDsaPrivateSigningKey::from_ed25519_pem(&pem, Some(JsonWebKeyId::new("test".to_owned())))
        .expect("a signing key")
}

impl TestProvider {
    /// Replaces the signing key, as providers do now and then.
    pub fn rotate_key(&self) {
        *self.0.key.lock().unwrap() = new_key();
    }

    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port");
        let issuer = format!("http://{}", listener.local_addr().expect("an address"));
        let provider = Self(Arc::new(ProviderInner {
            issuer,
            key: Mutex::new(new_key()),
            user: Mutex::new(TestUser::new("ada", "Ada Lovelace")),
            codes: Mutex::new(HashMap::new()),
            refuse: Mutex::new(false),
            fault: Mutex::new(None),
        }));
        let app = Router::new()
            .route("/.well-known/openid-configuration", get(discovery))
            .route("/jwks", get(jwks))
            .route("/auth", get(authorize))
            .route("/token", post(token))
            .with_state(provider.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        provider
    }

    pub fn issuer(&self) -> &str {
        &self.0.issuer
    }

    /// From now on this is who signs in.
    pub fn set_user(&self, user: TestUser) {
        *self.0.user.lock().unwrap() = user;
    }

    /// From now on sign-ins are refused, or accepted again.
    pub fn refuse(&self, refuse: bool) {
        *self.0.refuse.lock().unwrap() = refuse;
    }

    /// From now on ID tokens have this fault, or none.
    pub fn set_token_fault(&self, fault: Option<TokenFault>) {
        *self.0.fault.lock().unwrap() = fault;
    }

    /// This provider as an entry of the server's configuration.
    pub fn as_config(&self, id: &str) -> RawProvider {
        RawProvider {
            id: id.to_owned(),
            name: format!("Test provider {id}"),
            issuer: self.0.issuer.clone(),
            client_id: "lafamilia".to_owned(),
            client_secret_env: None,
            client_secret_file: None,
            scopes: None,
        }
    }
}

async fn discovery(State(provider): State<TestProvider>) -> Json<serde_json::Value> {
    let issuer = &provider.0.issuer;
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/auth"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["EdDSA"],
    }))
}

async fn jwks(State(provider): State<TestProvider>) -> Json<CoreJsonWebKeySet> {
    Json(CoreJsonWebKeySet::new(vec![
        provider.0.key.lock().unwrap().as_verification_key(),
    ]))
}

async fn authorize(
    State(provider): State<TestProvider>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let (Some(redirect_uri), Some(state), Some(client_id)) = (
        query.get("redirect_uri"),
        query.get("state"),
        query.get("client_id"),
    ) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let mut back = url::Url::parse(redirect_uri).expect("a redirect address");
    if *provider.0.refuse.lock().unwrap() {
        back.query_pairs_mut()
            .append_pair("error", "access_denied")
            .append_pair("state", state);
    } else {
        let code = secrets::new_token("code_");
        provider.0.codes.lock().unwrap().insert(
            code.clone(),
            Issued {
                nonce: query.get("nonce").cloned(),
                client_id: client_id.clone(),
                redirect_uri: redirect_uri.clone(),
                challenge: query.get("code_challenge").cloned(),
                user: provider.0.user.lock().unwrap().clone(),
            },
        );
        back.query_pairs_mut()
            .append_pair("code", &code)
            .append_pair("state", state);
    }
    (StatusCode::FOUND, [(header::LOCATION, back.to_string())]).into_response()
}

async fn token(
    State(provider): State<TestProvider>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let refused = |why: &str| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid_grant", "error_description": why })),
        )
            .into_response()
    };
    let Some(issued) = form
        .get("code")
        .and_then(|code| provider.0.codes.lock().unwrap().remove(code))
    else {
        return refused("unknown code");
    };
    if form.get("redirect_uri") != Some(&issued.redirect_uri) {
        return refused("another redirect address");
    }
    if let Some(challenge) = &issued.challenge {
        let fits = form
            .get("code_verifier")
            .is_some_and(|v| secrets::pkce_challenge(v) == *challenge);
        if !fits {
            return refused("the verifier does not fit");
        }
    }
    let now = chrono::Utc::now();
    let fault = *provider.0.fault.lock().unwrap();
    let mut standard = StandardClaims::new(SubjectIdentifier::new(issued.user.subject.clone()));
    // A person without a name has none in the token.
    if !issued.user.name.is_empty() {
        standard = standard.set_name(Some(EndUserName::new(issued.user.name.clone()).into()));
    }
    if let Some(email) = &issued.user.email {
        standard = standard.set_email(Some(EndUserEmail::new(email.clone())));
    }
    let issuer = match fault {
        Some(TokenFault::WrongIssuer) => format!("{}/other", provider.0.issuer),
        _ => provider.0.issuer.clone(),
    };
    let audience = match fault {
        Some(TokenFault::WrongAudience) => "another-app".to_owned(),
        _ => issued.client_id,
    };
    let nonce = match fault {
        Some(TokenFault::WrongNonce) => Some("not-the-nonce".to_owned()),
        _ => issued.nonce,
    };
    let claims = CoreIdTokenClaims::new(
        IssuerUrl::new(issuer).expect("an issuer"),
        vec![Audience::new(audience)],
        now + chrono::Duration::minutes(5),
        now,
        standard,
        EmptyAdditionalClaims {},
    )
    .set_nonce(nonce.map(Nonce::new));
    let published = provider.0.key.lock().unwrap();
    let stranger;
    let signing_key = if fault == Some(TokenFault::WrongSignature) {
        stranger = new_key();
        &stranger
    } else {
        &*published
    };
    let id_token = CoreIdToken::new(
        claims,
        signing_key,
        CoreJwsSigningAlgorithm::EdDsa,
        None,
        None,
    )
    .expect("a signed token");
    Json(json!({
        "access_token": secrets::new_token("at_"),
        "token_type": "Bearer",
        "expires_in": 300,
        "id_token": id_token.to_string(),
    }))
    .into_response()
}

/// A La Familia server on a free port of this machine, with its data in a
/// folder that goes away with it.
pub struct TestServer {
    pub url: String,
    pub state: AppState,
    /// The setup link, while the server has no administrator.
    pub setup_link: Option<String>,
    _data: tempfile::TempDir,
}

impl TestServer {
    /// Starts a server that knows the given providers, each under its id.
    pub async fn start(providers: &[(&str, &TestProvider)]) -> Self {
        Self::start_trusting(providers, None).await
    }

    /// Like [`TestServer::start`], with the `trusted_proxies` setting given
    /// (`None` leaves the default: this machine only).
    pub async fn start_trusting(
        providers: &[(&str, &TestProvider)],
        trusted_proxies: Option<&[&str]>,
    ) -> Self {
        Self::start_configured(providers, trusted_proxies, &[]).await
    }

    /// Like [`TestServer::start_trusting`], with more app clients than the
    /// ones that ship with the server.
    pub async fn start_configured(
        providers: &[(&str, &TestProvider)],
        trusted_proxies: Option<&[&str]>,
        clients: &[RawClient],
    ) -> Self {
        Self::start_with(providers, trusted_proxies, clients, None, &[], None).await
    }

    /// Like [`TestServer::start`], with `blob_quota_mb` given: the room a
    /// household has for photos.
    pub async fn start_with_quota(providers: &[(&str, &TestProvider)], quota_mb: u64) -> Self {
        Self::start_with(providers, None, &[], Some(quota_mb), &[], None).await
    }

    /// Like [`TestServer::start`], with `space_quota_mb` given: the room for
    /// the stored operations of one space.
    pub async fn start_with_space_quota(
        providers: &[(&str, &TestProvider)],
        quota_mb: u64,
    ) -> Self {
        Self::start_with(providers, None, &[], None, &[], Some(quota_mb)).await
    }

    /// Like [`TestServer::start`], with `push_hosts` given: the push
    /// services that may be on this machine. The pushes are sent.
    pub async fn start_pushing(providers: &[(&str, &TestProvider)], push_hosts: &[&str]) -> Self {
        Self::start_with(providers, None, &[], None, push_hosts, None).await
    }

    /// The server's data folder.
    pub fn data_dir(&self) -> &std::path::Path {
        self._data.path()
    }

    async fn start_with(
        providers: &[(&str, &TestProvider)],
        trusted_proxies: Option<&[&str]>,
        clients: &[RawClient],
        quota_mb: Option<u64>,
        push_hosts: &[&str],
        space_quota_mb: Option<u64>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port");
        let addr: SocketAddr = listener.local_addr().expect("an address");
        let data = tempfile::tempdir().expect("a folder");
        let raw = RawConfig {
            name: Some("Test family".to_owned()),
            public_url: Some(format!("http://{addr}")),
            listen: Some(addr.to_string()),
            data_dir: Some(data.path().to_owned()),
            allow_http: true,
            trusted_proxies: trusted_proxies
                .map(|list| list.iter().map(|net| (*net).to_owned()).collect()),
            oidc: providers
                .iter()
                .map(|(id, provider)| provider.as_config(id))
                .collect(),
            oauth_clients: clients.to_vec(),
            blob_quota_mb: quota_mb,
            space_quota_mb,
            push_hosts: Some(push_hosts.iter().map(|host| (*host).to_owned()).collect()),
            ..RawConfig::default()
        };
        let config = Config::from_raw(raw, &|_| None).expect("a configuration");
        let url = config.public_url.clone();
        let state = AppState::open(config).expect("a server");
        let setup_link = crate::setup::prepare(&state).await.expect("a setup link");
        state.spawn_push();
        let app = router(state.clone());
        tokio::spawn(async move {
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        Self {
            url,
            state,
            setup_link,
            _data: data,
        }
    }
}

/// A stand-in for the system browser: it follows redirects by hand, keeps
/// cookies per host, and stops where a real browser would hand over to an
/// app or show a page.
pub struct Browser {
    http: reqwest::Client,
    cookies: HashMap<String, HashMap<String, String>>,
    /// Whether to stop at the page that asks "sign in on this phone?"
    /// instead of saying yes to it.
    reviewing: bool,
}

/// Where a browser's journey ended.
#[derive(Debug)]
pub enum Landed {
    /// An address the browser cannot open itself, such as an app's own
    /// scheme: this is what the app receives.
    App(String),
    /// A page, with its status and text.
    Page(u16, String),
}

impl Landed {
    /// The address handed to the app. Panics on a page: the test expected a
    /// sign-in to reach the app.
    pub fn app(self) -> String {
        match self {
            Landed::App(url) => url,
            Landed::Page(status, text) => panic!("the browser stayed on a page ({status}): {text}"),
        }
    }

    pub fn page(self) -> (u16, String) {
        match self {
            Landed::Page(status, text) => (status, text),
            Landed::App(url) => panic!("the browser was sent to the app: {url}"),
        }
    }
}

impl Default for Browser {
    fn default() -> Self {
        Self::new()
    }
}

impl Browser {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("an HTTP client");
        Self {
            http,
            cookies: HashMap::new(),
            reviewing: false,
        }
    }

    /// A browser whose person reads the consent page: it stops there. The
    /// one from [`Browser::new`] presses "Sign in" at once.
    pub fn reviewing() -> Self {
        Self {
            reviewing: true,
            ..Self::new()
        }
    }

    /// Forgets every cookie, as a different browser would not have them.
    pub fn clear_cookies(&mut self) {
        self.cookies.clear();
    }

    /// Opens an address and follows it to where it ends.
    pub async fn open(&mut self, url: &str) -> Landed {
        self.travel(url, None, &[]).await
    }

    /// Posts a form, with these extra headers, and follows what comes back.
    pub async fn post(
        &mut self,
        url: &str,
        form: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> Landed {
        self.travel(url, Some(form), headers).await
    }

    async fn travel(
        &mut self,
        url: &str,
        mut form: Option<&[(&str, &str)]>,
        extra: &[(&str, &str)],
    ) -> Landed {
        let mut url = url.to_owned();
        let mut extra = extra;
        for _ in 0..10 {
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Landed::App(url);
            }
            let parsed = url::Url::parse(&url).expect("an address");
            let host = format!(
                "{}:{}",
                parsed.host_str().unwrap_or_default(),
                parsed.port().unwrap_or(0)
            );
            let mut request = match form.take() {
                Some(form) => self.http.post(&url).form(form),
                None => self.http.get(&url),
            }
            .header("accept-language", "en");
            for (name, value) in std::mem::take(&mut extra) {
                request = request.header(*name, *value);
            }
            if let Some(jar) = self.cookies.get(&host).filter(|jar| !jar.is_empty()) {
                let header: Vec<String> = jar
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect();
                request = request.header("cookie", header.join("; "));
            }
            let response = request.send().await.expect("an answer");
            for value in response.headers().get_all("set-cookie") {
                let text = value.to_str().unwrap_or_default();
                let pair = text.split(';').next().unwrap_or_default();
                if let Some((name, value)) = pair.split_once('=') {
                    let jar = self.cookies.entry(host.clone()).or_default();
                    if value.is_empty() || text.contains("Max-Age=0") {
                        jar.remove(name);
                    } else {
                        jar.insert(name.to_owned(), value.to_owned());
                    }
                }
            }
            let status = response.status();
            if status.is_redirection() {
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .expect("a location");
                url = parsed
                    .join(location)
                    .map_or_else(|_| location.to_owned(), |joined| joined.to_string());
                continue;
            }
            let text = response.text().await.unwrap_or_default();
            if !self.reviewing
                && status.is_success()
                && let Some(token) = consent_token(&text)
            {
                let origin = parsed.origin().ascii_serialization();
                let answer = [("token", token.as_str()), ("decision", "approve")];
                let send = [
                    ("origin", origin.as_str()),
                    ("sec-fetch-site", "same-origin"),
                ];
                let post = format!("{origin}{}", lafamilia_api::paths::CONSENT);
                return Box::pin(self.travel(&post, Some(&answer), &send)).await;
            }
            return Landed::Page(status.as_u16(), text);
        }
        panic!("the browser was sent in circles");
    }
}

/// The one-time token in the hidden field of the consent page, if this is
/// that page.
pub fn consent_token(page: &str) -> Option<String> {
    if !page.contains(lafamilia_api::paths::CONSENT) {
        return None;
    }
    let rest = page.split("name=\"token\" value=\"").nth(1)?;
    Some(rest.split('"').next()?.to_owned())
}

impl TestServer {
    /// Signs in whoever the provider currently presents, the way an app
    /// does, and returns an access token. For a server with one provider.
    pub async fn access_token(&self) -> String {
        let verifier = crate::secrets::new_token("");
        let mut url =
            url::Url::parse(&format!("{}{}", self.url, lafamilia_api::paths::AUTHORIZE)).unwrap();
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", "lafamilia-android")
            .append_pair("redirect_uri", "io.generalpawz.lafamilia.dev:/oauth")
            .append_pair("state", "test")
            .append_pair("code_challenge", &crate::secrets::pkce_challenge(&verifier))
            .append_pair("code_challenge_method", "S256");
        let landed = Browser::new().open(url.as_str()).await.app();
        let code = url::Url::parse(&landed)
            .unwrap()
            .query_pairs()
            .find(|(key, _)| key == "code")
            .map(|(_, value)| value.into_owned())
            .expect("the sign-in ends with a code");
        let answer = reqwest::Client::new()
            .post(format!("{}{}", self.url, lafamilia_api::paths::TOKEN))
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", "lafamilia-android"),
                ("code", code.as_str()),
                ("redirect_uri", "io.generalpawz.lafamilia.dev:/oauth"),
                ("code_verifier", verifier.as_str()),
            ])
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        serde_json::from_str::<lafamilia_api::TokenResponse>(&answer)
            .unwrap()
            .access_token
    }

    /// Makes whoever the provider currently presents the server's
    /// administrator, through the setup link.
    pub async fn claim(&self) {
        let link = self
            .setup_link
            .as_deref()
            .expect("the server has a setup link");
        let claim = link.replacen("/setup?", "/setup/claim?provider=test&", 1);
        let (status, text) = Browser::new().open(&claim).await.page();
        assert_eq!(status, 200, "{text}");
    }
}

/// What a [`FakePush`] was sent.
#[derive(Debug, Clone)]
pub struct PushReceived {
    pub path: String,
    pub headers: axum::http::HeaderMap,
    pub body: Vec<u8>,
}

struct FakePushInner {
    received: Mutex<Vec<PushReceived>>,
    status: std::sync::atomic::AtomicU16,
    hang: std::sync::atomic::AtomicBool,
    arrived: tokio::sync::Notify,
}

/// A push service on this machine, plain http, that keeps what it is sent.
/// A server reaches it only when its address is in `push_hosts`.
pub struct FakePush {
    port: u16,
    inner: Arc<FakePushInner>,
}

impl FakePush {
    pub async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a free port");
        let port = listener.local_addr().expect("an address").port();
        let inner = Arc::new(FakePushInner {
            received: Mutex::default(),
            status: std::sync::atomic::AtomicU16::new(201),
            hang: std::sync::atomic::AtomicBool::new(false),
            arrived: tokio::sync::Notify::new(),
        });
        let app = Router::new()
            .fallback(
                |State(inner): State<Arc<FakePushInner>>, request: axum::extract::Request| async move {
                    let (parts, body) = request.into_parts();
                    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap_or_default();
                    inner.received.lock().unwrap().push(PushReceived {
                        path: parts.uri.path().to_owned(),
                        headers: parts.headers,
                        body: body.to_vec(),
                    });
                    inner.arrived.notify_waiters();
                    if inner.hang.load(std::sync::atomic::Ordering::SeqCst) {
                        std::future::pending::<()>().await;
                    }
                    StatusCode::from_u16(inner.status.load(std::sync::atomic::Ordering::SeqCst))
                        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
                },
            )
            .with_state(inner.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        Self { port, inner }
    }

    /// An address to push to, by the number of this machine.
    pub fn endpoint(&self, name: &str) -> String {
        format!("http://127.0.0.1:{}/{name}", self.port)
    }

    /// The same, by the name `localhost`.
    pub fn named_endpoint(&self, name: &str) -> String {
        format!("http://localhost:{}/{name}", self.port)
    }

    /// What to answer from now on.
    pub fn answer_with(&self, status: u16) {
        self.inner
            .status
            .store(status, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether to take requests and never answer them.
    pub fn hang(&self, hang: bool) {
        self.inner
            .hang
            .store(hang, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn received(&self) -> Vec<PushReceived> {
        self.inner.received.lock().unwrap().clone()
    }

    /// Waits until `count` requests arrived in all, or the time is up.
    pub async fn wait_for(&self, count: usize, within: std::time::Duration) -> bool {
        let end = tokio::time::Instant::now() + within;
        loop {
            let arrived = self.inner.arrived.notified();
            tokio::pin!(arrived);
            // Registered before the count is read, so that none is missed.
            arrived.as_mut().enable();
            if self.received().len() >= count {
                return true;
            }
            if tokio::time::timeout_at(end, arrived).await.is_err() {
                return self.received().len() >= count;
            }
        }
    }
}
