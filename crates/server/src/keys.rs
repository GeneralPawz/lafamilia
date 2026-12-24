//! People's keys for the health records, and the link between two phones.
//!
//! A person has one public key and one box that their recovery key opens.
//! The server keeps both as text and reads neither: everything here is sealed
//! on the phones (docs/health-vaults.md, sections 2 and 4). The checks are of
//! shape only: a key is 64 bytes, a box has the version and length of its
//! format. Nothing sealed is ever written to the log.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    KEY_LINK_SECONDS, KeyLink, Keys, MAX_KEY_LINKS_PER_PERSON, MemberKey, MyKeys, SetKeys,
};
use lafamilia_crypto::PublicKey;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::family::{bad_request, not_found};

/// `01 | nonce[24] | ct[48]`: the identity box and the box of a previous key.
pub(crate) const BOX_BYTES: usize = 73;
/// The smallest and the largest link payload: `01 | enc[32] | ct`, the
/// plaintext padded to 1 KiB at least and 32 KiB at most, plus the tag.
const LINK_BYTES: std::ops::RangeInclusive<usize> = (1 + 32 + 1024 + 16)..=(1 + 32 + 32768 + 16);
/// A link's id: the hex of a SHA-256.
const LINK_ID_CHARS: usize = 64;

/// The text of a public key in its one form, or `None` if it is no key.
pub(crate) fn canonical_key(text: &str) -> Option<String> {
    PublicKey::from_text(text).ok().map(|key| key.to_text())
}

/// Whether the text is base64url of a format of the given version `01` whose
/// size is accepted by `fits`.
pub(crate) fn sealed_shape(text: &str, fits: impl Fn(usize) -> bool) -> bool {
    URL_SAFE_NO_PAD
        .decode(text)
        .is_ok_and(|bytes| fits(bytes.len()) && bytes.first() == Some(&1))
}

