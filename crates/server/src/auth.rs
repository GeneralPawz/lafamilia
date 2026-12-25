//! Sign-in for apps.
//!
//! Towards an app the server is an OAuth 2.0 authorization server for public
//! clients (RFC 6749 with PKCE, RFC 8252): the app opens the system browser
//! at `authorize`, the server sends the browser on to the identity provider,
//! and when it comes back the app gets a one-time code that it trades for an
//! access token and a refresh token. The provider never learns about the
//! app, and the app never sees the provider's tokens.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};

use axum::extract::{ConnectInfo, FromRequestParts, Path, Query, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use lafamilia_api::{AuthServerMetadata, Me, Provider, Providers, TokenResponse, paths, tokens};
use lafamilia_i18n::Lang;
use subtle::ConstantTimeEq;
use url::Url;

use crate::AppState;
use crate::config::ProviderConfig;
use crate::error::{ApiError, oauth_error, with_no_store};
use crate::oidc::{Identity, OidcError};
use crate::pages::{Problem, lang_of, problem};
use crate::secrets;
use crate::source::{client_ip, network_of, source_of};
use crate::store::{
    self, Admission, CodeOutcome, CodeRow, NewTokens, PendingLogin, Person, Purpose, RefreshOutcome,
};

/// The cookie that ties a sign-in to the browser it started in.
fn cookie_name(https: bool) -> &'static str {
    if https { "__Host-lf_login" } else { "lf_login" }
}

fn set_cookie(https: bool, value: &str, max_age: i64) -> HeaderValue {
    let secure = if https { "; Secure" } else { "" };
    let text = format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}",
        cookie_name(https)
    );
    HeaderValue::from_str(&text).expect("a cookie of plain characters")
}

fn read_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(name)?.strip_prefix('='))
}

/// Keeps the language the app asked for while the browser is away at the
/// provider: the pages of one sign-in speak one language.
const LANG_COOKIE: &str = "lf_lang";

fn lang_cookie(https: bool, lang: Lang) -> HeaderValue {
    let secure = if https { "; Secure" } else { "" };
    let text = format!(
        "{LANG_COOKIE}={}; Path=/v1/auth; HttpOnly; SameSite=Lax; Max-Age={}{secure}",
        lang.code(),
        store::PENDING_SECONDS
    );
    HeaderValue::from_str(&text).expect("a cookie of plain characters")
}

/// The language of a sign-in's pages: the app's, else the browser's.
fn sign_in_lang(headers: &HeaderMap) -> Lang {
    read_cookie(headers, LANG_COOKIE)
        .and_then(Lang::from_locales)
        .unwrap_or_else(|| lang_of(headers))
}

fn redirect(status: StatusCode, location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(value) => with_no_store((status, [(header::LOCATION, value)]).into_response()),
        Err(_) => ApiError::internal().into_response(),
    }
}

fn found(location: &str) -> Response {
    redirect(StatusCode::FOUND, location)
}

/// Sends the browser back to the app with an answer in the query.
fn back_to_app(redirect_uri: &str, pairs: &[(&str, &str)]) -> Response {
    back_to_app_with(StatusCode::FOUND, redirect_uri, pairs)
}

fn back_to_app_with(status: StatusCode, redirect_uri: &str, pairs: &[(&str, &str)]) -> Response {
    let Ok(mut url) = Url::parse(redirect_uri) else {
        return ApiError::internal().into_response();
    };
    url.query_pairs_mut().extend_pairs(pairs);
    redirect(status, url.as_str())
}

/// `GET /.well-known/oauth-authorization-server`
pub async fn metadata(State(state): State<AppState>) -> Json<AuthServerMetadata> {
    let base = &state.config.public_url;
    Json(AuthServerMetadata {
        issuer: base.clone(),
        authorization_endpoint: format!("{base}{}", paths::AUTHORIZE),
        token_endpoint: format!("{base}{}", paths::TOKEN),
        revocation_endpoint: format!("{base}{}", paths::REVOKE),
        response_types_supported: vec!["code".to_owned()],
        grant_types_supported: vec!["authorization_code".to_owned(), "refresh_token".to_owned()],
        code_challenge_methods_supported: vec!["S256".to_owned()],
        token_endpoint_auth_methods_supported: vec!["none".to_owned()],
        authorization_response_iss_parameter_supported: true,
    })
}

