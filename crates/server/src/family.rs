//! Households, who belongs to them, and what happens in their spaces.
//!
//! A household has members with roles, one space that all of them share and
//! one personal space for each. Operations on records arrive through
//! `POST /v1/sync`, are numbered per space in the order of arrival, and are
//! handed on to every device that reads the space. An admin renames the
//! household, gives members other roles, removes them and manages the open
//! invitations; anybody may leave. The household always keeps an admin
//! while it has members.

use std::collections::HashMap;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use lafamilia_api::{
    AcceptInvitation, ChangeRole, EMERGENCY_CARD, EMERGENCY_FIELDS, Household, Households,
    Invitation, Member, NewHousehold, NewInvitation, NewManagedMember, OpenInvitation,
    OpenInvitations, RenameHousehold, Role, Space, SpaceKind, SyncRequest, SyncResponse,
    emergency_card_id, tokens,
};
use lafamilia_sync::{Change, MAX_DRIFT_MILLIS, Op};
use rusqlite::{Connection, OptionalExtension, params};

use crate::AppState;
use crate::auth::Caller;
use crate::blobs;
use crate::error::ApiError;
use crate::secrets;
use crate::store;
use crate::vaults;

/// How long an invitation waits to be used.
pub const INVITATION_SECONDS: i64 = 7 * 24 * 60 * 60;
/// How many operations one request may bring, and one answer may carry.
pub const MAX_OPS: usize = 500;
/// How large one operation may be, as text.
pub const MAX_OP_BYTES: usize = 64 * 1024;
/// How many bytes of operations one answer carries at most (and at least one
/// operation): the phone takes 16 MB of answer, and 500 operations of 64 KB
/// are 32 MB. The answer says `more` and the phone asks again.
pub const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
const MAX_NAME_CHARS: usize = 80;

pub(crate) fn bad_request(code: &'static str, reason: &str) -> ApiError {
    ApiError::new(StatusCode::BAD_REQUEST, code, reason)
}

pub(crate) fn forbidden(reason: &str) -> ApiError {
    ApiError::new(StatusCode::FORBIDDEN, "forbidden", reason)
}

/// Unknown and not-yours get the same answer, so that asking tells nothing.
pub(crate) fn not_found(what: &str) -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "not_found",
        format!("there is no such {what}"),
    )
}

// --- queries ----------------------------------------------------------------

pub(crate) fn role_of(
    conn: &Connection,
    household: &str,
    person: &str,
) -> rusqlite::Result<Option<Role>> {
    let role: Option<String> = conn
        .query_row(
            "SELECT role FROM members WHERE household_id = ?1 AND person_id = ?2",
            [household, person],
            |row| row.get(0),
        )
        .optional()?;
    Ok(role.as_deref().and_then(Role::parse))
}

/// Adds a member with their personal space. Somebody who already belongs
/// keeps the role they have.
fn add_member(
    conn: &Connection,
    household: &str,
    person: &str,
    role: Role,
    now: i64,
) -> rusqlite::Result<()> {
    let added = conn.execute(
        "INSERT OR IGNORE INTO members (household_id, person_id, role, joined_at) VALUES (?1, ?2, ?3, ?4)",
        params![household, person, role.as_str(), now],
    )?;
    if added == 1 {
        conn.execute(
            "INSERT INTO spaces (id, household_id, kind, owner_id) VALUES (?1, ?2, 'personal', ?3)",
            params![secrets::new_id(), household, person],
        )?;
    }
    Ok(())
}

