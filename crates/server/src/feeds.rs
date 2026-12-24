//! Secret calendar feeds.
//!
//! A feed is a link to a space's calendar as an `.ics` file, for a calendar
//! app that cannot sign in. The link holds a random token and nothing else;
//! the database keeps only its digest, so a copy of it opens no calendar,
//! and the link is shown once, when the feed is made.
//!
//! Whoever has the link reads the calendar, so it is held to its creator's
//! standing: it stops working when they leave the household or become a
//! guest or a child. Every link that does not work gets the same answer.
//! Nothing here, and no log of the server, ever holds a token.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lafamilia_api::{
    Feed, Feeds, MAX_FEEDS_PER_PERSON, NewFeed, Role, SpaceKind, feed_paths, tokens,
};
use lafamilia_model::Feed as Calendar;
use lafamilia_model::{
    BirthdayRecord, Day, DoneRecord, Entry, EventRecord, TaskRecord, When, feed_entries, task_days,
    utc_day,
};
use lafamilia_sync::{Op, Record};
use rusqlite::{Connection, OptionalExtension, params};

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::family::{bad_request, checked_name, forbidden, not_found, role_of};
use crate::secrets;

/// How far back a calendar app is told about, in days.
const DAYS_BEFORE: i64 = 31;
/// How far ahead, in days.
const DAYS_AHEAD: i64 = 400;
/// How long a calendar app may keep what it read, in seconds.
const MAX_AGE: u32 = 900;

/// Where a person stands in a space: the household it belongs to and the
/// role in it. `None`: they cannot see the space at all.
pub(crate) struct Standing {
    pub(crate) household: String,
    pub(crate) role: Role,
}

pub(crate) fn standing(
    conn: &Connection,
    space: &str,
    person: &str,
) -> rusqlite::Result<Option<Standing>> {
    let found: Option<(String, String, Option<String>)> = conn
        .query_row(
            "SELECT household_id, kind, owner_id FROM spaces WHERE id = ?1",
            [space],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((household, kind, owner)) = found else {
        return Ok(None);
    };
    let Some(role) = role_of(conn, &household, person)? else {
        return Ok(None);
    };
    let mine = match SpaceKind::parse(&kind) {
        Some(SpaceKind::Household) => true,
        Some(SpaceKind::Personal) => owner.as_deref() == Some(person),
        None => false,
    };
    Ok(mine.then_some(Standing { household, role }))
}

/// Guests read what the household shares and children are not given links
/// that leave the app.
pub(crate) fn may_share(role: Role) -> bool {
    !matches!(role, Role::Guest | Role::Child)
}

fn row_to_feed(row: &rusqlite::Row<'_>) -> rusqlite::Result<Feed> {
    Ok(Feed {
        id: row.get(0)?,
        name: row.get(1)?,
        url: None,
        person: row.get(2)?,
        tasks: row.get::<_, i64>(3)? != 0,
        created_ms: row.get::<_, i64>(4)?.saturating_mul(1000),
        last_read_ms: row
            .get::<_, Option<i64>>(5)?
            .map(|seconds| seconds.saturating_mul(1000)),
    })
}

/// A person who may make and end feeds in a space, or why not.
fn checked_standing(
    conn: &Connection,
    space: &str,
    person: &str,
) -> rusqlite::Result<Result<Standing, ApiError>> {
    Ok(match standing(conn, space, person)? {
        None => Err(not_found("space")),
        Some(s) if !may_share(s.role) => {
            Err(forbidden("guests and children do not make calendar links"))
        }
        Some(s) => Ok(s),
    })
}

/// `GET /v1/spaces/{space}/feeds`: the person's feeds of the space, and
/// all of them for a household's admin. Without their links.
pub async fn list(
    State(state): State<AppState>,
    caller: Caller,
    Path(space): Path<String>,
) -> Result<Json<Feeds>, ApiError> {
    let person = caller.person.id;
    let found = state
        .db
        .call(move |conn| {
            let standing = match checked_standing(conn, &space, &person)? {
                Ok(standing) => standing,
                Err(error) => return Ok(Err(error)),
            };
            let all = standing.role == Role::Admin;
            let feeds = conn
                .prepare(
                    "SELECT id, name, filter_person, tasks, created_at, last_read FROM feeds
                     WHERE space_id = ?1 AND (?3 OR person_id = ?2)
                     ORDER BY created_at, rowid",
                )?
                .query_map(params![space, person, all], row_to_feed)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Ok(feeds))
        })
        .await??;
    Ok(Json(Feeds { feeds: found }))
}

