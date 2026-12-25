//! The first-run setup: a one-time link from the server's log lets the
//! person who installed the server add an identity provider and become its
//! administrator. Once there is an administrator these pages are closed.

use std::collections::HashMap;
use std::net::SocketAddr;

use axum::Form;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lafamilia_i18n::{Lang, fill, texts};
use maud::{Html as Markup, html};
use qrcode::QrCode;
use qrcode::render::svg;
use subtle::ConstantTimeEq;

use crate::AppState;
use crate::auth::{StartError, start_login, too_many_from_source};
use crate::config::{
    ProviderConfig, check_provider_id, checked_issuer, checked_name, checked_scopes,
};
use crate::db::DbError;
use crate::pages::{Problem, lang_of, page, problem, respond};
use crate::secrets;
use crate::source::client_ip;
use crate::store::{self, Person, Purpose, StoredProvider};

const SETUP_KEY: &str = "setup_token_digest";
const TOKEN_PREFIX: &str = "lfs_";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Set while a setup link is meant to work although the server has
/// administrators already: the one `setup-link --force` makes.
const FORCED_KEY: &str = "setup_forced";

/// Called at start. While the server has no administrator it makes a new
/// setup link, which replaces any earlier one, and returns it for the log.
pub async fn prepare(state: &AppState) -> Result<Option<String>, DbError> {
    let public_url = state.config.public_url.clone();
    state
        .db
        .call(move |conn| {
            if store::any_admin(conn)? {
                store::meta_delete(conn, SETUP_KEY)?;
                store::meta_delete(conn, FORCED_KEY)?;
                Ok(None)
            } else {
                Ok(Some(issue_link(conn, &public_url, false)?))
            }
        })
        .await
}

/// Makes a setup link, which replaces any earlier one. With `forced` it
/// works although the server has administrators already, and whoever signs
/// in through it becomes one more: for a family that lost its only
/// administrator's sign-in. Such a link ends with the next start of the
/// server.
pub fn issue_link(
    conn: &rusqlite::Connection,
    public_url: &str,
    forced: bool,
) -> rusqlite::Result<String> {
    let token = secrets::new_token(TOKEN_PREFIX);
    store::meta_set(conn, SETUP_KEY, &hex(&secrets::digest(&token)))?;
    if forced {
        store::meta_set(conn, FORCED_KEY, "1")?;
    } else {
        store::meta_delete(conn, FORCED_KEY)?;
    }
    Ok(format!("{public_url}/setup?token={token}"))
}

/// Whether the setup pages are open: no administrator yet, or a forced link.
fn setup_open(conn: &rusqlite::Connection) -> rusqlite::Result<bool> {
    Ok(!store::any_admin(conn)? || store::meta_get(conn, FORCED_KEY)?.is_some())
}

enum Gate {
    /// The link is the current one; its digest is what a claim is bound to.
    Open(Vec<u8>),
    BadLink,
    Done,
}

async fn gate(state: &AppState, token: Option<&str>) -> Result<Gate, DbError> {
    let presented = token.map(secrets::digest);
    state
        .db
        .call(move |conn| {
            if !setup_open(conn)? {
                return Ok(Gate::Done);
            }
            let stored = store::meta_get(conn, SETUP_KEY)?;
            Ok(match (stored, presented) {
                (Some(stored), Some(presented))
                    if bool::from(stored.as_bytes().ct_eq(hex(&presented).as_bytes())) =>
                {
                    Gate::Open(presented)
                }
                _ => Gate::BadLink,
            })
        })
        .await
}

fn closed(lang: Lang, gate: &Gate) -> Response {
    let t = texts(lang);
    match gate {
        Gate::Done => respond(
            StatusCode::GONE,
            page(lang, t.setup_title, html! { p { (t.setup_already_done) } }),
        ),
        _ => respond(
            StatusCode::FORBIDDEN,
            page(lang, t.setup_title, html! { p { (t.setup_bad_link) } }),
        ),
    }
}