fn households_of(conn: &Connection, person: &str) -> rusqlite::Result<Vec<Household>> {
    let mut households = conn
        .prepare(
            "SELECT h.id, h.name, m.role FROM households h
             JOIN members m ON m.household_id = h.id
             WHERE m.person_id = ?1 ORDER BY h.created_at, h.id",
        )?
        .query_map([person], |row| {
            Ok(Household {
                id: row.get(0)?,
                name: row.get(1)?,
                role: Role::parse(&row.get::<_, String>(2)?).unwrap_or(Role::Guest),
                members: Vec::new(),
                spaces: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for household in &mut households {
        household.members = conn
            .prepare(
                "SELECT p.id, p.name, m.role,
                        NOT EXISTS (SELECT 1 FROM identities i WHERE i.person_id = p.id)
                 FROM members m JOIN people p ON p.id = m.person_id
                 WHERE m.household_id = ?1 ORDER BY m.joined_at, m.rowid",
            )?
            .query_map([&household.id], |row| {
                Ok(Member {
                    person_id: row.get(0)?,
                    name: row.get(1)?,
                    role: Role::parse(&row.get::<_, String>(2)?).unwrap_or(Role::Guest),
                    managed: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        household.spaces = conn
            .prepare(
                "SELECT id, kind FROM spaces
                 WHERE household_id = ?1 AND (kind = 'household' OR owner_id = ?2)
                 ORDER BY kind, id",
            )?
            .query_map([&household.id, person], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .filter_map(|row| match row {
                Ok((id, kind)) => SpaceKind::parse(&kind).map(|kind| Ok(Space { id, kind })),
                Err(error) => Some(Err(error)),
            })
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(households)
}

/// What a person may do in a space: nothing (`None`), read, or also write.
pub(crate) fn access(
    conn: &Connection,
    space: &str,
    person: &str,
) -> rusqlite::Result<Option<bool>> {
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
    Ok(match SpaceKind::parse(&kind) {
        Some(SpaceKind::Household) => Some(role != Role::Guest),
        Some(SpaceKind::Personal) if owner.as_deref() == Some(person) => Some(true),
        _ => None,
    })
}

// --- handlers ---------------------------------------------------------------

pub(crate) fn checked_name(name: &str) -> Result<String, ApiError> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(bad_request("invalid_name", "a name has 1 to 80 characters"));
    }
    Ok(name.to_owned())
}

/// `GET /v1/households`
pub async fn list(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<Json<Households>, ApiError> {
    let person = caller.person.id;
    let households = state
        .db
        .call(move |conn| households_of(conn, &person))
        .await?;
    Ok(Json(Households { households }))
}

/// `POST /v1/households`: the server's administrator founds a household and
/// is its first admin.
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewHousehold>,
) -> Result<(StatusCode, Json<Household>), ApiError> {
    if !caller.person.instance_admin {
        return Err(forbidden(
            "only the server's administrator founds households",
        ));
    }
    let name = checked_name(&new.name)?;
    let now = state.clock.now();
    let person = caller.person.id;
    let grant = caller.grant_id;
    let household = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let id = secrets::new_id();
            tx.execute(
                "INSERT INTO households (id, name, created_at) VALUES (?1, ?2, ?3)",
                params![id, name, now],
            )?;
            tx.execute(
                "INSERT INTO spaces (id, household_id, kind) VALUES (?1, ?2, 'household')",
                params![secrets::new_id(), id],
            )?;
            add_member(&tx, &id, &person, Role::Admin, now)?;
            let found = households_of(&tx, &person)?
                .into_iter()
                .find(|h| h.id == id);
            tx.commit()?;
            Ok(found)
        })
        .await?
        .ok_or_else(ApiError::internal)?;
    state.live.household(&household.id, &grant);
    Ok((StatusCode::CREATED, Json(household)))
}

/// `POST /v1/households/{id}/invitations`: a household's admin makes a code
/// for one person to join with.
pub async fn invite(
    State(state): State<AppState>,
    caller: Caller,
    Path(household): Path<String>,
    Json(new): Json<NewInvitation>,
) -> Result<(StatusCode, Json<Invitation>), ApiError> {
    let code = secrets::new_token(tokens::INVITATION);
    let digest = secrets::digest(&code);
    let now = state.clock.now();
    let person = caller.person.id;
    let role =
        state
            .db
            .call(move |conn| {
                let role = role_of(conn, &household, &person)?;
                if role == Some(Role::Admin) {
                    conn.execute("DELETE FROM invitations WHERE expires_at <= ?1", [now])?;
                    conn.execute(
                    "INSERT INTO invitations (digest, household_id, role, created_by, expires_at, id, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![digest, household, new.role.as_str(), person, now + INVITATION_SECONDS, secrets::new_id(), now],
                )?;
                }
                Ok(role)
            })
            .await?;
    match role {
        None => Err(not_found("household")),
        Some(Role::Admin) => Ok((
            StatusCode::CREATED,
            Json(Invitation {
                code,
                expires_in: INVITATION_SECONDS as u64,
            }),
        )),
        Some(_) => Err(forbidden("only an admin of the household invites")),
    }
}

/// `POST /v1/households/{id}/members`: a household's admin adds somebody who
/// has no phone of their own, such as a small child. They are a child
/// member without a sign-in, and the household's admins and adults manage
/// their health vaults.
pub async fn add_managed(
    State(state): State<AppState>,
    caller: Caller,
    Path(household): Path<String>,
    Json(new): Json<NewManagedMember>,
) -> Result<(StatusCode, Json<Member>), ApiError> {
    let name = checked_name(&new.name)?;
    let now = state.clock.now();
    let person = caller.person.id;
    let grant = caller.grant_id;
    let hid = household.clone();
    let added = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            match role_of(&tx, &household, &person)? {
                None => return Ok(Err(not_found("household"))),
                Some(Role::Admin) => {}
                Some(_) => {
                    return Ok(Err(forbidden(
                        "only an admin of the household adds members",
                    )));
                }
            }
            let id = secrets::new_id();
            tx.execute(
                "INSERT INTO people (id, name, instance_admin, created_at) VALUES (?1, ?2, 0, ?3)",
                params![id, name, now],
            )?;
            add_member(&tx, &household, &id, Role::Child, now)?;
            tx.commit()?;
            Ok(Ok(Member {
                person_id: id,
                name,
                role: Role::Child,
                managed: true,
            }))
        })
        .await??;
    state.live.household(&hid, &grant);
    Ok((StatusCode::CREATED, Json(added)))
}

/// `POST /v1/invitations/accept`: the signed-in person joins the household
/// the code is for. A code works once.
pub async fn accept(
    State(state): State<AppState>,
    caller: Caller,
    Json(body): Json<AcceptInvitation>,
) -> Result<Json<Household>, ApiError> {
    let digest = secrets::digest(&body.code);
    let now = state.clock.now();
    let person = caller.person.id;
    let grant = caller.grant_id;
    let household = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            // Taking the code and checking it are one statement, so two
            // people cannot both get in on it. An invitation is the word of
            // its maker, so it counts only while they are an admin here.
            let taken: Option<(String, String)> = tx
                .query_row(
                    "UPDATE invitations SET used_by = ?1
                     WHERE digest = ?2 AND used_by IS NULL AND expires_at > ?3
                       AND EXISTS (SELECT 1 FROM members m
                                   WHERE m.household_id = invitations.household_id
                                     AND m.person_id = invitations.created_by
                                     AND m.role = 'admin')
                     RETURNING household_id, role",
                    params![person, digest, now],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()?;
            let Some((household, role)) = taken else {
                return Ok(None);
            };
            add_member(
                &tx,
                &household,
                &person,
                Role::parse(&role).unwrap_or(Role::Guest),
                now,
            )?;
            let found = households_of(&tx, &person)?
                .into_iter()
                .find(|h| h.id == household);
            tx.commit()?;
            Ok(found)
        })
        .await?;
    let household = household.ok_or_else(|| {
        bad_request(
            "invalid_invitation",
            "the invitation is used up, expired or unknown",
        )
    })?;
    state.live.household(&household.id, &grant);
    Ok(Json(household))
}

fn check_op(op: &Op, now_millis: u64) -> Result<String, ApiError> {
    let plain =
        |text: &str| !text.is_empty() && text.len() <= 64 && !text.chars().any(char::is_control);
    if !plain(&op.record) {
        return Err(bad_request(
            "invalid_op",
            "a record id has 1 to 64 characters",
        ));
    }
    if let lafamilia_sync::Change::Set { field, .. } = &op.change
        && !plain(field)
    {
        return Err(bad_request(
            "invalid_op",
            "a field name has 1 to 64 characters",
        ));
    }
    // Only these, so that a card stays small: every edit looks through it.
    if let Change::Set { field, .. } = &op.change
        && op.record.starts_with(EMERGENCY_CARD)
        && !EMERGENCY_FIELDS.contains(&field.as_str())
    {
        return Err(bad_request("invalid_op", "a card has no such field"));
    }
    // A stamp from the far future would win against every honest edit
    // until real time caught up.
    if op.stamp.millis > now_millis.saturating_add(MAX_DRIFT_MILLIS) {
        return Err(bad_request(
            "clock_ahead",
            "this device's clock is too far ahead",
        ));
    }
    let body = serde_json::to_string(op).map_err(|_| ApiError::internal())?;
    if body.len() > MAX_OP_BYTES {
        return Err(bad_request("invalid_op", "an operation is too large"));
    }
    Ok(body)
}

/// Whether the person is in the household that the space belongs to.
fn shares(conn: &Connection, space: &str, person: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM members JOIN spaces USING (household_id)
         WHERE spaces.id = ?1 AND members.person_id = ?2)",
        [space, person],
        |row| row.get(0),
    )
}

/// Whether the space holds a later operation that makes this one say
/// nothing: a deletion, or for a field another value of it. Stamps written
/// as text sort by time.
fn outdated(conn: &Connection, space: &str, op: &Op) -> rusqlite::Result<bool> {
    let field = match &op.change {
        Change::Set { field, .. } => Some(field),
        Change::Delete => None,
    };
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM changes
         WHERE space_id = ?1 AND record = ?2 AND stamp > ?3
           AND (json_extract(body, '$.op') = 'delete' OR json_extract(body, '$.field') = ?4))",
        params![space, op.record, op.stamp.to_string(), field],
        |row| row.get(0),
    )
}