/// `POST /v1/spaces/{space}/feeds`: makes a feed. The answer holds the link,
/// and this is the only time anybody sees it.
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Path(space): Path<String>,
    Json(new): Json<NewFeed>,
) -> Result<(StatusCode, Json<Feed>), ApiError> {
    let name = checked_name(&new.name)?;
    let token = secrets::new_token(tokens::FEED);
    let digest = secrets::digest(&token);
    let now = state.clock.now();
    let person = caller.person.id;
    let id = secrets::new_id();
    {
        let (id, name, filter, tasks) = (id.clone(), name.clone(), new.person.clone(), new.tasks);
        state
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let standing = match checked_standing(&tx, &space, &person)? {
                    Ok(standing) => standing,
                    Err(error) => return Ok(Err(error)),
                };
                if let Some(filter) = &filter
                    && role_of(&tx, &standing.household, filter)?.is_none()
                {
                    return Ok(Err(bad_request(
                        "invalid_person",
                        "the feed's person is not a member of the household",
                    )));
                }
                let have: i64 = tx.query_row(
                    "SELECT count(*) FROM feeds WHERE space_id = ?1 AND person_id = ?2",
                    [&space, &person],
                    |row| row.get(0),
                )?;
                if have >= MAX_FEEDS_PER_PERSON as i64 {
                    return Ok(Err(ApiError::new(
                        StatusCode::CONFLICT,
                        "too_many_feeds",
                        format!("a person has at most {MAX_FEEDS_PER_PERSON} feeds in a space"),
                    )));
                }
                tx.execute(
                    "INSERT INTO feeds (id, space_id, person_id, name, filter_person, tasks, digest, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![id, space, person, name, filter, tasks, digest, now],
                )?;
                tx.commit()?;
                Ok(Ok(()))
            })
            .await??;
    }
    let url = format!(
        "{}{}/{token}{}",
        state.config.public_url,
        feed_paths::FEEDS,
        feed_paths::FILE_SUFFIX
    );
    Ok((
        StatusCode::CREATED,
        Json(Feed {
            id,
            name,
            url: Some(url),
            person: new.person,
            tasks: new.tasks,
            created_ms: now.saturating_mul(1000),
            last_read_ms: None,
        }),
    ))
}