fn internal() -> Response {
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

async fn form_page(state: &AppState, lang: Lang, token: &str, error: Option<String>) -> Response {
    let t = texts(lang);
    let Ok(providers) = state.providers().await else {
        return internal();
    };
    let example = format!("{}/v1/auth/callback/keycloak", state.config.public_url);
    let body = html! {
        p { (t.setup_intro) }
        @if let Some(error) = error {
            p.note { (fill(t.setup_provider_error, &[("reason", &error)])) }
        }
        h2 { (t.setup_provider_heading) }
        p { (t.setup_provider_text) " " code { (example) } }
        @if !providers.is_empty() {
            p { strong { (t.setup_provider_added) } }
            ul {
                @for provider in &providers {
                    li { (provider.name) " (" code { (state.callback_uri(&provider.id)) } ")" }
                }
            }
        }
        form method="post" action="/setup/provider" {
            input type="hidden" name="token" value=(token);
            label { (t.setup_field_id) input name="id" required pattern="[a-z0-9][a-z0-9-]{0,31}" value="keycloak"; }
            label { (t.setup_field_name) input name="name" required maxlength="200" value="Keycloak"; }
            label { (t.setup_field_issuer) input name="issuer" type="url" required placeholder="https://id.example.org/realms/family"; }
            label { (t.setup_field_client_id) input name="client_id" required maxlength="200" value="lafamilia"; }
            label { (t.setup_field_client_secret) input name="client_secret" type="password" autocomplete="off"; }
            button type="submit" { (t.setup_add_provider) }
        }
        @if !providers.is_empty() {
            h2 { (t.setup_claim_heading) }
            p { (t.setup_claim_text) }
            @for provider in &providers {
                p {
                    a.button href=(format!("/setup/claim?provider={}&token={token}", provider.id)) {
                        (fill(t.setup_claim_with, &[("provider", &provider.name)]))
                    }
                }
            }
        }
    };
    respond(StatusCode::OK, page(lang, t.setup_title, body))
}

/// `GET /setup?token=…`
pub async fn show(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let lang = lang_of(&headers);
    let token = query.get("token").map(String::as_str);
    match gate(&state, token).await {
        Ok(Gate::Open(_)) => form_page(&state, lang, token.unwrap_or_default(), None).await,
        Ok(other) => closed(lang, &other),
        Err(_) => internal(),
    }
}

/// `POST /setup/provider`: adds an identity provider after reading its
/// discovery document, so that a mistyped address shows at once.
pub async fn add_provider(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Response {
    let lang = lang_of(&headers);
    let token = form.get("token").cloned().unwrap_or_default();
    match gate(&state, Some(&token)).await {
        Ok(Gate::Open(_)) => {}
        Ok(other) => return closed(lang, &other),
        Err(_) => return internal(),
    }
    let field = |name: &str| {
        form.get(name)
            .map(|v| v.trim().to_owned())
            .unwrap_or_default()
    };
    let provider = (|| {
        let id = field("id");
        check_provider_id(&id)?;
        Ok::<_, crate::config::ConfigError>(ProviderConfig {
            name: checked_name(&field("name"), "name")?,
            issuer: checked_issuer(&field("issuer"), state.config.allow_http)?,
            client_id: checked_name(&field("client_id"), "client id")?,
            client_secret: Some(field("client_secret")).filter(|s| !s.is_empty()),
            scopes: checked_scopes(None)?,
            id,
        })
    })();
    let provider = match provider {
        Ok(provider) => provider,
        Err(error) => return form_page(&state, lang, &token, Some(error.to_string())).await,
    };
    if state
        .config
        .providers
        .iter()
        .any(|known| known.id == provider.id)
    {
        return form_page(
            &state,
            lang,
            &token,
            Some(format!("{} exists already", provider.id)),
        )
        .await;
    }
    if let Err(error) = state.oidc.discover(&provider.issuer).await {
        return form_page(&state, lang, &token, Some(error.to_string())).await;
    }
    let stored = StoredProvider {
        sealed_secret: provider.client_secret.as_deref().map(|secret| {
            state
                .key
                .seal(&crate::provider_context(&provider.id), secret)
        }),
        id: provider.id.clone(),
        name: provider.name,
        issuer: provider.issuer,
        client_id: provider.client_id,
        scopes: provider.scopes,
    };
    let now = state.clock.now();
    match state
        .db
        .call(move |conn| store::insert_provider(conn, &stored, now))
        .await
    {
        Ok(true) => {
            let location = format!("/setup?token={token}");
            match HeaderValue::from_str(&location) {
                Ok(value) => (StatusCode::SEE_OTHER, [(header::LOCATION, value)]).into_response(),
                Err(_) => internal(),
            }
        }
        Ok(false) => {
            form_page(
                &state,
                lang,
                &token,
                Some(format!("{} exists already", provider.id)),
            )
            .await
        }
        Err(_) => internal(),
    }
}

/// `GET /setup/claim?token=…&provider=…`: signs in at the provider; whoever
/// comes back becomes the administrator.
pub async fn claim(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let lang = lang_of(&headers);
    let setup_digest = match gate(&state, query.get("token").map(String::as_str)).await {
        Ok(Gate::Open(digest)) => digest,
        Ok(other) => return closed(lang, &other),
        Err(_) => return internal(),
    };
    let provider = match query.get("provider") {
        Some(id) => state.provider(id).await,
        None => Ok(None),
    };
    let Ok(Some(provider)) = provider else {
        return problem(lang, Problem::Request);
    };
    let source = client_ip(peer.ip(), &headers, &state.config.trusted_proxies);
    match start_login(
        &state,
        &provider,
        Purpose::Claim { setup_digest },
        source,
        None,
    )
    .await
    {
        Ok(response) => response,
        Err(StartError::Provider) => problem(lang, Problem::Provider),
        Err(StartError::Busy) => problem(lang, Problem::Busy),
        Err(StartError::SourceBusy { retry_after }) => too_many_from_source(lang, retry_after),
        Err(StartError::Internal) => internal(),
    }
}

/// The end of a claim: the person who signed in becomes the administrator,
/// if the link they started with is still the current one and nobody was
/// faster.
pub async fn finish_claim(
    state: &AppState,
    lang: Lang,
    setup_digest: Vec<u8>,
    person: Person,
) -> Response {
    let person_id = person.id.clone();
    let claimed = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let current = store::meta_get(&tx, SETUP_KEY)?;
            let open = setup_open(&tx)?
                && current.is_some_and(|stored| {
                    bool::from(stored.as_bytes().ct_eq(hex(&setup_digest).as_bytes()))
                });
            if open {
                tx.execute(
                    "UPDATE people SET instance_admin = 1 WHERE id = ?1",
                    [&person_id],
                )?;
                store::meta_delete(&tx, SETUP_KEY)?;
                store::meta_delete(&tx, FORCED_KEY)?;
                tx.commit()?;
            }
            Ok(open)
        })
        .await;
    match claimed {
        Ok(true) => {
            tracing::info!(person = %person.id, "the server has its administrator");
            let t = texts(lang);
            let body = html! {
                p { (fill(t.setup_done_text, &[("name", &person.name)])) }
                p { (t.setup_done_scan) }
                (connect_code(&state.config.public_url))
                p { code { (state.config.public_url) } }
            };
            respond(StatusCode::OK, page(lang, t.setup_done_title, body))
        }
        Ok(false) => problem(lang, Problem::Expired),
        Err(_) => internal(),
    }
}

/// The address a phone connects with, as a QR code. It is an ordinary web
/// address, so a camera app that scans it lands on a page that says what to
/// do; the La Familia app takes the server from it.
pub fn connect_address(public_url: &str) -> String {
    format!("{public_url}/connect")
}

fn connect_code(public_url: &str) -> Markup {
    match QrCode::new(connect_address(public_url).as_bytes()) {
        Ok(code) => {
            let image = code
                .render::<svg::Color<'_>>()
                .min_dimensions(240, 240)
                .build();
            // The renderer starts with an XML declaration, which has no place
            // inside a page.
            let image = image.find("<svg").map_or("", |at| &image[at..]).to_owned();
            html! { div.qr { (Markup::from_already_escaped(image)) } }
        }
        Err(_) => html! {},
    }
}

/// `GET /connect`: what a camera app shows after scanning the code.
pub async fn connect(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let lang = lang_of(&headers);
    let t = texts(lang);
    let body = html! {
        p { (t.connect_text) }
        p { code { (state.config.public_url) } }
        (connect_code(&state.config.public_url))
    };
    respond(StatusCode::OK, page(lang, t.connect_title, body))
}
