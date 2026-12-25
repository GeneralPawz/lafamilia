//! Shared wishlists and who gives what.
//!
//! The lists are records of a space, like everything the phones sync. What a
//! record cannot be is a promise to give a gift: the list's owner syncs the
//! whole space, so a promise in a record would be a spoiled surprise on the
//! owner's own phone. Promises live in two tables here, and the routes that
//! read them refuse the list's owner (`docs/adr/0006-wish-reservations.md`).
//!
//! A share is a link, `/w/lfw_<token>`, to a page that shows one wishlist to
//! people with no account. Like a calendar feed it holds a random token and
//! the database keeps only its digest. It works for as long as the list
//! exists and its creator is still a member who may share. Every link that
//! does not work gets the same page. The page shows one list and one
//! name, the owner's: no other list, no member. A visitor who promises a
//! wish gives a name and gets a cookie that lets them take the promise back;
//! the page says a wish is taken, never by whom. No token is ever logged.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::SocketAddr;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use lafamilia_api::{
    EMERGENCY_CARD, MAX_GIVER_CHARS, MAX_SHARES_PER_LIST, Reservation, Reservations, Reserve,
    WishShare, WishShares, tokens, wish_paths,
};
use lafamilia_i18n::{Lang, Texts, fill, texts};
use lafamilia_sync::{Change, Op, Record};
use maud::{Html as Markup, html};
use rusqlite::{Connection, OptionalExtension, params};
use serde::Deserialize;
use serde_json::Value;
use url::Url;

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::family::{forbidden, not_found};
use crate::feeds::{Standing, may_share, standing};
use crate::pages::{lang_of, page, respond};
use crate::secrets;
use crate::source::{client_ip, same_origin, source_of};

/// Promises that one source may try from the page in an hour.
const MOST_PER_HOUR: i64 = 30;
const WINDOW_SECONDS: i64 = 3600;
/// How long a browser remembers that it may take a promise back.
const COOKIE_SECONDS: u32 = 90 * 24 * 3600;
const COOKIE: &str = "lafamilia_gift";

// --- the list, read from the records -----------------------------------------

struct Wish {
    id: String,
    name: String,
    note: String,
    link: String,
    price: Option<f64>,
    stars: u8,
    order: f64,
}

struct Wishlist {
    name: String,
    owner: Option<String>,
    /// The wishes still open, in the list's order.
    wishes: Vec<Wish>,
}