/// `GET /v1/auth/providers`
pub async fn providers(State(state): State<AppState>) -> Result<Json<Providers>, ApiError> {
    let providers = state
        .providers()
        .await?
        .into_iter()
        .map(|p| Provider {
            id: p.id,
            name: p.name,
        })
        .collect();
    Ok(Json(Providers { providers }))
}

fn is_unreserved(text: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
}

/// `GET /v1/auth/app/authorize`: where an app sends the browser.
pub async fn authorize(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let asked = query.get("ui_locales").and_then(|l| Lang::from_locales(l));
    let lang = asked.unwrap_or_else(|| lang_of(&headers));
    let get = |name: &str| {
        query
            .get(name)
            .map(String::as_str)
            .filter(|v| !v.is_empty())
    };

    // An unknown app, or an address that is not registered for it, is never
    // redirected to: the address is the only thing that identifies an app.
    let Some(client) = get("client_id").and_then(|id| state.config.client(id)) else {
        return problem(lang, Problem::Client);
    };
    let Some(redirect_uri) = get("redirect_uri").filter(|uri| client.accepts_redirect(uri)) else {
        return problem(lang, Problem::Client);
    };
    let Some(app_state) =
        get("state").filter(|s| s.len() <= 512 && s.bytes().all(|b| b.is_ascii_graphic()))
    else {
        return problem(lang, Problem::Request);
    };
    let issuer = state.config.public_url.as_str();
    let refuse = |error: &str, description: &str| {
        back_to_app(
            redirect_uri,
            &[
                ("error", error),
                ("error_description", description),
                ("state", app_state),
                ("iss", issuer),
            ],
        )
    };

    if get("response_type") != Some("code") {
        return refuse("unsupported_response_type", "only the code flow is offered");
    }
    let challenge = match (get("code_challenge"), get("code_challenge_method")) {
        (Some(challenge), Some("S256")) if is_unreserved(challenge, 43, 128) => challenge,
        _ => {
            return refuse(
                "invalid_request",
                "a code_challenge with the method S256 is required",
            );
        }
    };

    let providers = match state.providers().await {
        Ok(providers) => providers,
        Err(_) => return refuse("server_error", "the server could not answer"),
    };
    let provider = match get("provider") {
        Some(id) => providers.into_iter().find(|p| p.id == id),
        None if providers.len() == 1 => providers.into_iter().next(),
        None => None,
    };
    let Some(provider) = provider else {
        return refuse(
            "invalid_request",
            "name one of the providers this server offers",
        );
    };

    let purpose = Purpose::App {
        client_id: client.client_id.clone(),
        redirect_uri: redirect_uri.to_owned(),
        code_challenge: challenge.to_owned(),
        app_state: app_state.to_owned(),
    };
    let source = client_ip(peer.ip(), &headers, &state.config.trusted_proxies);
    match start_login(&state, &provider, purpose, source, asked).await {
        Ok(mut response) => {
            if let Some(lang) = asked {
                let cookie = lang_cookie(state.config.is_https(), lang);
                response.headers_mut().append(header::SET_COOKIE, cookie);
            }
            response
        }
        Err(StartError::Provider) => refuse(
            "temporarily_unavailable",
            "the identity provider cannot be reached",
        ),
        Err(StartError::Busy) => refuse("temporarily_unavailable", "too many sign-ins are waiting"),
        Err(StartError::SourceBusy { retry_after }) => too_many_from_source(lang, retry_after),
        Err(StartError::Internal) => refuse("server_error", "the server could not answer"),
    }
}

pub enum StartError {
    Provider,
    Busy,
    /// This source has started too many sign-ins that are not finished.
    SourceBusy {
        retry_after: i64,
    },
    Internal,
}

/// The answer to a source that has too many sign-ins waiting: a page for
/// the person at the browser, and when to try again.
pub fn too_many_from_source(lang: Lang, retry_after: i64) -> Response {
    let mut response = problem(lang, Problem::SourceBusy);
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(retry_after));
    response
}

