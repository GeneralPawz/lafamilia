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

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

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
/// What one entry may say, in characters: a title and a place of a normal
/// calendar are far shorter, and an operation may be 64 KB.
const MAX_TITLE_CHARS: usize = 200;
const MAX_PLACE_CHARS: usize = 200;
const MAX_NOTE_CHARS: usize = 1000;
/// How many entries a feed has at most, and how large the file may be. Past
/// either the later days are left out: the earliest ones win.
const MAX_ENTRIES: usize = 20_000;
const MAX_FEED_BYTES: usize = 8 * 1024 * 1024;
/// How many feeds are made at once, and how many requests wait for their
/// turn; the next one is told to come back.
const RENDERS_AT_ONCE: usize = 2;
const MAX_WAITING: usize = 16;
/// How long a feed that was made is served again as it is, and how many are
/// kept. A large one is not kept.
const CACHE_SECONDS: i64 = 60;
const CACHE_FEEDS: usize = 32;
const CACHE_BODY_BYTES: usize = 1024 * 1024;

/// What limits the work that a link without a sign-in can make the server
/// do: a few feeds at once, and a feed that was just made is not made again.
pub struct Renders {
    turns: tokio::sync::Semaphore,
    waiting: std::sync::atomic::AtomicUsize,
    kept: std::sync::Mutex<HashMap<Vec<u8>, Kept>>,
}

/// What a feed's file depends on: the feed itself, what its space holds, and
/// the day it was made for.
#[derive(Clone, PartialEq, Eq)]
struct Content {
    feed: String,
    name: String,
    person: Option<String>,
    tasks: bool,
    seq: i64,
    today: i64,
}

struct Kept {
    content: Content,
    until: i64,
    body: Arc<str>,
}