fn text_of(record: &Record, field: &str) -> String {
    record
        .get(field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number_of(record: &Record, field: &str) -> Option<f64> {
    record
        .get(field)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
}

/// The wishlist `list` of a space, if it is one that still exists, with
/// its open wishes. Only the lists' and entries' own operations are read.
fn load_wishlist(conn: &Connection, space: &str, list: &str) -> rusqlite::Result<Option<Wishlist>> {
    // The history of such a record is not kept, and `owners_ever` needs it.
    if list.starts_with(EMERGENCY_CARD) {
        return Ok(None);
    }
    let mut records: BTreeMap<String, Record> = BTreeMap::new();
    let mut statement = conn.prepare(
        "SELECT body FROM changes
         WHERE space_id = ?1 AND record IN (
             SELECT record FROM changes
             WHERE space_id = ?1 AND json_extract(body, '$.field') = 'kind'
               AND json_extract(body, '$.value') IN ('list', 'entry'))
         ORDER BY seq",
    )?;
    for body in statement.query_map([space], |row| row.get::<_, String>(0))? {
        if let Ok(op) = serde_json::from_str::<Op>(&body?) {
            records
                .entry(op.record)
                .or_default()
                .apply(op.stamp, &op.change);
        }
    }
    let Some(record) = records.get(list) else {
        return Ok(None);
    };
    if text_of(record, "kind") != "list" || text_of(record, "type") != "wishes" {
        return Ok(None);
    }
    let mut wishes: Vec<Wish> = records
        .iter()
        .filter(|(_, r)| text_of(r, "kind") == "entry" && text_of(r, "list") == list)
        .filter(|(_, r)| number_of(r, "done_at").is_none())
        .map(|(id, r)| Wish {
            id: id.clone(),
            name: text_of(r, "name"),
            note: text_of(r, "note"),
            link: text_of(r, "link"),
            price: number_of(r, "price"),
            stars: number_of(r, "stars").map_or(0, |s| s.clamp(0.0, 3.0) as u8),
            order: number_of(r, "order").unwrap_or(0.0),
        })
        .collect();
    wishes.sort_by(|a, b| a.order.total_cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    let owner = text_of(record, "owner");
    Ok(Some(Wishlist {
        name: text_of(record, "name"),
        owner: (!owner.is_empty()).then_some(owner),
        wishes,
    }))
}

/// Everybody whom any stored operation of the list has named as its owner.
/// The merged value is not enough: the owner can write the field away, read
/// the promises while it is empty, and write it back. Whoever was named once
/// stays the owner for this purpose.
fn owners_ever(conn: &Connection, space: &str, list: &str) -> rusqlite::Result<HashSet<String>> {
    let mut owners = HashSet::new();
    let mut statement =
        conn.prepare("SELECT body FROM changes WHERE space_id = ?1 AND record = ?2")?;
    for body in statement.query_map(params![space, list], |row| row.get::<_, String>(0))? {
        if let Ok(Op {
            change: Change::Set { field, value },
            ..
        }) = serde_json::from_str::<Op>(&body?)
            && field == "owner"
            && let Some(owner) = value.as_str().filter(|owner| !owner.is_empty())
        {
            owners.insert(owner.to_owned());
        }
    }
    Ok(owners)
}

/// A promise for a wish that is ticked off or deleted is dropped.
fn drop_stale(
    conn: &Connection,
    space: &str,
    list: &str,
    wishlist: &Wishlist,
) -> rusqlite::Result<()> {
    let open: HashSet<&str> = wishlist.wishes.iter().map(|w| w.id.as_str()).collect();
    let held: Vec<String> = conn
        .prepare("SELECT entry_id FROM wish_reservations WHERE space_id = ?1 AND list_id = ?2")?
        .query_map(params![space, list], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for entry in held.iter().filter(|entry| !open.contains(entry.as_str())) {
        conn.execute(
            "DELETE FROM wish_reservations WHERE space_id = ?1 AND entry_id = ?2",
            params![space, entry],
        )?;
    }
    Ok(())
}

// --- for people who are signed in ----------------------------------------------

/// A member who may see a wishlist of a space, or why not. Unknown space,
/// somebody else's space and unknown list are one answer.
fn member_of(
    conn: &Connection,
    space: &str,
    list: &str,
    person: &str,
) -> rusqlite::Result<Result<(Standing, Wishlist), ApiError>> {
    let Some(standing) = standing(conn, space, person)? else {
        return Ok(Err(not_found("wishlist")));
    };
    Ok(match load_wishlist(conn, space, list)? {
        Some(wishlist) => Ok((standing, wishlist)),
        None => Err(not_found("wishlist")),
    })
}

fn row_to_share(row: &rusqlite::Row<'_>) -> rusqlite::Result<WishShare> {
    Ok(WishShare {
        id: row.get(0)?,
        url: None,
        created_ms: row.get::<_, i64>(1)?.saturating_mul(1000),
        last_read_ms: row
            .get::<_, Option<i64>>(2)?
            .map(|seconds| seconds.saturating_mul(1000)),
    })
}

/// `GET /v1/spaces/{space}/wishlists/{list}/shares`: the person's shares of
/// the list, and all of them for a household's admin. Without their links.
pub async fn shares(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, list)): Path<(String, String)>,
) -> Result<Json<WishShares>, ApiError> {
    let person = caller.person.id;
    let found = state
        .db
        .call(move |conn| {
            let (standing, _) = match member_of(conn, &space, &list, &person)? {
                Ok(found) => found,
                Err(error) => return Ok(Err(error)),
            };
            let all = standing.role == lafamilia_api::Role::Admin;
            let shares = conn
                .prepare(
                    "SELECT id, created_at, last_read FROM wish_shares
                     WHERE space_id = ?1 AND list_id = ?2 AND (?4 OR person_id = ?3)
                     ORDER BY created_at, rowid",
                )?
                .query_map(params![space, list, person, all], row_to_share)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Ok(shares))
        })
        .await??;
    Ok(Json(WishShares { shares: found }))
}

/// `POST /v1/spaces/{space}/wishlists/{list}/shares`: makes a share. The
/// answer holds the link, and this is the only time anybody sees it.
pub async fn share(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, list)): Path<(String, String)>,
) -> Result<(StatusCode, Json<WishShare>), ApiError> {
    let token = secrets::new_token(tokens::WISH);
    let digest = secrets::digest(&token);
    let now = state.clock.now();
    let person = caller.person.id;
    let id = secrets::new_id();
    {
        let id = id.clone();
        state
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let (standing, _) = match member_of(&tx, &space, &list, &person)? {
                    Ok(found) => found,
                    Err(error) => return Ok(Err(error)),
                };
                if !may_share(standing.role) {
                    return Ok(Err(forbidden("guests and children do not make links")));
                }
                let have: i64 = tx.query_row(
                    "SELECT count(*) FROM wish_shares WHERE space_id = ?1 AND list_id = ?2",
                    [&space, &list],
                    |row| row.get(0),
                )?;
                if have >= MAX_SHARES_PER_LIST as i64 {
                    return Ok(Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "too_many_shares",
                        format!("a wishlist has at most {MAX_SHARES_PER_LIST} shares"),
                    )));
                }
                tx.execute(
                    "INSERT INTO wish_shares (id, space_id, list_id, person_id, digest, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, space, list, person, digest, now],
                )?;
                tx.commit()?;
                Ok(Ok(()))
            })
            .await??;
    }
    let url = format!("{}{}/{token}", state.config.public_url, wish_paths::PAGE);
    Ok((
        StatusCode::CREATED,
        Json(WishShare {
            id,
            url: Some(url),
            created_ms: now.saturating_mul(1000),
            last_read_ms: None,
        }),
    ))
}