/// Deletes what this operation has made obsolete in its record: everything
/// before a deletion, or the earlier values of a field. The operation itself
/// has the highest number of the space, so no device's place in the order is
/// lost. Returns how many bytes that were.
fn forget_older(conn: &Connection, space: &str, op: &Op) -> rusqlite::Result<i64> {
    let field = match &op.change {
        Change::Set { field, .. } => Some(field),
        Change::Delete => None,
    };
    let older = "space_id = ?1 AND record = ?2 AND stamp < ?3
        AND (?4 IS NULL OR json_extract(body, '$.field') = ?4)";
    let values = params![space, op.record, op.stamp.to_string(), field];
    let bytes = conn.query_row(
        &format!("SELECT COALESCE(SUM(length(CAST(body AS BLOB))), 0) FROM changes WHERE {older}"),
        values,
        |row| row.get(0),
    )?;
    conn.execute(&format!("DELETE FROM changes WHERE {older}"), values)?;
    Ok(bytes)
}

/// The emergency card of somebody who leaves goes with them: what it said is
/// erased, and a deletion in its place tells the others' phones.
fn erase_card(conn: &Connection, household: &str, person: &str) -> rusqlite::Result<()> {
    let card = emergency_card_id(person);
    let found: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT changes.space_id, MAX(stamp),
                    (SELECT MAX(seq) FROM changes AS every WHERE every.space_id = changes.space_id)
             FROM changes JOIN spaces ON spaces.id = changes.space_id
             WHERE spaces.household_id = ?1 AND spaces.kind = 'household' AND record = ?2
             GROUP BY changes.space_id",
            [household, &card],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((space, stamp, last)) = found else {
        return Ok(());
    };
    // The number after the last one, taken before anything goes: a number
    // that was given out is never used again.
    let body = serde_json::json!({"record": card, "stamp": stamp, "op": "delete"}).to_string();
    conn.execute(
        "UPDATE spaces SET bytes = bytes + ?3 - (
             SELECT COALESCE(SUM(length(CAST(body AS BLOB))), 0)
             FROM changes WHERE space_id = ?1 AND record = ?2)
         WHERE id = ?1",
        params![space, card, body.len() as i64],
    )?;
    conn.execute(
        "DELETE FROM changes WHERE space_id = ?1 AND record = ?2",
        params![space, card],
    )?;
    conn.execute(
        "INSERT INTO changes (space_id, seq, record, stamp, body) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![space, last + 1, card, stamp, body],
    )?;
    Ok(())
}