/// Remembers a sign-in and sends the browser to the provider.
pub async fn start_login(
    state: &AppState,
    provider: &ProviderConfig,
    purpose: Purpose,
    source: IpAddr,
    lang: Option<Lang>,
) -> Result<Response, StartError> {
    let begun = state
        .oidc
        .begin(provider, &state.callback_uri(&provider.id), lang)
        .await
        .map_err(|error| {
            tracing::warn!(provider = %provider.id, ?error, "a sign-in could not start");
            StartError::Provider
        })?;
    let browser = secrets::new_token("");
    let now = state.clock.now();
    let login = PendingLogin {
        state_digest: secrets::digest(&begun.state),
        provider: provider.id.clone(),
        nonce: begun.nonce,
        pkce_verifier: begun.pkce_verifier,
        browser_digest: secrets::digest(&browser),
        purpose,
        expires_at: now + store::PENDING_SECONDS,
    };
    let source_digest = state.key.source_digest(source_of(source));
    let network_digest = state.key.source_digest(network_of(source));
    let admission = state
        .db
        .call(move |conn| store::insert_pending(conn, &login, &source_digest, &network_digest, now))
        .await
        .map_err(|error| {
            tracing::error!(%error, "a sign-in could not be remembered");
            StartError::Internal
        })?;
    match admission {
        Admission::Stored => {}
        Admission::Busy => return Err(StartError::Busy),
        Admission::SourceBusy { retry_after } => {
            return Err(StartError::SourceBusy { retry_after });
        }
    }
    let mut response = found(&begun.url);
    response.headers_mut().insert(
        header::SET_COOKIE,
        set_cookie(state.config.is_https(), &browser, store::PENDING_SECONDS),
    );
    Ok(response)
}

/// `GET /v1/auth/callback/{provider}`: where the provider sends the browser
/// back to.
pub async fn callback(
    State(state): State<AppState>,
    Path(provider_id): Path<String>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let lang = sign_in_lang(&headers);
    let https = state.config.is_https();
    let finish = |mut response: Response| {
        // The cookie has done its work whatever the outcome.
        response
            .headers_mut()
            .append(header::SET_COOKIE, set_cookie(https, "", 0));
        response
    };

    let Some(state_param) = query.get("state") else {
        return problem(lang, Problem::Request);
    };
    let state_digest = secrets::digest(state_param);
    let now = state.clock.now();
    let pending = match state
        .db
        .call(move |conn| store::take_pending(conn, &state_digest, now))
        .await
    {
        Ok(Some(pending)) => pending,
        Ok(None) => return finish(problem(lang, Problem::Expired)),
        Err(error) => return ApiError::from(error).into_response(),
    };
    if pending.provider != provider_id {
        return finish(problem(lang, Problem::Expired));
    }
    // The browser that comes back must be the one that left: otherwise
    // somebody could finish their own sign-in in another person's browser.
    let same_browser = read_cookie(&headers, cookie_name(https))
        .is_some_and(|cookie| bool::from(secrets::digest(cookie).ct_eq(&pending.browser_digest)));
    if !same_browser {
        return finish(problem(lang, Problem::Browser));
    }

    let outcome = identify(&state, &pending, &query).await;
    let response = match (&pending.purpose, outcome) {
        (
            Purpose::App {
                redirect_uri,
                app_state,
                ..
            },
            Err(problem),
        ) => {
            let (error, description) = match problem {
                Problem::Provider => (
                    "temporarily_unavailable",
                    "the identity provider cannot be reached",
                ),
                Problem::Refused => (
                    "access_denied",
                    "the identity provider did not confirm the sign-in",
                ),
                _ => ("server_error", "the server could not answer"),
            };
            back_to_app(
                redirect_uri,
                &[
                    ("error", error),
                    ("error_description", description),
                    ("state", app_state),
                    ("iss", &state.config.public_url),
                ],
            )
        }
        (
            Purpose::App {
                client_id,
                redirect_uri,
                code_challenge,
                app_state,
            },
            Ok(identity),
        ) => {
            // Any app on the phone can start a sign-in, and the provider may
            // answer it without the person seeing anything. So no code is
            // issued, and nobody is made, until the person has said that
            // this sign-in is theirs. The cookie stays for that answer.
            let token = secrets::new_token("");
            let consent = store::ConsentRow {
                browser_digest: pending.browser_digest.clone(),
                client_id: client_id.clone(),
                redirect_uri: redirect_uri.clone(),
                code_challenge: code_challenge.clone(),
                app_state: app_state.clone(),
                identity: identity.clone(),
                expires_at: now + store::CONSENT_SECONDS,
            };
            let digest = secrets::digest(&token);
            return match state
                .db
                .call(move |conn| store::insert_consent(conn, &digest, &consent, now))
                .await
            {
                Ok(()) => {
                    let mut page = consent_page(&state, lang, &identity, &token, redirect_uri);
                    if let Some(cookie) = read_cookie(&headers, cookie_name(https)) {
                        page.headers_mut().append(
                            header::SET_COOKIE,
                            set_cookie(https, cookie, store::CONSENT_SECONDS),
                        );
                    }
                    page
                }
                Err(error) => finish(ApiError::from(error).into_response()),
            };
        }
        (Purpose::Claim { .. }, Err(found)) => problem(lang, found),
        (Purpose::Claim { setup_digest }, Ok(identity)) => {
            match state
                .db
                .call(move |conn| store::person_for_identity(conn, &identity, now))
                .await
            {
                Ok(person) => {
                    crate::setup::finish_claim(&state, lang, setup_digest.clone(), person).await
                }
                Err(error) => {
                    tracing::error!(%error, "a person could not be stored");
                    problem(lang, Problem::Request)
                }
            }
        }
    };
    finish(response)
}