impl Renders {
    pub fn new() -> Self {
        Self {
            turns: tokio::sync::Semaphore::new(RENDERS_AT_ONCE),
            waiting: std::sync::atomic::AtomicUsize::new(0),
            kept: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// A turn to make a feed, or `None` when too many wait already.
    async fn turn(&self) -> Option<tokio::sync::SemaphorePermit<'_>> {
        use std::sync::atomic::Ordering::SeqCst;
        if let Ok(turn) = self.turns.try_acquire() {
            return Some(turn);
        }
        if self.waiting.fetch_add(1, SeqCst) >= MAX_WAITING {
            self.waiting.fetch_sub(1, SeqCst);
            return None;
        }
        let turn = self.turns.acquire().await.ok();
        self.waiting.fetch_sub(1, SeqCst);
        turn
    }

    fn kept(&self, digest: &[u8], content: &Content, now: i64) -> Option<Arc<str>> {
        let kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.get(digest)
            .filter(|k| k.until > now && k.content == *content)
            .map(|k| k.body.clone())
    }

    fn keep(&self, digest: Vec<u8>, content: Content, body: Arc<str>, now: i64) {
        if body.len() > CACHE_BODY_BYTES {
            return;
        }
        let mut kept = self.kept.lock().unwrap_or_else(|p| p.into_inner());
        kept.retain(|_, k| k.until > now);
        if kept.len() >= CACHE_FEEDS && !kept.contains_key(&digest) {
            let oldest = kept
                .iter()
                .min_by_key(|(_, k)| k.until)
                .map(|(d, _)| d.clone());
            if let Some(oldest) = oldest {
                kept.remove(&oldest);
            }
        }
        kept.insert(
            digest,
            Kept {
                content,
                until: now + CACHE_SECONDS,
                body,
            },
        );
    }
}

impl Default for Renders {
    fn default() -> Self {
        Self::new()
    }
}

/// Cuts a text to `max` characters.
fn clip(text: &mut String, max: usize) {
    if let Some((at, _)) = text.char_indices().nth(max) {
        text.truncate(at);
    }
}

/// The day an entry starts on.
fn day_of(entry: &Entry) -> Day {
    match entry.when {
        When::AllDay { first, .. } => first,
        When::Timed { start_ms, .. } => utc_day(start_ms).unwrap_or(Day::MIN),
    }
}

/// What an entry costs in the file, at most: the lines around the texts, the
/// texts with what escaping adds to them, and the folding of long lines.
fn cost(entry: &Entry) -> usize {
    let text = |text: &str| {
        let escaped = text
            .bytes()
            .filter(|b| matches!(b, b',' | b';' | b'\\' | b'\n'))
            .count();
        text.len() + escaped
    };
    let texts =
        text(&entry.uid) + text(&entry.summary) + text(&entry.description) + text(&entry.location);
    texts + texts / 16 + 250
}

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

/// A feed that works, as far as the cheap checks go.
struct Checked {
    row: Row,
    /// The last operation of its space: what the file depends on.
    seq: i64,
}

/// The feed behind a token, if it still works.
fn check(conn: &Connection, digest: &[u8], now: i64) -> rusqlite::Result<Option<Checked>> {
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
    let seq: i64 = conn.query_row(
        "SELECT COALESCE(MAX(seq), 0) FROM changes WHERE space_id = ?1",
        [&row.space],
        |r| r.get(0),
    )?;
    Ok(Some(Checked { row, seq }))
}

/// The records of the feed's space that make up a calendar: every operation
/// on the records that are events or birthdays (and, for a feed with tasks,
/// tasks and their completions), merged. Only that one space is read.
fn records_of(
    conn: &Connection,
    space: &str,
    tasks: bool,
) -> rusqlite::Result<BTreeMap<String, Record>> {
    let kinds = if tasks {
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
    let bodies = statement.query_map([space], |r| r.get::<_, String>(0))?;
    for body in bodies {
        if let Ok(op) = serde_json::from_str::<Op>(&body?) {
            records
                .entry(op.record)
                .or_default()
                .apply(op.stamp, &op.change);
        }
    }
    Ok(records)
}

/// The entries of a feed, the earliest days first, within the limits: texts
/// cut, at most `MAX_ENTRIES` of them, and a file of at most `MAX_FEED_BYTES`.
/// A series is written out one event at a time, from the earliest start,
/// and left once it can add nothing before the last entry that is kept.
fn entries_of(
    records: &BTreeMap<String, Record>,
    row: &Row,
    today: Day,
    from: Day,
    to: Day,
) -> Vec<Entry> {
    let person = row.person.as_deref();
    let mut events: Vec<EventRecord> = records
        .iter()
        .filter_map(|(id, record)| EventRecord::read(id, record))
        .collect();
    for record in &mut events {
        clip(&mut record.event.title, MAX_TITLE_CHARS);
        clip(&mut record.event.place, MAX_PLACE_CHARS);
        clip(&mut record.event.note, MAX_NOTE_CHARS);
    }
    events.sort_by_key(|record| record.event.start);
    let mut entries: Vec<Entry> = Vec::new();
    let mut full = false;
    for record in &events {
        if full
            && entries
                .last()
                .is_some_and(|last| day_of(last) < record.event.start)
        {
            break;
        }
        entries.extend(feed_entries(
            std::slice::from_ref(record),
            &[],
            person,
            from,
            to,
        ));
        if entries.len() > MAX_ENTRIES {
            entries.sort_by(|a, b| day_of(a).cmp(&day_of(b)).then_with(|| a.uid.cmp(&b.uid)));
            entries.truncate(MAX_ENTRIES);
            full = true;
        }
    }
    let mut birthdays: Vec<BirthdayRecord> = records
        .iter()
        .filter_map(|(id, record)| BirthdayRecord::read(id, record))
        .take(MAX_ENTRIES)
        .collect();
    for record in &mut birthdays {
        clip(&mut record.name, MAX_TITLE_CHARS);
    }
    entries.extend(feed_entries(&[], &birthdays, person, from, to));
    if row.tasks {
        entries.extend(task_entries(records, person, today, from, to));
    }
    entries.sort_by(|a, b| day_of(a).cmp(&day_of(b)).then_with(|| a.uid.cmp(&b.uid)));
    entries.truncate(MAX_ENTRIES);
    let mut used = 0usize;
    let keep = entries
        .iter()
        .take_while(|entry| {
            used = used.saturating_add(cost(entry));
            used <= MAX_FEED_BYTES
        })
        .count();
    entries.truncate(keep);
    entries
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
        let Some(mut task) = TaskRecord::read(id, record) else {
            continue;
        };
        clip(&mut task.name, MAX_TITLE_CHARS);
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

/// The answer when too many feeds are being made.
fn busy() -> Response {
    let mut response = (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response();
    let headers = response.headers_mut();
    headers.insert(header::RETRY_AFTER, HeaderValue::from_static("10"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn calendar(body: &str) -> Response {
    let mut response = (StatusCode::OK, body.to_owned()).into_response();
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

/// `GET /v1/feeds/{token}.ics`: the calendar, with no sign-in. Every
/// occurrence from 31 days ago to 400 days ahead is written out, so that
/// the calendar app needs to know nothing of repeats. What one link makes
/// the server do is limited: see [`Renders`].
pub async fn file(State(state): State<AppState>, Path(file): Path<String>) -> Response {
    let Some(token) = file.strip_suffix(feed_paths::FILE_SUFFIX) else {
        return nothing_here();
    };
    if !token.starts_with(tokens::FEED) || token.len() > 64 {
        return nothing_here();
    }
    let digest = secrets::digest(token);
    let now = state.clock.now();
    let checked = {
        let digest = digest.clone();
        state
            .db
            .call(move |conn| {
                let tx = conn.transaction()?;
                let checked = check(&tx, &digest, now)?;
                tx.commit()?;
                Ok(checked)
            })
            .await
    };
    let Checked { row, seq } = match checked {
        Ok(Some(checked)) => checked,
        Ok(None) => return nothing_here(),
        Err(error) => {
            tracing::error!(%error, "a calendar feed could not be read");
            return ApiError::internal().into_response();
        }
    };
    let Some(today) = utc_day(now.saturating_mul(1000)) else {
        return ApiError::internal().into_response();
    };
    let content = Content {
        feed: row.id.clone(),
        name: row.name.clone(),
        person: row.person.clone(),
        tasks: row.tasks,
        seq,
        today: today.epoch_days(),
    };
    if let Some(body) = state.renders.kept(&digest, &content, now) {
        return calendar(&body);
    }
    let Some(_turn) = state.renders.turn().await else {
        return busy();
    };
    let (from, to) = match (today.plus_days(-DAYS_BEFORE), today.plus_days(DAYS_AHEAD)) {
        (Some(from), Some(to)) => (from, to),
        _ => return ApiError::internal().into_response(),
    };
    let (space, tasks) = (row.space.clone(), row.tasks);
    let records = match state
        .db
        .call(move |conn| records_of(conn, &space, tasks))
        .await
    {
        Ok(records) => records,
        Err(error) => {
            tracing::error!(%error, "a calendar feed could not be read");
            return ApiError::internal().into_response();
        }
    };
    let name = row.name.clone();
    let body = tokio::task::spawn_blocking(move || {
        let entries = entries_of(&records, &row, today, from, to);
        Calendar { name, entries }.render()
    })
    .await;
    let Ok(body) = body else {
        return ApiError::internal().into_response();
    };
    let body: Arc<str> = body.into();
    state.renders.keep(digest, content, body.clone(), now);
    calendar(&body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn content(seq: i64) -> Content {
        Content {
            feed: "f".into(),
            name: "n".into(),
            person: None,
            tasks: false,
            seq,
            today: 1,
        }
    }

    #[tokio::test]
    async fn two_feeds_are_made_at_once_sixteen_wait_and_the_rest_are_sent_away() {
        let renders = Arc::new(Renders::new());
        let first = renders.turn().await.unwrap();
        let second = renders.turn().await.unwrap();
        // Sixteen more wait for a turn.
        let waiting: Vec<_> = (0..MAX_WAITING)
            .map(|_| {
                let renders = renders.clone();
                tokio::spawn(async move { renders.turn().await.is_some() })
            })
            .collect();
        while renders.waiting.load(std::sync::atomic::Ordering::SeqCst) < MAX_WAITING {
            tokio::task::yield_now().await;
        }
        assert!(renders.turn().await.is_none());
        // A turn that ends lets the next one in.
        drop((first, second));
        for waiter in waiting {
            assert!(waiter.await.unwrap());
        }
        assert!(renders.turn().await.is_some());
    }

    #[test]
    fn a_made_feed_is_kept_for_a_minute_for_the_same_content_only() {
        let renders = Renders::new();
        let body: Arc<str> = "file".into();
        renders.keep(b"a".to_vec(), content(5), body.clone(), 1_000);
        assert_eq!(
            renders.kept(b"a", &content(5), 1_059).as_deref(),
            Some("file")
        );
        assert!(renders.kept(b"a", &content(5), 1_060).is_none());
        assert!(renders.kept(b"a", &content(6), 1_001).is_none());
        assert!(renders.kept(b"b", &content(5), 1_001).is_none());
    }

    #[test]
    fn a_large_feed_is_not_kept_and_the_room_is_bounded() {
        let renders = Renders::new();
        let large: Arc<str> = "x".repeat(CACHE_BODY_BYTES + 1).into();
        renders.keep(b"big".to_vec(), content(1), large, 1_000);
        assert!(renders.kept(b"big", &content(1), 1_001).is_none());
        for n in 0..CACHE_FEEDS + 5 {
            renders.keep(vec![n as u8], content(1), "x".into(), 1_000 + n as i64);
        }
        assert_eq!(renders.kept.lock().unwrap().len(), CACHE_FEEDS);
    }

    #[test]
    fn a_text_is_cut_at_a_character_and_a_short_one_stays() {
        let mut text = "äöü".to_owned();
        clip(&mut text, 2);
        assert_eq!(text, "äö");
        clip(&mut text, 5);
        assert_eq!(text, "äö");
    }
}