/// `POST /v1/sync`: takes a device's operations into a space and answers
/// with what the device has not read yet.
pub async fn sync(
    State(state): State<AppState>,
    caller: Caller,
    Json(request): Json<SyncRequest>,
) -> Result<Json<SyncResponse>, ApiError> {
    if request.ops.len() > MAX_OPS {
        return Err(bad_request(
            "too_many_ops",
            "send at most 500 operations at once",
        ));
    }
    let now_millis = (state.clock.now().max(0) as u64).saturating_mul(1000);
    let mut incoming = Vec::with_capacity(request.ops.len());
    for op in request.ops {
        let body = check_op(&op, now_millis)?;
        incoming.push((op, body));
    }
    let person = caller.person.id;
    let grant = caller.grant_id;
    let space_id = request.space.clone();
    let (space, cursor) = (request.space, request.cursor.min(i64::MAX as u64) as i64);
    let quota = state.config.space_quota_bytes;
    let outcome = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            // A vault is not a space: its records are sealed and it has its
            // own rules for who writes, what is kept and how much.
            if vaults::exists(&tx, &space)? {
                let synced = vaults::sync(&tx, &space, &person, cursor, &incoming)?;
                if synced.is_ok() {
                    tx.commit()?;
                }
                return Ok(synced);
            }
            let Some(may_write) = access(&tx, &space, &person)? else {
                return Ok(Err(not_found("space")));
            };
            if !incoming.is_empty() && !may_write {
                return Ok(Err(forbidden("guests read and do not change")));
            }
            let before: i64 =
                tx.query_row("SELECT COALESCE(MAX(seq), 0) FROM changes WHERE space_id = ?1", [&space], |row| {
                    row.get(0)
                })?;
            let held: i64 = tx.query_row("SELECT bytes FROM spaces WHERE id = ?1", [&space], |row| {
                row.get(0)
            })?;
            let (mut next, mut bytes, mut set_stored) = (before, held, false);
            for (op, body) in &incoming {
                let (record, stamp) = (&op.record, op.stamp.to_string());
                // Of an emergency card only what it says now is kept.
                // Nor does one come back for somebody who left.
                if let Some(whose) = record.strip_prefix(EMERGENCY_CARD)
                    && (outdated(&tx, &space, op)? || !shares(&tx, &space, whose)?)
                {
                    continue;
                }
                // An operation that is already there was sent before and its
                // answer lost; taking it again changes nothing.
                let added = tx.execute(
                    "INSERT OR IGNORE INTO changes (space_id, seq, record, stamp, body, author_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![space, next + 1, record, stamp, body, person],
                )?;
                next += added as i64;
                if added > 0 {
                    bytes += body.len() as i64;
                    set_stored |= matches!(op.change, Change::Set { .. });
                    if record.starts_with(EMERGENCY_CARD) {
                        bytes -= forget_older(&tx, &space, op)?;
                    }
                }
            }
            // Deletions pass over the quota; what sets something does not.
            // Dropping the transaction takes the whole request back.
            if set_stored && bytes as u64 > quota {
                return Ok(Err(ApiError::new(
                    StatusCode::INSUFFICIENT_STORAGE,
                    "space_full",
                    "this space is full; the administrator can raise space_quota_mb",
                )));
            }
            if bytes != held {
                tx.execute("UPDATE spaces SET bytes = ?2 WHERE id = ?1", params![space, bytes])?;
            }
            let rows = tx
                .prepare("SELECT seq, body FROM changes WHERE space_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3")?
                .query_map(params![space, cursor, MAX_OPS as i64 + 1], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            tx.commit()?;
            Ok(Ok((rows, next > before)))
        })
        .await??;
    let (outcome, stored) = outcome;
    if stored {
        state.live.changed(&space_id, &grant);
    }
    let generation = state.db.call(|conn| store::generation(conn)).await?;

    // At most MAX_OPS operations and MAX_ANSWER_BYTES of them, and always
    // one, so that an operation that is large alone still goes through.
    let mut taken = 0;
    let mut bytes = 0usize;
    for (_, body) in outcome.iter().take(MAX_OPS) {
        if taken > 0 && bytes + body.len() > MAX_ANSWER_BYTES {
            break;
        }
        bytes += body.len();
        taken += 1;
    }
    let mut response = SyncResponse {
        changes: Vec::new(),
        cursor: request.cursor,
        more: outcome.len() > taken,
        now_ms: now_millis,
        generation,
    };
    for (seq, body) in outcome.into_iter().take(taken) {
        response
            .changes
            .push(serde_json::from_str(&body).map_err(|_| ApiError::internal())?);
        response.cursor = seq as u64;
    }
    Ok(Json(response))
}