/// `DELETE /v1/spaces/{space}/wishlists/{list}/shares/{id}`: the link stops
/// working. A person ends their own shares, a household's admin any of them.
pub async fn unshare(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, list, id)): Path<(String, String, String)>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    state
        .db
        .call(move |conn| {
            let Some(standing) = standing(conn, &space, &person)? else {
                return Ok(Err(not_found("share")));
            };
            let all = standing.role == lafamilia_api::Role::Admin;
            let gone = conn.execute(
                "DELETE FROM wish_shares
                 WHERE id = ?1 AND space_id = ?2 AND list_id = ?3 AND (?5 OR person_id = ?4)",
                params![id, space, list, person, all],
            )?;
            Ok(if gone == 1 {
                Ok(())
            } else {
                Err(not_found("share"))
            })
        })
        .await??;
    Ok(StatusCode::NO_CONTENT)
}

fn not_for_the_owner() -> ApiError {
    forbidden("the owner of a wishlist does not see who gives what")
}

/// `GET /v1/spaces/{space}/wishlists/{list}/reservations`: who has promised
/// which wish. Refused for the list's owner.
pub async fn reservations(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, list)): Path<(String, String)>,
) -> Result<Json<Reservations>, ApiError> {
    let person = caller.person.id;
    let found = state
        .db
        .call(move |conn| {
            let (_, wishlist) = match member_of(conn, &space, &list, &person)? {
                Ok(found) => found,
                Err(error) => return Ok(Err(error)),
            };
            if owners_ever(conn, &space, &list)?.contains(&person) {
                return Ok(Err(not_for_the_owner()));
            }
            drop_stale(conn, &space, &list, &wishlist)?;
            let held = conn
                .prepare(
                    "SELECT entry_id, name FROM wish_reservations
                     WHERE space_id = ?1 AND list_id = ?2 ORDER BY created_at, entry_id",
                )?
                .query_map(params![space, list], |row| {
                    Ok(Reservation {
                        entry: row.get(0)?,
                        name: row.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Ok(held))
        })
        .await??;
    Ok(Json(Reservations {
        reservations: found,
    }))
}

/// `POST /v1/spaces/{space}/wishlists/{list}/reservations`: a member
/// promises a wish or takes their promise back. Refused for the list's
/// owner.
pub async fn reserve_as_member(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, list)): Path<(String, String)>,
    Json(request): Json<Reserve>,
) -> Result<StatusCode, ApiError> {
    let name: String = caller.person.name.chars().take(MAX_GIVER_CHARS).collect();
    let person = caller.person.id;
    let now = state.clock.now();
    state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let (_, wishlist) = match member_of(&tx, &space, &list, &person)? {
                Ok(found) => found,
                Err(error) => return Ok(Err(error)),
            };
            if owners_ever(&tx, &space, &list)?.contains(&person) {
                return Ok(Err(not_for_the_owner()));
            }
            drop_stale(&tx, &space, &list, &wishlist)?;
            if !wishlist.wishes.iter().any(|w| w.id == request.entry) {
                return Ok(Err(not_found("wish")));
            }
            let held: Option<Option<String>> = tx
                .query_row(
                    "SELECT person_id FROM wish_reservations WHERE space_id = ?1 AND entry_id = ?2",
                    params![space, request.entry],
                    |row| row.get(0),
                )
                .optional()?;
            let outcome = match (request.on, held) {
                (true, None) => {
                    tx.execute(
                        "INSERT INTO wish_reservations
                             (space_id, list_id, entry_id, name, person_id, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![space, list, request.entry, name, person, now],
                    )?;
                    Ok(())
                }
                (true, Some(by)) if by.as_deref() == Some(person.as_str()) => Ok(()),
                (true, Some(_)) => Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "taken",
                    "somebody else has promised this wish",
                )),
                (false, None) => Ok(()),
                // A promise made on the page has no member behind it: any
                // member but the owner may release it, since nobody else can
                // when its giver has lost the browser.
                (false, Some(by)) if by.is_none() || by.as_deref() == Some(person.as_str()) => {
                    tx.execute(
                        "DELETE FROM wish_reservations WHERE space_id = ?1 AND entry_id = ?2",
                        params![space, request.entry],
                    )?;
                    Ok(())
                }
                (false, Some(_)) => Err(forbidden("only who promised a wish takes it back")),
            };
            tx.commit()?;
            Ok(outcome)
        })
        .await??;
    Ok(StatusCode::NO_CONTENT)
}