/// `DELETE /v1/spaces/{space}/feeds/{id}`: the link stops working. A person
/// ends their own feeds, a household's admin all of them.
pub async fn remove(
    State(state): State<AppState>,
    caller: Caller,
    Path((space, id)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    state
        .db
        .call(move |conn| {
            let standing = match checked_standing(conn, &space, &person)? {
                Ok(standing) => standing,
                Err(error) => return Ok(Err(error)),
            };
            let all = standing.role == Role::Admin;
            let gone = conn.execute(
                "DELETE FROM feeds WHERE id = ?1 AND space_id = ?2 AND (?4 OR person_id = ?3)",
                params![id, space, person, all],
            )?;
            Ok(if gone == 1 {
                Ok(())
            } else {
                Err(not_found("feed"))
            })
        })
        .await??;
    Ok(StatusCode::NO_CONTENT)
}

/// A feed with its creator's role and the space it is of.
struct Row {
    id: String,
    space: String,
    name: String,
    person: Option<String>,
    tasks: bool,
    role: String,
    kind: String,
    owner: Option<String>,
    creator: String,
}

/// What a feed needs to be written.
struct Loaded {
    name: String,
    person: Option<String>,
    tasks: bool,
    records: BTreeMap<String, Record>,
}

/// The feed behind a token, if it still works, and the records of its
/// space that make up a calendar. Only that one space is read.
fn load(conn: &Connection, digest: &[u8], now: i64) -> rusqlite::Result<Option<Loaded>> {
    let found: Option<Row> = conn
        .query_row(
            "SELECT f.id, f.space_id, f.name, f.filter_person, f.tasks, m.role, s.kind, s.owner_id, f.person_id
             FROM feeds f
             JOIN spaces s ON s.id = f.space_id
             JOIN members m ON m.household_id = s.household_id AND m.person_id = f.person_id
             WHERE f.digest = ?1",
            [digest],
            |row| {
                Ok(Row {
                    id: row.get(0)?,
                    space: row.get(1)?,
                    name: row.get(2)?,
                    person: row.get(3)?,
                    tasks: row.get(4)?,
                    role: row.get(5)?,
                    kind: row.get(6)?,
                    owner: row.get(7)?,
                    creator: row.get(8)?,
                })
            },
        )
        .optional()?;
    let Some(row) = found else {
        return Ok(None);
    };
    let still_theirs = match SpaceKind::parse(&row.kind) {
        Some(SpaceKind::Household) => true,
        Some(SpaceKind::Personal) => row.owner.as_deref() == Some(row.creator.as_str()),
        None => false,
    };
    if !still_theirs || !Role::parse(&row.role).is_some_and(may_share) {
        return Ok(None);
    }
    conn.execute(
        "UPDATE feeds SET last_read = ?2 WHERE id = ?1",
        params![row.id, now],
    )?;
    // Every operation on the records that are events or birthdays (and,
    // for a feed with tasks, tasks and their completions), merged.
    let kinds = if row.tasks {
        "'event', 'birthday', 'task', 'done'"
    } else {
        "'event', 'birthday'"
    };
    let mut records: BTreeMap<String, Record> = BTreeMap::new();
    let mut statement = conn.prepare(&format!(
        "SELECT body FROM changes
         WHERE space_id = ?1 AND record IN (
             SELECT record FROM changes
             WHERE space_id = ?1 AND json_extract(body, '$.field') = 'kind'
               AND json_extract(body, '$.value') IN ({kinds}))
         ORDER BY seq"
    ))?;
    let bodies = statement.query_map([&row.space], |r| r.get::<_, String>(0))?;
    for body in bodies {
        if let Ok(op) = serde_json::from_str::<Op>(&body?) {
            records
                .entry(op.record)
                .or_default()
                .apply(op.stamp, &op.change);
        }
    }
    Ok(Some(Loaded {
        name: row.name,
        person: row.person,
        tasks: row.tasks,
        records,
    }))
}

/// The tasks of a feed that asks for them: every occurrence in the window
/// that concerns `person` (everybody's when `None`), an open one that is
/// overdue on `today`, and what was done on the day it was done. The server
/// knows no viewer's zone, so a task with a time is an all-day entry with
/// the time in its summary. The UID is the task's id, the due day and
/// `@lafamilia`: the same for an occurrence whether it is open or done.
fn task_entries(
    records: &BTreeMap<String, Record>,
    person: Option<&str>,
    today: Day,
    from: Day,
    to: Day,
) -> Vec<Entry> {
    let mut dones: BTreeMap<String, Vec<DoneRecord>> = BTreeMap::new();
    for done in records
        .iter()
        .filter_map(|(id, record)| DoneRecord::read(id, record))
    {
        dones.entry(done.task.clone()).or_default().push(done);
    }
    let mut entries = Vec::new();
    for (id, record) in records {
        let Some(task) = TaskRecord::read(id, record) else {
            continue;
        };
        let dones = dones.remove(id).unwrap_or_default();
        for found in task_days(&task, &dones, today, from, to, |_, _| false) {
            if person.is_some_and(|person| !found.concerns(person)) {
                continue;
            }
            let mark = if found.done { "\u{2611}" } else { "\u{2610}" };
            let summary = match found.time {
                Some(time) => format!("{mark} {time} {}", found.name),
                None => format!("{mark} {}", found.name),
            };
            entries.push(Entry {
                uid: format!("{}-{}@lafamilia", found.task, found.due),
                stamp_millis: found.changed_ms,
                summary,
                description: String::new(),
                location: String::new(),
                when: When::AllDay {
                    first: found.day,
                    last_inclusive: found.day,
                },
                url: None,
            });
        }
    }
    entries.sort_by(|a, b| a.uid.cmp(&b.uid));
    entries
}

/// What every link that does not work answers, so that asking tells nothing.
fn nothing_here() -> Response {
    let mut response = (StatusCode::NOT_FOUND, "not found").into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

/// `GET /v1/feeds/{token}.ics`: the calendar, with no sign-in. Every
/// occurrence from 31 days ago to 400 days ahead is written out, so that
/// the calendar app needs to know nothing of repeats.
pub async fn file(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let Some(token) = file.strip_suffix(feed_paths::FILE_SUFFIX) else {
        return nothing_here();
    };
    if !token.starts_with(tokens::FEED) || token.len() > 64 {
        return nothing_here();
    }
    let digest = secrets::digest(token);
    let now = state.clock.now();
    let loaded = match state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let loaded = load(&tx, &digest, now)?;
            tx.commit()?;
            Ok(loaded)
        })
        .await
    {
        Ok(Some(loaded)) => loaded,
        Ok(None) => return nothing_here(),
        Err(error) => {
            tracing::error!(%error, "a calendar feed could not be read");
            return ApiError::internal().into_response();
        }
    };
    let Some(today) = utc_day(now.saturating_mul(1000)) else {
        return ApiError::internal().into_response();
    };
    let (Some(from), Some(to)) = (today.plus_days(-DAYS_BEFORE), today.plus_days(DAYS_AHEAD))
    else {
        return ApiError::internal().into_response();
    };
    let events: Vec<EventRecord> = loaded
        .records
        .iter()
        .filter_map(|(id, record)| EventRecord::read(id, record))
        .collect();
    let birthdays: Vec<BirthdayRecord> = loaded
        .records
        .iter()
        .filter_map(|(id, record)| BirthdayRecord::read(id, record))
        .collect();
    let person = loaded.person.as_deref();
    let mut entries = feed_entries(&events, &birthdays, person, from, to);
    if loaded.tasks {
        entries.extend(task_entries(&loaded.records, person, today, from, to));
    }
    let body = Calendar {
        name: loaded.name,
        entries,
    }
    .render();
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/calendar; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_str(&format!("private, max-age={MAX_AGE}")).expect("a header"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}
