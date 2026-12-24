//! The few pages the server shows in a browser.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lafamilia_i18n::{Lang, Texts, texts};
use maud::{DOCTYPE, Html as Markup, html};

const STYLE: &str = "
:root { color-scheme: light dark; }
body { font: 17px/1.5 system-ui, sans-serif; margin: 0; padding: 1.5rem; }
main { max-width: 34rem; margin: 0 auto; }
h1 { font-size: 1.6rem; line-height: 1.2; }
h2 { font-size: 1.15rem; margin-top: 2rem; }
label { display: block; margin-top: 0.9rem; font-weight: 600; }
input { font: inherit; width: 100%; box-sizing: border-box; padding: 0.5rem; margin-top: 0.25rem; }
button, a.button { font: inherit; display: inline-block; margin-top: 1.2rem; padding: 0.6rem 1.1rem;
  border: 0; border-radius: 0.5rem; background: #1f5fbf; color: #fff; text-decoration: none; cursor: pointer; }
code { word-break: break-all; }
.note { padding: 0.8rem 1rem; border-radius: 0.5rem; background: #f3d9d9; color: #5a1010; }
.qr { background: #fff; padding: 1rem; display: inline-block; border-radius: 0.5rem; }
ul { padding-left: 1.2rem; }
";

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
            body { main { h1 { (title) } (body) } }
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
