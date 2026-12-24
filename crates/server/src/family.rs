//! Households, who belongs to them, and what happens in their spaces.
//!
//! A household has members with roles, one space that all of them share and
//! one personal space for each. Operations on records arrive through
//! `POST /v1/sync`, are numbered per space in the order of arrival, and are
//! handed on to every device that reads the space.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use lafamilia_api::{
    AcceptInvitation, Household, Households, Invitation, Member, NewHousehold, NewInvitation, Role,
    Space, SpaceKind, SyncRequest, SyncResponse, tokens,
};
use lafamilia_sync::{MAX_DRIFT_MILLIS, Op};
use rusqlite::{Connection, OptionalExtension, params};

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::secrets;

/// How long an invitation waits to be used.
pub const INVITATION_SECONDS: i64 = 7 * 24 * 60 * 60;
/// How many operations one request may bring, and one answer may carry.
pub const MAX_OPS: usize = 500;
/// How large one operation may be, as text.
pub const MAX_OP_BYTES: usize = 64 * 1024;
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
                "SELECT p.id, p.name, m.role FROM members m JOIN people p ON p.id = m.person_id
                 WHERE m.household_id = ?1 ORDER BY m.joined_at, m.rowid",
            )?
            .query_map([&household.id], |row| {
                Ok(Member {
                    person_id: row.get(0)?,
                    name: row.get(1)?,
                    role: Role::parse(&row.get::<_, String>(2)?).unwrap_or(Role::Guest),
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
                    "INSERT INTO invitations (digest, household_id, role, created_by, expires_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![digest, household, new.role.as_str(), person, now + INVITATION_SECONDS],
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
            // people cannot both get in on it.
            let taken: Option<(String, String)> = tx
                .query_row(
                    "UPDATE invitations SET used_by = ?1
                     WHERE digest = ?2 AND used_by IS NULL AND expires_at > ?3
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
    for op in &request.ops {
        incoming.push((
            op.record.clone(),
            op.stamp.to_string(),
            check_op(op, now_millis)?,
        ));
    }
    let person = caller.person.id;
    let grant = caller.grant_id;
    let space_id = request.space.clone();
    let (space, cursor) = (request.space, request.cursor.min(i64::MAX as u64) as i64);
    let outcome = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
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
            let mut next = before;
            for (record, stamp, body) in &incoming {
                // An operation that is already there was sent before and its
                // answer lost; taking it again changes nothing.
                let added = tx.execute(
                    "INSERT OR IGNORE INTO changes (space_id, seq, record, stamp, body, author_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![space, next + 1, record, stamp, body, person],
                )?;
                next += added as i64;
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

    let more = outcome.len() > MAX_OPS;
    let mut response = SyncResponse {
        changes: Vec::new(),
        cursor: request.cursor,
        more,
    };
    for (seq, body) in outcome.into_iter().take(MAX_OPS) {
        response
            .changes
            .push(serde_json::from_str(&body).map_err(|_| ApiError::internal())?);
        response.cursor = seq as u64;
    }
    Ok(Json(response))
}