// --- administration ---------------------------------------------------------

fn conflict_last_admin(reason: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, "last_admin", reason)
}

/// Whether the person is an admin of the household: not a member (unknown
/// and not-yours look the same) or not an admin is the error to answer with.
fn require_admin(
    conn: &Connection,
    household: &str,
    person: &str,
    what: &str,
) -> rusqlite::Result<Result<(), ApiError>> {
    Ok(match role_of(conn, household, person)? {
        None => Err(not_found("household")),
        Some(Role::Admin) => Ok(()),
        Some(_) => Err(forbidden(&format!("only an admin of the household {what}"))),
    })
}

fn admins_of(conn: &Connection, household: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM members WHERE household_id = ?1 AND role = 'admin'",
        [household],
        |row| row.get(0),
    )
}

fn members_of(conn: &Connection, household: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT count(*) FROM members WHERE household_id = ?1",
        [household],
        |row| row.get(0),
    )
}

fn household_for(
    conn: &Connection,
    household: &str,
    person: &str,
) -> rusqlite::Result<Option<Household>> {
    Ok(households_of(conn, person)?
        .into_iter()
        .find(|h| h.id == household))
}

/// `POST /v1/households/{id}`: a household's admin renames it.
pub async fn rename(
    State(state): State<AppState>,
    caller: Caller,
    Path(household): Path<String>,
    Json(body): Json<RenameHousehold>,
) -> Result<Json<Household>, ApiError> {
    let name = checked_name(&body.name)?;
    let person = caller.person.id;
    let grant = caller.grant_id;
    let id = household.clone();
    let renamed = state
        .db
        .call(move |conn| {
            if let Err(error) = require_admin(conn, &household, &person, "renames it")? {
                return Ok(Err(error));
            }
            conn.execute(
                "UPDATE households SET name = ?2 WHERE id = ?1",
                params![household, name],
            )?;
            Ok(Ok(household_for(conn, &household, &person)?))
        })
        .await??;
    state.live.household(&id, &grant);
    renamed.map(Json).ok_or_else(ApiError::internal)
}