// --- the page --------------------------------------------------------------------

/// What a share link opens: the list, the owner's name, and which wishes
/// are taken.
struct Opened {
    space: String,
    list: String,
    owner_name: Option<String>,
    wishlist: Wishlist,
    /// Wish id -> digest of the cookie of whoever promised it.
    taken: HashMap<String, Option<Vec<u8>>>,
}

/// The share behind a token, if it still works, with its list.
fn open_share(
    conn: &Connection,
    digest: &[u8],
    now: i64,
    touch: bool,
) -> rusqlite::Result<Option<Opened>> {
    let found: Option<(String, String, String, String)> = conn
        .query_row(
            "SELECT id, space_id, list_id, person_id FROM wish_shares WHERE digest = ?1",
            [digest],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?;
    let Some((share, space, list, creator)) = found else {
        return Ok(None);
    };
    if !standing(conn, &space, &creator)?.is_some_and(|s| may_share(s.role)) {
        return Ok(None);
    }
    let Some(wishlist) = load_wishlist(conn, &space, &list)? else {
        return Ok(None);
    };
    drop_stale(conn, &space, &list, &wishlist)?;
    if touch {
        conn.execute(
            "UPDATE wish_shares SET last_read = ?2 WHERE id = ?1",
            params![share, now],
        )?;
    }
    let owner_name = match &wishlist.owner {
        Some(owner) => conn
            .query_row("SELECT name FROM people WHERE id = ?1", [owner], |row| {
                row.get(0)
            })
            .optional()?,
        None => None,
    };
    let taken = conn
        .prepare("SELECT entry_id, cookie_digest FROM wish_reservations WHERE space_id = ?1 AND list_id = ?2")?
        .query_map(params![space, list], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(Opened {
        space,
        list,
        owner_name,
        wishlist,
        taken,
    }))
}

/// The digest of a token in an address, if it has the shape of one.
fn token_digest(token: &str) -> Option<Vec<u8>> {
    (token.starts_with(tokens::WISH) && token.len() <= 64).then(|| secrets::digest(token))
}

/// The cookie that says this browser promised something, if it has the
/// shape of one.
fn gift_cookie(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value.to_owned())
        .filter(|value| {
            (20..=64).contains(&value.len())
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        })
}