pub(crate) fn lower_hex(text: &str, chars: usize) -> bool {
    text.len() == chars && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn conflict(code: &'static str, reason: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, reason)
}

/// `GET /v1/keys`: the person's own key and box, and the public keys of the
/// people they share a household with.
pub async fn get(State(state): State<AppState>, caller: Caller) -> Result<Json<Keys>, ApiError> {
    let person = caller.person.id;
    let keys = state
        .db
        .call(move |conn| {
            let mine = conn
                .query_row(
                    "SELECT public_key, recovery_box FROM identity_keys WHERE person_id = ?1",
                    [&person],
                    |row| {
                        Ok(MyKeys {
                            public_key: row.get(0)?,
                            recovery_box: row.get(1)?,
                        })
                    },
                )
                .optional()?;
            let members = conn
                .prepare(
                    "SELECT k.person_id, k.public_key FROM identity_keys k
                     WHERE k.person_id <> ?1 AND EXISTS (
                         SELECT 1 FROM members a JOIN members b ON b.household_id = a.household_id
                         WHERE a.person_id = ?1 AND b.person_id = k.person_id)
                     ORDER BY k.person_id",
                )?
                .query_map([&person], |row| {
                    Ok(MemberKey {
                        person_id: row.get(0)?,
                        public_key: row.get(1)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            Ok(Keys { mine, members })
        })
        .await?;
    Ok(Json(keys))
}

/// What setting keys did.
enum Set {
    Made,
    BoxReplaced,
    StartedOver,
    Exists,
}

/// `POST /v1/keys`: makes the person's keys. The same key again replaces the
/// box only. Another key needs `replaces` to be the current key, and starts
/// over: the person's grants and own vaults are deleted, and so is any
/// child's vault that is left without a grant.
pub async fn set(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<SetKeys>,
) -> Result<(StatusCode, Json<MyKeys>), ApiError> {
    let invalid = || bad_request("invalid_keys", "the key or the box is not in its format");
    let public_key = canonical_key(&new.public_key).ok_or_else(invalid)?;
    if !sealed_shape(&new.recovery_box, |len| len == BOX_BYTES) {
        return Err(invalid());
    }
    let replaces = match &new.replaces {
        Some(text) => Some(canonical_key(text).ok_or_else(invalid)?),
        None => None,
    };
    let mine = MyKeys {
        public_key,
        recovery_box: new.recovery_box,
    };
    let now = state.clock.now();
    let person = caller.person.id;
    let (stored, kept) = (mine.clone(), mine.clone());
    let done = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let current: Option<String> = tx
                .query_row(
                    "SELECT public_key FROM identity_keys WHERE person_id = ?1",
                    [&person],
                    |row| row.get(0),
                )
                .optional()?;
            let done = match current {
                None => {
                    tx.execute(
                        "INSERT INTO identity_keys (person_id, public_key, recovery_box, created_at)
                         VALUES (?1, ?2, ?3, ?4)",
                        params![person, stored.public_key, stored.recovery_box, now],
                    )?;
                    Set::Made
                }
                Some(current) if current == stored.public_key => {
                    tx.execute(
                        "UPDATE identity_keys SET recovery_box = ?2 WHERE person_id = ?1",
                        params![person, stored.recovery_box],
                    )?;
                    Set::BoxReplaced
                }
                Some(current) if replaces.as_deref() == Some(current.as_str()) => {
                    start_over(&tx, &person)?;
                    tx.execute(
                        "UPDATE identity_keys SET public_key = ?2, recovery_box = ?3, created_at = ?4
                         WHERE person_id = ?1",
                        params![person, stored.public_key, stored.recovery_box, now],
                    )?;
                    Set::StartedOver
                }
                Some(_) => Set::Exists,
            };
            tx.commit()?;
            Ok(done)
        })
        .await?;
    match done {
        Set::Made => Ok((StatusCode::CREATED, Json(kept))),
        Set::BoxReplaced | Set::StartedOver => Ok((StatusCode::OK, Json(kept))),
        Set::Exists => Err(conflict(
            "keys_exist",
            "this person has other keys; name them to start over",
        )),
    }
}

/// Deletes what a lost key took with it: the person's grants, their own
/// vaults, and any child's vault that no grant is left for.
fn start_over(tx: &Transaction, person: &str) -> rusqlite::Result<()> {
    let held = tx
        .prepare("SELECT vault_id FROM vault_grants WHERE person_id = ?1")?
        .query_map([person], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    tx.execute("DELETE FROM vault_grants WHERE person_id = ?1", [person])?;
    tx.execute("DELETE FROM vaults WHERE person_id = ?1", [person])?;
    for vault in held {
        tx.execute(
            "DELETE FROM vaults WHERE id = ?1
             AND NOT EXISTS (SELECT 1 FROM vault_grants WHERE vault_id = vaults.id)
             AND EXISTS (SELECT 1 FROM members WHERE person_id = vaults.person_id AND role = 'child')",
            [vault],
        )?;
    }
    Ok(())
}

/// `POST /v1/keys/links`: a phone leaves its sealed identity for the new
/// one to fetch. It waits ten minutes.
pub async fn put_link(
    State(state): State<AppState>,
    caller: Caller,
    Json(link): Json<KeyLink>,
) -> Result<StatusCode, ApiError> {
    if !lower_hex(&link.id, LINK_ID_CHARS)
        || !sealed_shape(&link.sealed, |len| LINK_BYTES.contains(&len))
    {
        return Err(bad_request("invalid_link", "the link is not in its format"));
    }
    let now = state.clock.now();
    let person = caller.person.id;
    state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM key_links WHERE expires_at <= ?1", [now])?;
            let owner: Option<String> = tx
                .query_row("SELECT person_id FROM key_links WHERE id = ?1", [&link.id], |row| {
                    row.get(0)
                })
                .optional()?;
            let stored = match owner {
                Some(owner) if owner != person => Err(conflict(
                    "link_exists",
                    "a link with this id is waiting already",
                )),
                Some(_) => Ok(()),
                None => {
                    let waiting: i64 = tx.query_row(
                        "SELECT count(*) FROM key_links WHERE person_id = ?1",
                        [&person],
                        |row| row.get(0),
                    )?;
                    if waiting as usize >= MAX_KEY_LINKS_PER_PERSON {
                        Err(ApiError::new(
                            StatusCode::TOO_MANY_REQUESTS,
                            "too_many_links",
                            "too many links are waiting; let them end or delete them",
                        ))
                    } else {
                        Ok(())
                    }
                }
            };
            if stored.is_ok() {
                tx.execute(
                    "INSERT INTO key_links (id, person_id, sealed, expires_at) VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(id) DO UPDATE SET sealed = excluded.sealed, expires_at = excluded.expires_at",
                    params![link.id, person, link.sealed, now + KEY_LINK_SECONDS as i64],
                )?;
            }
            tx.commit()?;
            Ok(stored)
        })
        .await??;
    Ok(StatusCode::CREATED)
}

fn find_link(
    conn: &Connection,
    id: &str,
    person: &str,
    now: i64,
) -> rusqlite::Result<Option<KeyLink>> {
    conn.query_row(
        "SELECT id, sealed FROM key_links WHERE id = ?1 AND person_id = ?2 AND expires_at > ?3",
        params![id, person, now],
        |row| {
            Ok(KeyLink {
                id: row.get(0)?,
                sealed: row.get(1)?,
            })
        },
    )
    .optional()
}

/// `GET /v1/keys/links/{id}`: 404 until the old phone has left it, and for
/// everybody but the person it belongs to.
pub async fn get_link(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Result<Json<KeyLink>, ApiError> {
    let now = state.clock.now();
    let person = caller.person.id;
    let link = state
        .db
        .call(move |conn| find_link(conn, &id, &person, now))
        .await?;
    link.map(Json).ok_or_else(|| not_found("link"))
}

/// `DELETE /v1/keys/links/{id}`
pub async fn delete_link(
    State(state): State<AppState>,
    caller: Caller,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    let removed = state
        .db
        .call(move |conn| {
            conn.execute(
                "DELETE FROM key_links WHERE id = ?1 AND person_id = ?2",
                params![id, person],
            )
        })
        .await?;
    if removed == 0 {
        return Err(not_found("link"));
    }
    Ok(StatusCode::NO_CONTENT)
}