/// `POST /v1/households/{id}/members/{person}`: a household's admin gives a
/// member another role. It counts from the next request on. The last admin
/// stays one.
pub async fn set_role(
    State(state): State<AppState>,
    caller: Caller,
    Path((household, member)): Path<(String, String)>,
    Json(body): Json<ChangeRole>,
) -> Result<Json<Household>, ApiError> {
    let person = caller.person.id;
    let grant = caller.grant_id;
    let id = household.clone();
    let changed = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            if let Err(error) = require_admin(&tx, &household, &person, "changes roles")? {
                return Ok(Err(error));
            }
            let Some(current) = role_of(&tx, &household, &member)? else {
                return Ok(Err(not_found("member")));
            };
            if current == Role::Admin
                && body.role != Role::Admin
                && admins_of(&tx, &household)? <= 1
            {
                return Ok(Err(conflict_last_admin(
                    "the household keeps at least one admin",
                )));
            }
            tx.execute(
                "UPDATE members SET role = ?3 WHERE household_id = ?1 AND person_id = ?2",
                params![household, member, body.role.as_str()],
            )?;
            let found = household_for(&tx, &household, &person)?;
            tx.commit()?;
            Ok(Ok(found))
        })
        .await??;
    state.live.household(&id, &grant);
    changed.map(Json).ok_or_else(ApiError::internal)
}