fn consent_page(
    state: &AppState,
    lang: Lang,
    identity: &Identity,
    token: &str,
    redirect_uri: &str,
) -> Response {
    crate::pages::consent(
        lang,
        &identity.name,
        identity.email.as_deref(),
        &state.config.name,
        token,
        redirect_uri,
    )
}

#[derive(serde::Deserialize)]
pub struct ConsentForm {
    token: Option<String>,
    decision: Option<String>,
}

/// `POST /v1/auth/app/consent`: the answer of the person at the phone to
/// "sign in on this phone?". Only the page this server showed to the browser
/// that began the sign-in can send it.
pub async fn consent(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<ConsentForm>,
) -> Response {
    let lang = sign_in_lang(&headers);
    let https = state.config.is_https();
    let finish = |mut response: Response| {
        response
            .headers_mut()
            .append(header::SET_COOKIE, set_cookie(https, "", 0));
        response
    };

    // A form on another site must not be able to answer for the person.
    if !crate::source::same_origin(&state.config.public_url, &headers) {
        return problem(lang, Problem::Request);
    }
    let (Some(token), Some(decision)) = (form.token.as_deref(), form.decision.as_deref()) else {
        return problem(lang, Problem::Request);
    };
    if !matches!(decision, "approve" | "cancel") {
        return problem(lang, Problem::Request);
    }

    let digest = secrets::digest(token);
    let now = state.clock.now();
    let consent = match state
        .db
        .call(move |conn| store::take_consent(conn, &digest, now))
        .await
    {
        Ok(Some(consent)) => consent,
        Ok(None) => return finish(problem(lang, Problem::Expired)),
        Err(error) => return ApiError::from(error).into_response(),
    };
    let same_browser = read_cookie(&headers, cookie_name(https))
        .is_some_and(|cookie| bool::from(secrets::digest(cookie).ct_eq(&consent.browser_digest)));
    if !same_browser {
        return finish(problem(lang, Problem::Browser));
    }

    let issuer = state.config.public_url.as_str();
    let response = if decision == "cancel" {
        back_to_app_with(
            StatusCode::SEE_OTHER,
            &consent.redirect_uri,
            &[
                ("error", "access_denied"),
                (
                    "error_description",
                    "the person did not approve the sign-in",
                ),
                ("state", &consent.app_state),
                ("iss", issuer),
            ],
        )
    } else {
        let identity = consent.identity.clone();
        let person = match state
            .db
            .call(move |conn| store::person_for_identity(conn, &identity, now))
            .await
        {
            Ok(person) => person,
            Err(error) => {
                tracing::error!(%error, "a person could not be stored");
                return finish(problem(lang, Problem::Request));
            }
        };
        let code = secrets::new_token(tokens::CODE);
        let digest = secrets::digest(&code);
        let row = CodeRow {
            client_id: consent.client_id.clone(),
            redirect_uri: consent.redirect_uri.clone(),
            code_challenge: consent.code_challenge.clone(),
            person_id: person.id,
            expires_at: now + store::CODE_SECONDS,
        };
        match state
            .db
            .call(move |conn| store::insert_code(conn, &digest, &row, now))
            .await
        {
            Ok(()) => back_to_app_with(
                StatusCode::SEE_OTHER,
                &consent.redirect_uri,
                &[
                    ("code", &code),
                    ("state", &consent.app_state),
                    ("iss", issuer),
                ],
            ),
            Err(error) => ApiError::from(error).into_response(),
        }
    };
    finish(response)
}