fn set_gift_cookie(state: &AppState, token: &str, value: &str) -> HeaderValue {
    let secure = if state.config.is_https() {
        "; Secure"
    } else {
        ""
    };
    HeaderValue::from_str(&format!(
        "{COOKIE}={value}; Path={}/{token}; Max-Age={COOKIE_SECONDS}; HttpOnly; SameSite=Lax{secure}",
        wish_paths::PAGE
    ))
    .expect("a cookie is plain text")
}

/// A page with the headers that keep it private, and that keep search
/// engines away.
fn shown(status: StatusCode, markup: Markup) -> Response {
    let mut response = respond(status, markup);
    let headers = response.headers_mut();
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    // Under "no-referrer" a browser posts the page's forms with `Origin:
    // null`, which is refused as another site's would be. The address, which
    // is the key to the list, still goes to no other site.
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

fn failure(lang: Lang, status: StatusCode, what: impl FnOnce(&Texts) -> &'static str) -> Response {
    let t = texts(lang);
    shown(
        status,
        page(lang, t.wish_error_title, html! { p { (what(t)) } }),
    )
}

/// What every link that does not work answers, so that asking tells nothing.
fn nothing_here(lang: Lang) -> Response {
    failure(lang, StatusCode::NOT_FOUND, |t| t.wish_error_gone)
}

fn redirect_to_list(token: &str) -> Response {
    let mut response = StatusCode::SEE_OTHER.into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::LOCATION,
        HeaderValue::from_str(&format!("{}/{token}", wish_paths::PAGE)).expect("a path"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// A web address that may be a link: `http` or `https`, with a host.
fn safe_link(link: &str) -> Option<String> {
    let url = Url::parse(link.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .then(|| url.as_str().to_owned())
}

fn price_text(price: f64, lang: Lang) -> String {
    let cents = (price * 100.0).round() as i64;
    let (whole, part) = (cents / 100, cents % 100);
    let mark = if lang == Lang::De { ',' } else { '.' };
    let digits = if part == 0 {
        whole.to_string()
    } else {
        format!("{whole}{mark}{part:02}")
    };
    fill(texts(lang).wish_price, &[("price", &digits)])
}

fn wishlist_page(lang: Lang, token: &str, opened: &Opened, mine: Option<&[u8]>) -> Markup {
    let t = texts(lang);
    let owner = opened
        .owner_name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&opened.wishlist.name);
    let title = fill(t.wish_title, &[("name", owner)]);
    let body = html! {
        p.intro { (fill(t.wish_intro, &[("name", owner)])) }
        // The owner may send this link, and so may open it. What is taken
        // stands below: whoever wants a surprise stops here.
        p.hint { (fill(t.wish_spoiler, &[("name", owner)])) }
        @if opened.wishlist.wishes.is_empty() {
            p { (t.wish_empty) }
        }
        ul.cards {
            @for (index, wish) in opened.wishlist.wishes.iter().enumerate() {
                @let state = opened.taken.get(&wish.id);
                @let is_mine = match (state, mine) {
                    (Some(Some(held)), Some(mine)) => held.as_slice() == mine,
                    _ => false,
                };
                li.card.taken[state.is_some()] {
                    h2 { (wish.name) }
                    @if wish.stars > 0 {
                        @let count = wish.stars.to_string();
                        p.stars aria-label=(fill(t.wish_stars, &[("count", &count)])) {
                            (format!("{}{}", "♥".repeat(usize::from(wish.stars)), "♡".repeat(3 - usize::from(wish.stars.min(3)))))
                        }
                    }
                    @if let Some(price) = wish.price {
                        p.price { (price_text(price, lang)) }
                    }
                    @if !wish.note.is_empty() {
                        p.note { (wish.note) }
                    }
                    @if let Some(href) = safe_link(&wish.link) {
                        p { a href=(href) rel="noopener noreferrer nofollow" { (t.wish_link) } }
                    }
                    @if is_mine {
                        p { span.tag { (t.wish_yours) } }
                        form method="post" action=(format!("{}/{token}{}", wish_paths::PAGE, wish_paths::UNDO)) {
                            input type="hidden" name="entry" value=(wish.id);
                            button.quiet type="submit" { (t.wish_undo) }
                        }
                    } @else if state.is_some() {
                        p { span.tag { (t.wish_taken) } }
                    } @else {
                        form method="post" action=(format!("{}/{token}{}", wish_paths::PAGE, wish_paths::RESERVE)) {
                            input type="hidden" name="entry" value=(wish.id);
                            label for=(format!("name-{index}")) { (t.wish_name_label) }
                            input id=(format!("name-{index}")) name="name" type="text"
                                maxlength=(MAX_GIVER_CHARS) required autocomplete="name";
                            p.hint { (fill(t.wish_name_hint, &[("name", owner)])) }
                            button type="submit" { (t.wish_give) }
                        }
                    }
                }
            }
        }
    };
    page(lang, &title, body)
}

/// `GET /w/{token}`: the wishlist, for whoever has the link.
pub async fn show(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token): Path<String>,
) -> Response {
    let lang = lang_of(&headers);
    let Some(digest) = token_digest(&token) else {
        return nothing_here(lang);
    };
    let now = state.clock.now();
    let opened = match state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let opened = open_share(&tx, &digest, now, true)?;
            tx.commit()?;
            Ok(opened)
        })
        .await
    {
        Ok(Some(opened)) => opened,
        Ok(None) => return nothing_here(lang),
        Err(error) => {
            tracing::error!(%error, "a wishlist could not be read");
            return ApiError::internal().into_response();
        }
    };
    let mine = gift_cookie(&headers).map(|cookie| secrets::digest(&cookie));
    shown(
        StatusCode::OK,
        wishlist_page(lang, &token, &opened, mine.as_deref()),
    )
}