/// `DELETE /v1/households/{id}/members/{person}`: an admin removes a member,
/// and anybody leaves by removing themself. The member's personal space goes
/// with them, and so do the calendar links, wishlist links and unused
/// invitations they made here, and their emergency card; what else they wrote
/// into the shared space stays.
/// The last admin cannot go while others are left, and when the last member
/// goes the household and its spaces are deleted.
///
/// Somebody who alone keeps a child's health vaults is not removed, or the
/// vaults would be left with nobody to open them. An admin may say
/// `?leave_vaults=true`: the member goes, and the vaults stay as they are,
/// unreachable until a keeper shares a household with the child again.
pub async fn remove_member(
    State(state): State<AppState>,
    caller: Caller,
    Path((household, member)): Path<(String, String)>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<StatusCode, ApiError> {
    let leave_vaults = match query.get("leave_vaults").map(String::as_str) {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(bad_request(
                "invalid_query",
                "leave_vaults is true or false",
            ));
        }
    };
    let person = caller.person.id;
    let grant = caller.grant_id;
    let (id, gone) = (household.clone(), member.clone());
    let spaces = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let Some(role) = role_of(&tx, &household, &person)? else {
                return Ok(Err(not_found("household")));
            };
            if member != person && role != Role::Admin {
                return Ok(Err(forbidden(
                    "only an admin of the household removes others",
                )));
            }
            if leave_vaults && role != Role::Admin {
                return Ok(Err(forbidden(
                    "only an admin of the household leaves vaults behind",
                )));
            }
            let Some(target) = role_of(&tx, &household, &member)? else {
                return Ok(Err(not_found("member")));
            };
            let members = members_of(&tx, &household)?;
            let stranded = vaults::vaults_left_behind(&tx)?;
            // The spaces that go: everything with the last member, else the
            // personal one of whoever leaves.
            let lost = tx
                .prepare("SELECT id FROM spaces WHERE household_id = ?1 AND (?3 OR owner_id = ?2)")?
                .query_map(params![household, member, members == 1], |row| {
                    row.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if members == 1 {
                // Nobody is left to have the household.
                tx.execute("DELETE FROM households WHERE id = ?1", [&household])?;
            } else {
                if target == Role::Admin && admins_of(&tx, &household)? <= 1 {
                    return Ok(Err(conflict_last_admin(
                        "the last admin stays while others are in the household",
                    )));
                }
                let spaces = "SELECT id FROM spaces WHERE household_id = ?1";
                tx.execute(
                    "DELETE FROM spaces WHERE household_id = ?1 AND owner_id = ?2",
                    params![household, member],
                )?;
                tx.execute(
                    &format!("DELETE FROM feeds WHERE person_id = ?2 AND space_id IN ({spaces})"),
                    params![household, member],
                )?;
                tx.execute(
                    &format!(
                        "DELETE FROM wish_shares WHERE person_id = ?2 AND space_id IN ({spaces})"
                    ),
                    params![household, member],
                )?;
                tx.execute(
                    "DELETE FROM invitations
                     WHERE household_id = ?1 AND created_by = ?2 AND used_by IS NULL",
                    params![household, member],
                )?;
                erase_card(&tx, &household, &member)?;
                tx.execute(
                    "DELETE FROM members WHERE household_id = ?1 AND person_id = ?2",
                    params![household, member],
                )?;
            }
            if !leave_vaults && vaults::vaults_left_behind(&tx)? > stranded {
                // Dropping the transaction takes the removal back.
                return Ok(Err(ApiError::new(
                    StatusCode::CONFLICT,
                    "vaults_left_behind",
                    "health entries would be left that nobody can reach; erase them first",
                )));
            }
            tx.commit()?;
            Ok(Ok(lost))
        })
        .await??;
    for space in spaces {
        // What fails here the hourly clean-up does.
        if let Err(error) = blobs::remove_space_files(&state.config.data_dir, &space) {
            tracing::warn!(%error, "photos of a space that is gone could not be deleted");
        }
    }
    // The one who went no longer belongs, so they are named: their devices
    // are to hear it.
    state.live.household_left(&id, &gone, &grant);
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /v1/households/{id}/invitations`: the invitations that can still be
/// used, without their codes. For a household's admin.
pub async fn invitations(
    State(state): State<AppState>,
    caller: Caller,
    Path(household): Path<String>,
) -> Result<Json<OpenInvitations>, ApiError> {
    let person = caller.person.id;
    let now = state.clock.now();
    let invitations = state
        .db
        .call(move |conn| {
            if let Err(error) = require_admin(conn, &household, &person, "sees invitations")? {
                return Ok(Err(error));
            }
            let open = conn
                .prepare(
                    "SELECT i.id, i.role, i.created_at, i.expires_at, i.created_by, p.name
                     FROM invitations i JOIN people p ON p.id = i.created_by
                     WHERE i.household_id = ?1 AND i.used_by IS NULL AND i.expires_at > ?2
                       AND EXISTS (SELECT 1 FROM members m
                                   WHERE m.household_id = i.household_id
                                     AND m.person_id = i.created_by AND m.role = 'admin')
                     ORDER BY i.created_at, i.rowid",
                )?
                .query_map(params![household, now], |row| {
                    Ok((
                        row.get::<_, String>(1)?,
                        OpenInvitation {
                            id: row.get(0)?,
                            role: Role::Guest,
                            created_ms: row.get::<_, i64>(2)?.saturating_mul(1000),
                            expires_ms: row.get::<_, i64>(3)?.saturating_mul(1000),
                            created_by: row.get(4)?,
                            created_by_name: row.get(5)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(Ok(open
                .into_iter()
                .filter_map(|(role, invitation)| {
                    Role::parse(&role).map(|role| OpenInvitation { role, ..invitation })
                })
                .collect::<Vec<_>>()))
        })
        .await??;
    Ok(Json(OpenInvitations { invitations }))
}

/// `DELETE /v1/households/{id}/invitations/{invitation}`: the code stops
/// working. For a household's admin.
pub async fn withdraw(
    State(state): State<AppState>,
    caller: Caller,
    Path((household, invitation)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    state
        .db
        .call(move |conn| {
            if let Err(error) = require_admin(conn, &household, &person, "withdraws invitations")? {
                return Ok(Err(error));
            }
            let gone = conn.execute(
                "DELETE FROM invitations
                 WHERE id = ?1 AND household_id = ?2 AND used_by IS NULL",
                params![invitation, household],
            )?;
            Ok(if gone == 1 {
                Ok(())
            } else {
                Err(not_found("invitation"))
            })
        })
        .await??;
    Ok(StatusCode::NO_CONTENT)
}
