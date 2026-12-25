//! The few pages the server shows in a browser.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lafamilia_i18n::{Lang, Texts, fill, texts};
use maud::{DOCTYPE, Html as Markup, html};

/// The pages look like the app: its neutral tones (design/tokens.toml), its
/// shapes and its mark. Nothing is loaded from anywhere, and nothing runs.
const STYLE: &str = "
:root { color-scheme: light dark; --wash: #f6f7fa; --surface: #fff; --raised: #eaedf2; --line: #d7d9de;
  --ink: #191c22; --soft: #595c64; --accent: #252f45; --on: #fdfdff; --alarm: #ffd9d3; --alarm-ink: #96281b;
  --heart: #a0395d; --tag: #cbedd1; --tag-ink: #01451c; }
@media (prefers-color-scheme: dark) { :root { --wash: #0e0f12; --surface: #181a1e; --raised: #24272c;
  --line: #37393f; --ink: #ebedf0; --soft: #a9acb2; --accent: #cdd7ea; --on: #121722; --alarm: #54211a;
  --alarm-ink: #ffb4a6; --heart: #ffa1bd; --tag: #1a4526; --tag-ink: #ceefd3; } }
* { box-sizing: border-box; }
body { font: 17px/1.5 Figtree, system-ui, -apple-system, 'Segoe UI', sans-serif; margin: 0;
  background: var(--wash); color: var(--ink); -webkit-text-size-adjust: 100%; }
main { max-width: 33rem; margin: 0 auto; padding: 2.2rem 1.35rem 3.5rem; }
.mark { width: 4.6rem; height: 4.6rem; display: block; margin: 0 0 1.4rem -0.2rem; }
.house { fill: var(--ink); }
h1 { font-size: 2rem; line-height: 1.12; letter-spacing: -0.02em; font-weight: 750; margin: 0 0 0.8rem; text-wrap: balance; }
h2 { font-size: 1.2rem; line-height: 1.3; margin: 2.2rem 0 0.4rem; }
p { margin: 0.7rem 0; text-wrap: pretty; }
a { color: inherit; }
label { display: block; margin-top: 1rem; font-weight: 600; font-size: 0.95rem; }
input { font: inherit; width: 100%; padding: 0.8rem 1rem; margin-top: 0.35rem; color: inherit;
  background: var(--raised); border: 2px solid transparent; border-radius: 1rem; }
input:focus-visible { outline: 0; border-color: var(--accent); }
button, a.button { font: inherit; font-weight: 650; display: inline-block; margin-top: 1.2rem; padding: 0.85rem 1.4rem;
  border: 0; border-radius: 1.1rem; background: var(--accent); color: var(--on); text-decoration: none; cursor: pointer; }
button:focus-visible, a:focus-visible { outline: 3px solid var(--soft); outline-offset: 2px; }
.actions button { width: 100%; margin-top: 0.7rem; padding: 1rem 1.4rem; }
.actions { margin-top: 1.8rem; }
button.quiet { background: var(--raised); color: var(--ink); }
.who { font-size: 1.15rem; background: var(--surface); border-radius: 1.4rem; padding: 1.1rem 1.3rem; }
code { word-break: break-all; }
.note { padding: 0.9rem 1.1rem; border-radius: 1rem; background: var(--alarm); color: var(--alarm-ink); }
.qr { background: #fff; padding: 1rem; display: inline-block; border-radius: 1.4rem; }
ul { padding-left: 1.2rem; }
.intro { color: var(--soft); }
ul.cards { list-style: none; padding: 0; margin: 1.6rem 0 0; display: grid; gap: 0.7rem; }
.card { background: var(--surface); border-radius: 1.4rem; padding: 1.15rem 1.3rem 1.25rem; }
.card.taken { background: transparent; box-shadow: inset 0 0 0 1.5px var(--line); color: var(--soft); }
.card h2 { margin: 0; font-size: 1.2rem; }
.card p { margin: 0.3rem 0; }
.card .note { white-space: pre-line; overflow-wrap: anywhere; padding: 0; background: none; color: var(--soft); }
.card .stars { color: var(--heart); letter-spacing: 0.08em; }
.card .price { font-weight: 650; }
.card .hint { font-size: 0.88rem; color: var(--soft); }
.card button { width: 100%; margin-top: 0.7rem; }
.tag { display: inline-block; padding: 0.2rem 0.8rem; border-radius: 999px; background: var(--tag); color: var(--tag-ink);
  font-size: 0.92rem; font-weight: 600; }
";

/// A house within the ring of the modules' colours, as in the app.
const MARK: &str = r##"<svg class="mark" viewBox="0 0 100 100" aria-hidden="true"><g fill="none" stroke-width="8" stroke-linecap="round"><path d="M56.6 8.5A42 42 0 0 1 74.7 16.0" stroke="#1C8742"/><path d="M84.0 25.3A42 42 0 0 1 91.5 43.4" stroke="#2171CC"/><path d="M91.5 56.6A42 42 0 0 1 84.0 74.7" stroke="#B66C02"/><path d="M74.7 84.0A42 42 0 0 1 56.6 91.5" stroke="#CF432C"/><path d="M43.4 91.5A42 42 0 0 1 25.3 84.0" stroke="#6358BA"/><path d="M16.0 74.7A42 42 0 0 1 8.5 56.6" stroke="#07858A"/><path d="M8.5 43.4A42 42 0 0 1 16.0 25.3" stroke="#C63B6F"/><path d="M25.3 16.0A42 42 0 0 1 43.4 8.5" stroke="#8E3B94"/></g><path class="house" d="M45 71V57h10v14h13V52h8L50 28 24 52h8v19z"/></svg>"##;

/// The language a browser asked for.
pub fn lang_of(headers: &axum::http::HeaderMap) -> Lang {
    headers
        .get(header::ACCEPT_LANGUAGE)
        .and_then(|value| value.to_str().ok())
        .map_or(Lang::En, Lang::from_accept_language)
}

pub fn page(lang: Lang, title: &str, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang=(lang.code()) {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="robots" content="noindex";
                title { (title) " · La Familia" }
                style { (Markup::from_already_escaped_const(STYLE)) }
            }
            body { main {
                (Markup::from_already_escaped_const(MARK))
                h1 { (title) }
                (body)
            } }
        }
    }
}

/// A page as a response that no cache keeps and that sends no referrer on,
/// since setup pages carry their token in the address.
pub fn respond(status: StatusCode, markup: Markup) -> Response {
    let mut response = (status, axum::response::Html(markup.into_string())).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(
            "default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action 'self'; \
             frame-ancestors 'none'; base-uri 'none'",
        ),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

/// What went wrong with a sign-in, told to the person at the browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Expired,
    Browser,
    Client,
    Provider,
    Refused,
    Request,
    Busy,
    /// One source has started too many sign-ins.
    SourceBusy,
}

impl Problem {
    fn text(self, t: &Texts) -> &'static str {
        match self {
            Problem::Expired => t.problem_expired,
            Problem::Browser => t.problem_browser,
            Problem::Client => t.problem_client,
            Problem::Provider => t.problem_provider,
            Problem::Refused => t.problem_refused,
            Problem::Request => t.problem_request,
            Problem::Busy => t.problem_busy,
            Problem::SourceBusy => t.problem_source_busy,
        }
    }

    fn status(self) -> StatusCode {
        match self {
            Problem::Provider => StatusCode::BAD_GATEWAY,
            Problem::Busy => StatusCode::SERVICE_UNAVAILABLE,
            Problem::SourceBusy => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::BAD_REQUEST,
        }
    }
}

pub fn problem(lang: Lang, problem: Problem) -> Response {
    let t = texts(lang);
    respond(
        problem.status(),
        page(lang, t.problem_title, html! { p { (problem.text(t)) } }),
    )
}

/// The page that asks whether the person at this phone started the sign-in
/// that is about to hand a code to an app (RFC 8252, section 8.6). Nothing is
/// remembered about the answer: it is asked every time.
///
/// Chrome applies `form-action` to the redirect that follows the post too, so
/// the scheme of the app's redirect address is allowed there, and only that.
pub fn consent(
    lang: Lang,
    name: &str,
    email: Option<&str>,
    server: &str,
    token: &str,
    redirect_uri: &str,
) -> Response {
    let t = texts(lang);
    let who = match email {
        Some(email) => fill(
            t.consent_who_email,
            &[("name", name), ("email", email), ("server", server)],
        ),
        None => fill(t.consent_who, &[("name", name), ("server", server)]),
    };
    let body = html! {
        p.who { (who) }
        p { (t.consent_warning) }
        form.actions method="post" action=(lafamilia_api::paths::CONSENT) {
            input type="hidden" name="token" value=(token);
            button type="submit" name="decision" value="approve" { (t.consent_approve) }
            button.quiet type="submit" name="decision" value="cancel" { (t.consent_cancel) }
        }
    };
    let mut response = respond(StatusCode::OK, page(lang, t.consent_title, body));
    let scheme = url::Url::parse(redirect_uri)
        .ok()
        .map(|url| url.scheme().to_owned())
        .filter(|scheme| !matches!(scheme.as_str(), "http" | "https"));
    let form_action =
        scheme.map_or_else(|| "'self'".to_owned(), |scheme| format!("'self' {scheme}:"));
    let policy = format!(
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; form-action {form_action}; \
         frame-ancestors 'none'; base-uri 'none'"
    );
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(&policy) {
        headers.insert(header::CONTENT_SECURITY_POLICY, value);
    }
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    // Not "no-referrer" as the other pages: a browser then sends `Origin:
    // null` with the form's post, and the server rightly refuses that as it
    // would a form of another site. Nothing leaves the server's own address.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}