#[derive(Deserialize)]
pub struct ReserveForm {
    entry: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
pub struct UndoForm {
    entry: Option<String>,
}

/// Counts one try of this source, or says in how many seconds it may try
/// again.
fn admit(conn: &Connection, source: &[u8], now: i64) -> rusqlite::Result<Result<(), i64>> {
    conn.execute(
        "DELETE FROM wish_attempts WHERE at <= ?1",
        [now - WINDOW_SECONDS],
    )?;
    let (tries, oldest): (i64, Option<i64>) = conn.query_row(
        "SELECT count(*), min(at) FROM wish_attempts WHERE source = ?1",
        [source],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if tries >= MOST_PER_HOUR {
        let wait = oldest.map_or(WINDOW_SECONDS, |at| at + WINDOW_SECONDS - now);
        return Ok(Err(wait.max(1)));
    }
    conn.execute(
        "INSERT INTO wish_attempts (source, at) VALUES (?1, ?2)",
        params![source, now],
    )?;
    Ok(Ok(()))
}

/// The name a visitor gives: one to sixty characters, no control characters.
fn giver_name(name: Option<&str>) -> Option<String> {
    let name = name?.trim();
    (!name.is_empty()
        && name.chars().count() <= MAX_GIVER_CHARS
        && !name.chars().any(char::is_control))
    .then(|| name.to_owned())
}

enum Reserved {
    BadName,
    Gone,
    Busy(i64),
    Taken,
    Done,
}

/// `POST /w/{token}/reserve`: promises a wish.
pub async fn reserve(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(token): Path<String>,
    Form(form): Form<ReserveForm>,
) -> Response {
    let lang = lang_of(&headers);
    if !same_origin(&state.config.public_url, &headers) {
        return failure(lang, StatusCode::BAD_REQUEST, |t| t.wish_error_request);
    }
    let Some(digest) = token_digest(&token) else {
        return nothing_here(lang);
    };
    let source = state.key.source_digest(source_of(client_ip(
        peer.ip(),
        &headers,
        &state.config.trusted_proxies,
    )));
    let now = state.clock.now();
    let name = giver_name(form.name.as_deref());
    let entry = form.entry.unwrap_or_default();
    let cookie = gift_cookie(&headers).unwrap_or_else(|| secrets::new_token(""));
    let cookie_digest = secrets::digest(&cookie);
    let outcome = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            if let Err(wait) = admit(&tx, &source, now)? {
                tx.commit()?;
                return Ok(Reserved::Busy(wait));
            }
            // A try that fails still counts.
            let Some(name) = name else {
                tx.commit()?;
                return Ok(Reserved::BadName);
            };
            let Some(opened) = open_share(&tx, &digest, now, false)? else {
                tx.commit()?;
                return Ok(Reserved::Gone);
            };
            if !opened.wishlist.wishes.iter().any(|w| w.id == entry) {
                tx.commit()?;
                return Ok(Reserved::Taken);
            }
            let outcome = match opened.taken.get(&entry) {
                Some(Some(held)) if held == &cookie_digest => Reserved::Done,
                Some(_) => Reserved::Taken,
                None => {
                    tx.execute(
                        "INSERT INTO wish_reservations
                             (space_id, list_id, entry_id, name, cookie_digest, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![opened.space, opened.list, entry, name, cookie_digest, now],
                    )?;
                    Reserved::Done
                }
            };
            tx.commit()?;
            Ok(outcome)
        })
        .await;
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            tracing::error!(%error, "a promise could not be kept");
            return ApiError::internal().into_response();
        }
    };
    match outcome {
        Reserved::BadName => failure(lang, StatusCode::BAD_REQUEST, |t| t.wish_error_name),
        Reserved::Gone => nothing_here(lang),
        Reserved::Taken => failure(lang, StatusCode::CONFLICT, |t| t.wish_error_taken),
        Reserved::Busy(wait) => {
            let mut response = failure(lang, StatusCode::TOO_MANY_REQUESTS, |t| t.wish_error_busy);
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(wait));
            response
        }
        Reserved::Done => {
            let mut response = redirect_to_list(&token);
            response
                .headers_mut()
                .append(header::SET_COOKIE, set_gift_cookie(&state, &token, &cookie));
            response
        }
    }
}