/// Finds out who came back from the provider.
async fn identify(
    state: &AppState,
    pending: &PendingLogin,
    query: &HashMap<String, String>,
) -> Result<Identity, Problem> {
    if let Some(error) = query.get("error") {
        // What a visitor wrote is logged escaped (`?`): a line break in it
        // would make a line of the log that the server never wrote.
        tracing::info!(provider = %pending.provider, error = ?error.chars().take(64).collect::<String>(),
            "the provider refused a sign-in");
        return Err(Problem::Refused);
    }
    let code = query
        .get("code")
        .filter(|code| !code.is_empty())
        .ok_or(Problem::Refused)?;
    let provider = state
        .provider(&pending.provider)
        .await
        .map_err(|_| Problem::Request)?
        .ok_or(Problem::Expired)?;
    let identity = state
        .oidc
        .finish(
            &provider,
            &state.callback_uri(&provider.id),
            code.clone(),
            pending.nonce.clone(),
            pending.pkce_verifier.clone(),
        )
        .await
        .map_err(|error| {
            tracing::warn!(provider = %provider.id, ?error, "a sign-in did not finish");
            match error {
                OidcError::Unavailable(_) => Problem::Provider,
                OidcError::Rejected(_) => Problem::Refused,
            }
        })?;
    // The token must come from the issuer the administrator entered, not
    // merely from one the provider vouches for.
    if identity.issuer != provider.issuer {
        tracing::warn!(provider = %provider.id, "the ID token names another issuer");
        return Err(Problem::Refused);
    }
    Ok(identity)
}

fn invalid_grant() -> Response {
    // One answer whatever the cause, so that the answer tells an attacker
    // nothing. The cause goes to the log.
    oauth_error(
        StatusCode::BAD_REQUEST,
        "invalid_grant",
        "the code or token is not valid",
    )
}

fn token_answer(access: String, refresh: String, expires_in: i64) -> Response {
    with_no_store(
        Json(TokenResponse {
            access_token: access,
            token_type: "Bearer".to_owned(),
            expires_in: expires_in.max(0) as u64,
            refresh_token: refresh,
        })
        .into_response(),
    )
}