/// `POST /w/{token}/undo`: takes a promise back. Only the browser that made
/// it can.
pub async fn undo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(token): Path<String>,
    Form(form): Form<UndoForm>,
) -> Response {
    let lang = lang_of(&headers);
    if !same_origin(&state.config.public_url, &headers) {
        return failure(lang, StatusCode::BAD_REQUEST, |t| t.wish_error_request);
    }
    let Some(digest) = token_digest(&token) else {
        return nothing_here(lang);
    };
    let now = state.clock.now();
    let entry = form.entry.unwrap_or_default();
    let mine = gift_cookie(&headers).map(|cookie| secrets::digest(&cookie));
    let found = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let Some(opened) = open_share(&tx, &digest, now, false)? else {
                return Ok(false);
            };
            if let Some(mine) = mine {
                tx.execute(
                    "DELETE FROM wish_reservations
                     WHERE space_id = ?1 AND list_id = ?2 AND entry_id = ?3 AND cookie_digest = ?4",
                    params![opened.space, opened.list, entry, mine],
                )?;
            }
            tx.commit()?;
            Ok(true)
        })
        .await;
    match found {
        Ok(true) => redirect_to_list(&token),
        Ok(false) => nothing_here(lang),
        Err(error) => {
            tracing::error!(%error, "a promise could not be taken back");
            ApiError::internal().into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_addresses_become_links() {
        assert_eq!(
            safe_link("https://example.org/a b").as_deref(),
            Some("https://example.org/a%20b")
        );
        assert!(safe_link("http://example.org").is_some());
        for wrong in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "data:text/html,x",
            "ftp://x.org",
            "//x.org",
            "",
            "x.org",
        ] {
            assert_eq!(safe_link(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn prices_follow_the_language() {
        assert_eq!(price_text(49.9, Lang::De), "49,90 €");
        assert_eq!(price_text(49.9, Lang::En), "49.90 €");
        assert_eq!(price_text(20.0, Lang::En), "20 €");
        assert_eq!(price_text(0.0, Lang::De), "0 €");
    }

    #[test]
    fn a_giver_has_a_plain_name_of_up_to_sixty_characters() {
        assert_eq!(
            giver_name(Some("  Oma Müller ")).as_deref(),
            Some("Oma Müller")
        );
        assert_eq!(giver_name(Some(&"x".repeat(60))).map(|n| n.len()), Some(60));
        for wrong in [None, Some(""), Some("   "), Some("a\nb"), Some("x\u{7}")] {
            assert_eq!(giver_name(wrong), None, "{wrong:?}");
        }
        assert_eq!(giver_name(Some(&"x".repeat(61))), None);
    }

    #[test]
    fn the_cookie_is_found_among_others_and_only_if_it_looks_right() {
        let mut headers = HeaderMap::new();
        let value = "a".repeat(43);
        headers.insert(
            header::COOKIE,
            format!("theme=dark; {COOKIE}={value}; other=1")
                .parse()
                .unwrap(),
        );
        assert_eq!(gift_cookie(&headers), Some(value));
        headers.insert(header::COOKIE, format!("{COOKIE}=short").parse().unwrap());
        assert_eq!(gift_cookie(&headers), None);
        headers.insert(
            header::COOKIE,
            format!("{COOKIE}={}", "a;b".repeat(10)).parse().unwrap(),
        );
        assert_eq!(gift_cookie(&headers), None);
        assert_eq!(gift_cookie(&HeaderMap::new()), None);
    }

    #[test]
    fn a_source_may_try_thirty_times_an_hour() {
        let conn = crate::db::test_connection();
        let source = b"source";
        for _ in 0..MOST_PER_HOUR {
            assert_eq!(admit(&conn, source, 1_000).unwrap(), Ok(()));
        }
        assert_eq!(admit(&conn, source, 1_000).unwrap(), Err(WINDOW_SECONDS));
        // Another source is not held up.
        assert_eq!(admit(&conn, b"other", 1_000).unwrap(), Ok(()));
        // An hour later the first tries are forgotten.
        assert_eq!(
            admit(&conn, source, 1_000 + WINDOW_SECONDS).unwrap(),
            Ok(())
        );
    }
}