/// `POST /v1/auth/app/token`
pub async fn token(
    State(state): State<AppState>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let get = |name: &str| form.get(name).map(String::as_str).filter(|v| !v.is_empty());
    let Some(client_id) = get("client_id") else {
        return oauth_error(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "client_id is missing",
        );
    };
    if state.config.client(client_id).is_none() {
        return oauth_error(
            StatusCode::UNAUTHORIZED,
            "invalid_client",
            "this app is not known here",
        );
    }
    let client_id = client_id.to_owned();
    let now = state.clock.now();
    let sessions = state.config.sessions;
    let access = secrets::new_token(tokens::ACCESS);
    let refresh = secrets::new_token(tokens::REFRESH);
    let new_tokens = NewTokens {
        refresh_digest: secrets::digest(&refresh),
        access_digest: secrets::digest(&access),
    };

    match get("grant_type") {
        Some("authorization_code") => {
            let (Some(code), Some(redirect_uri), Some(verifier)) =
                (get("code"), get("redirect_uri"), get("code_verifier"))
            else {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "code, redirect_uri and code_verifier are needed",
                );
            };
            let code_digest = secrets::digest(code);
            let digest = code_digest.clone();
            let row = match state
                .db
                .call(move |conn| store::spend_code(conn, &digest))
                .await
            {
                Ok(CodeOutcome::Fresh(row)) => row,
                Ok(CodeOutcome::Replayed) => {
                    tracing::warn!(client = %client_id, "a code was presented twice; its grant is ended");
                    return invalid_grant();
                }
                Ok(CodeOutcome::Unknown) => return invalid_grant(),
                Err(error) => return ApiError::from(error).into_response(),
            };
            let verifier_fits = is_unreserved(verifier, 43, 128)
                && bool::from(
                    secrets::pkce_challenge(verifier)
                        .as_bytes()
                        .ct_eq(row.code_challenge.as_bytes()),
                );
            if now > row.expires_at
                || row.client_id != client_id
                || row.redirect_uri != redirect_uri
                || !verifier_fits
            {
                tracing::info!(client = %client_id, "a code was refused");
                return invalid_grant();
            }
            match state
                .db
                .call(move |conn| {
                    store::create_grant(conn, &code_digest, &row, &new_tokens, now, &sessions)
                })
                .await
            {
                Ok(Some(expires_in)) => token_answer(access, refresh, expires_in),
                // The code was presented a second time in the meantime.
                Ok(None) => invalid_grant(),
                Err(error) => ApiError::from(error).into_response(),
            }
        }
        Some("refresh_token") => {
            let Some(presented) = get("refresh_token") else {
                return oauth_error(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "refresh_token is missing",
                );
            };
            let presented = secrets::digest(presented);
            let client = client_id.clone();
            let outcome = state
                .db
                .call(move |conn| {
                    store::rotate_refresh(conn, &presented, &client, &new_tokens, now, &sessions)
                })
                .await;
            match outcome {
                Ok(RefreshOutcome::Rotated { expires_in }) => {
                    token_answer(access, refresh, expires_in)
                }
                Ok(other) => {
                    if other == RefreshOutcome::Reused {
                        tracing::warn!(client = %client_id, "a replaced refresh token was presented; its grant is ended");
                    }
                    invalid_grant()
                }
                Err(error) => ApiError::from(error).into_response(),
            }
        }
        _ => oauth_error(
            StatusCode::BAD_REQUEST,
            "unsupported_grant_type",
            "authorization_code and refresh_token are offered",
        ),
    }
}

/// `POST /v1/auth/app/revoke` (RFC 7009): ends the grant a token belongs to.
/// The answer is the same whether or not there was one.
pub async fn revoke(
    State(state): State<AppState>,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    if let (Some(token), Some(client_id)) = (form.get("token"), form.get("client_id")) {
        let digest = secrets::digest(token);
        let client_id = client_id.clone();
        if let Err(error) = state
            .db
            .call(move |conn| store::revoke_by_token(conn, &digest, &client_id))
            .await
        {
            return ApiError::from(error).into_response();
        }
    }
    with_no_store(StatusCode::OK.into_response())
}

/// The person a request's access token speaks for.
pub struct Caller {
    pub person: Person,
    pub grant_id: String,
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                value
                    .strip_prefix("Bearer ")
                    .or_else(|| value.strip_prefix("bearer "))
            })
            .ok_or_else(ApiError::unauthenticated)?;
        if !token.starts_with(tokens::ACCESS) {
            return Err(ApiError::invalid_token());
        }
        let digest = secrets::digest(token);
        let now = state.clock.now();
        let sessions = state.config.sessions;
        let found = state
            .db
            .call(move |conn| store::caller(conn, &digest, now, &sessions))
            .await?;
        let (person, grant_id) = found.ok_or_else(ApiError::invalid_token)?;
        Ok(Self { person, grant_id })
    }
}

/// `GET /v1/me`
pub async fn me(caller: Caller) -> Json<Me> {
    let person = caller.person;
    Json(Me {
        person_id: person.id,
        name: person.name,
        email: person.email,
        instance_admin: person.instance_admin,
    })
}
