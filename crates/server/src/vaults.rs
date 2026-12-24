//! Vaults of sealed health records: who may reach one, and what the server
//! does with what arrives.
//!
//! A vault belongs to a person, the subject. The server cannot tell what is
//! in it or what area it is for (docs/health-vaults.md, sections 1, 2 and 4).
//! It checks who may write, that what arrives has the shape of a sealed
//! entry, and how much is stored. Who may open a vault is a matter of keys:
//! a grant is a sealed box for one person, and the server only passes it on.
//!
//! A vault the asking person may not know about is answered like one that
//! does not exist.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AddGrant, Holder, MAX_VAULT_BYTES, MAX_VAULTS_PER_PERSON, NewGrant, NewVaults, PreviousKey,
    RotateVault, Vault, VaultGrant, Vaults,
};
use lafamilia_crypto::looks_like_entry;
use lafamilia_sync::{Change, Op};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::family::{MAX_OPS, bad_request, forbidden, not_found};
use crate::keys::{BOX_BYTES, canonical_key, lower_hex, sealed_shape};

/// `01 | enc[32] | ct[49]`
const GRANT_BYTES: usize = 82;
/// A vault's id: random, 32 lowercase hex characters, like a record's.
const ID_CHARS: usize = 32;

type Outcome<T> = rusqlite::Result<Result<T, ApiError>>;

fn conflict(code: &'static str, reason: &str) -> ApiError {
    ApiError::new(StatusCode::CONFLICT, code, reason)
}

// --- who may do what --------------------------------------------------------

fn shares_household(conn: &Connection, a: &str, b: &str) -> rusqlite::Result<bool> {
    if a == b {
        return Ok(true);
    }
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM members x JOIN members y ON y.household_id = x.household_id
                        WHERE x.person_id = ?1 AND y.person_id = ?2)",
        [a, b],
        |row| row.get(0),
    )
}

/// Whether `caller` manages the vaults of `subject`: for a child, the admins
/// and adults of a household the child is in; for everybody else, the person
/// themself. Being the server's administrator gives nothing.
pub(crate) fn manages(conn: &Connection, subject: &str, caller: &str) -> rusqlite::Result<bool> {
    let child: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM members WHERE person_id = ?1 AND role = 'child')",
        [subject],
        |row| row.get(0),
    )?;
    if !child {
        return Ok(caller == subject);
    }
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM members c JOIN members g ON g.household_id = c.household_id
                        WHERE c.person_id = ?1 AND c.role = 'child'
                          AND g.person_id = ?2 AND g.role IN ('admin', 'adult'))",
        [subject, caller],
        |row| row.get(0),
    )
}

/// The subject and the current epoch of a vault, if it exists.
fn vault_row(conn: &Connection, vault: &str) -> rusqlite::Result<Option<(String, u32)>> {
    conn.query_row(
        "SELECT person_id, epoch FROM vaults WHERE id = ?1",
        [vault],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

pub(crate) fn exists(conn: &Connection, vault: &str) -> rusqlite::Result<bool> {
    Ok(vault_row(conn, vault)?.is_some())
}

fn grant_of(
    conn: &Connection,
    vault: &str,
    person: &str,
    epoch: u32,
) -> rusqlite::Result<Option<VaultGrant>> {
    conn.query_row(
        "SELECT sender_id, recipient_key, sealed FROM vault_grants
         WHERE vault_id = ?1 AND person_id = ?2 AND epoch = ?3",
        params![vault, person, epoch],
        |row| {
            Ok(VaultGrant {
                sender_id: row.get(0)?,
                recipient_key: row.get(1)?,
                sealed: row.get(2)?,
            })
        },
    )
    .optional()
}

/// What a person may do in a vault: nothing (`None`), read, or also write
/// (`Some(true)`). Nothing without a grant of the current epoch, and nothing
/// for somebody who neither manages the subject nor shares a household with
/// them any more.
pub(crate) fn access(
    conn: &Connection,
    vault: &str,
    person: &str,
) -> rusqlite::Result<Option<bool>> {
    let Some((subject, epoch)) = vault_row(conn, vault)? else {
        return Ok(None);
    };
    if grant_of(conn, vault, person, epoch)?.is_none() {
        return Ok(None);
    }
    let manages = manages(conn, &subject, person)?;
    if manages || shares_household(conn, &subject, person)? {
        Ok(Some(manages))
    } else {
        Ok(None)
    }
}

// --- the listing ------------------------------------------------------------

/// A vault as `caller` sees it, or `None` if they may not know of it: they
/// hold a grant of the current epoch and are still in the subject's circle,
/// or they manage the subject.
fn view(
    conn: &Connection,
    vault: &str,
    subject: &str,
    epoch: u32,
    caller: &str,
) -> rusqlite::Result<Option<Vault>> {
    let manages = manages(conn, subject, caller)?;
    let grant = grant_of(conn, vault, caller, epoch)?;
    if !manages && (grant.is_none() || !shares_household(conn, subject, caller)?) {
        return Ok(None);
    }
    let previous = conn
        .prepare("SELECT epoch, sealed FROM vault_previous WHERE vault_id = ?1 ORDER BY epoch")?
        .query_map([vault], |row| {
            Ok(PreviousKey {
                epoch: row.get(0)?,
                sealed: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let holders = if manages {
        conn.prepare(
            "SELECT person_id, recipient_key FROM vault_grants
             WHERE vault_id = ?1 ORDER BY created_at, person_id",
        )?
        .query_map([vault], |row| {
            Ok(Holder {
                person_id: row.get(0)?,
                recipient_key: row.get(1)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?
    } else {
        Vec::new()
    };
    Ok(Some(Vault {
        id: vault.to_owned(),
        person_id: subject.to_owned(),
        epoch,
        previous,
        grant,
        holders,
        may_write: manages,
    }))
}

fn vaults_of(conn: &Connection, caller: &str) -> rusqlite::Result<Vec<Vault>> {
    // Everything that could be visible; `view` decides.
    let candidates = conn
        .prepare(
            "SELECT id, person_id, epoch FROM vaults
             WHERE person_id = ?1
                OR id IN (SELECT vault_id FROM vault_grants WHERE person_id = ?1)
                OR person_id IN (SELECT o.person_id FROM members m JOIN members o
                                 ON o.household_id = m.household_id WHERE m.person_id = ?1)
             ORDER BY created_at, id",
        )?
        .query_map([caller], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u32>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut vaults = Vec::new();
    for (id, subject, epoch) in candidates {
        vaults.extend(view(conn, &id, &subject, epoch, caller)?);
    }
    Ok(vaults)
}

/// `GET /v1/vaults`: the vaults the person holds a grant to, or manages.
pub async fn list(State(state): State<AppState>, caller: Caller) -> Result<Json<Vaults>, ApiError> {
    let person = caller.person.id;
    let vaults = state.db.call(move |conn| vaults_of(conn, &person)).await?;
    Ok(Json(Vaults { vaults }))
}

// --- grants -----------------------------------------------------------------

/// A grant that passed its checks, in the form the database keeps it.
struct Checked<'a> {
    grant: &'a NewGrant,
    key: String,
}

/// Checks a grant for a vault of `subject`: the box has its shape, the
/// recipient shares a household with the subject, and the key it was sealed
/// to is the recipient's current one.
fn check_grant<'a>(conn: &Connection, subject: &str, grant: &'a NewGrant) -> Outcome<Checked<'a>> {
    let (Some(key), true) = (
        canonical_key(&grant.recipient_key),
        sealed_shape(&grant.sealed, |len| len == GRANT_BYTES),
    ) else {
        return Ok(Err(bad_request(
            "invalid_grant",
            "a grant is not in its format",
        )));
    };
    if !shares_household(conn, subject, &grant.person_id)? {
        return Ok(Err(bad_request(
            "invalid_recipient",
            "a grant goes to somebody in the person's household",
        )));
    }
    let current: Option<String> = conn
        .query_row(
            "SELECT public_key FROM identity_keys WHERE person_id = ?1",
            [&grant.person_id],
            |row| row.get(0),
        )
        .optional()?;
    if current.as_deref() != Some(key.as_str()) {
        return Ok(Err(conflict(
            "key_changed",
            "the recipient has other keys than the grant was sealed to",
        )));
    }
    Ok(Ok(Checked { grant, key }))
}

/// Checks a whole set of grants: each one, and no person twice.
fn check_grants<'a>(
    conn: &Connection,
    subject: &str,
    grants: &'a [NewGrant],
) -> Outcome<Vec<Checked<'a>>> {
    let mut checked: Vec<Checked> = Vec::with_capacity(grants.len());
    for grant in grants {
        if checked.iter().any(|c| c.grant.person_id == grant.person_id) {
            return Ok(Err(bad_request(
                "invalid_grant",
                "a person has one grant per vault",
            )));
        }
        match check_grant(conn, subject, grant)? {
            Ok(one) => checked.push(one),
            Err(error) => return Ok(Err(error)),
        }
    }
    Ok(Ok(checked))
}

fn put_grant(
    conn: &Connection,
    vault: &str,
    epoch: u32,
    sender: &str,
    grant: &Checked,
    now: i64,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO vault_grants
             (vault_id, person_id, epoch, sender_id, recipient_key, sealed, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(vault_id, person_id) DO UPDATE SET
             epoch = excluded.epoch, sender_id = excluded.sender_id,
             recipient_key = excluded.recipient_key, sealed = excluded.sealed,
             created_at = excluded.created_at",
        params![
            vault,
            grant.grant.person_id,
            epoch,
            sender,
            grant.key,
            grant.grant.sealed,
            now
        ],
    )?;
    Ok(())
}

fn has_keys(conn: &Connection, person: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM identity_keys WHERE person_id = ?1)",
        [person],
        |row| row.get(0),
    )
}

/// `POST /v1/vaults`: a manager makes a batch of vaults for the subject, each
/// with the grants that open it.
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewVaults>,
) -> Result<(StatusCode, Json<Vaults>), ApiError> {
    if new.vaults.is_empty() || new.vaults.iter().any(|v| !lower_hex(&v.id, ID_CHARS)) {
        return Err(bad_request(
            "invalid_vault",
            "a vault's id is 32 lowercase hex characters",
        ));
    }
    if new.vaults.iter().any(|v| v.grants.is_empty()) {
        return Err(bad_request("invalid_grant", "a vault needs a grant"));
    }
    let now = state.clock.now();
    let person = caller.person.id;
    let origin = caller.grant_id;
    let ids: Vec<String> = new.vaults.iter().map(|v| v.id.clone()).collect();
    let made = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            if !manages(&tx, &new.person_id, &person)? {
                return Ok(Err(not_found("person")));
            }
            let have: i64 = tx.query_row(
                "SELECT count(*) FROM vaults WHERE person_id = ?1",
                [&new.person_id],
                |row| row.get(0),
            )?;
            if have != i64::from(new.known) {
                return Ok(Err(conflict(
                    "vaults_exist",
                    "the person has other vaults than the caller knows",
                )));
            }
            if have as usize + new.vaults.len() > MAX_VAULTS_PER_PERSON {
                return Ok(Err(bad_request("too_many_vaults", "a person has at most 8 vaults")));
            }
            if !has_keys(&tx, &person)? {
                return Ok(Err(conflict("no_keys", "make your keys first")));
            }
            for vault in &new.vaults {
                let added = tx.execute(
                    "INSERT OR IGNORE INTO vaults (id, person_id, epoch, created_at) VALUES (?1, ?2, 1, ?3)",
                    params![vault.id, new.person_id, now],
                )?;
                if added == 0 {
                    return Ok(Err(conflict("vaults_exist", "a vault with this id exists")));
                }
                let checked = match check_grants(&tx, &new.person_id, &vault.grants)? {
                    Ok(checked) => checked,
                    Err(error) => return Ok(Err(error)),
                };
                for grant in &checked {
                    put_grant(&tx, &vault.id, 1, &person, grant, now)?;
                }
            }
            let mut vaults = Vec::new();
            for vault in &new.vaults {
                vaults.extend(view(&tx, &vault.id, &new.person_id, 1, &person)?);
            }
            tx.commit()?;
            Ok(Ok(vaults))
        })
        .await??;
    for id in &ids {
        state.live.changed(id, &origin);
    }
    Ok((StatusCode::CREATED, Json(Vaults { vaults: made })))
}

/// `POST /v1/vaults/{id}/grants`: adds or replaces one grant. A manager who
/// holds the key hands it to anybody in the circle; any holder may re-seal
/// the key to themself.
pub async fn add_grant(
    State(state): State<AppState>,
    caller: Caller,
    Path(vault): Path<String>,
    Json(new): Json<AddGrant>,
) -> Result<Json<Vault>, ApiError> {
    let now = state.clock.now();
    let person = caller.person.id;
    let origin = caller.grant_id;
    let id = vault.clone();
    let seen = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let Some(may_write) = access(&tx, &vault, &person)? else {
                return Ok(Err(not_found("vault")));
            };
            let Some((subject, epoch)) = vault_row(&tx, &vault)? else {
                return Ok(Err(not_found("vault")));
            };
            if !may_write && new.grant.person_id != person {
                return Ok(Err(forbidden(
                    "only a manager gives a key to somebody else",
                )));
            }
            if new.epoch != epoch {
                return Ok(Err(conflict("epoch", "the vault is at another epoch")));
            }
            let checked = match check_grant(&tx, &subject, &new.grant)? {
                Ok(checked) => checked,
                Err(error) => return Ok(Err(error)),
            };
            put_grant(&tx, &vault, epoch, &person, &checked, now)?;
            let seen = view(&tx, &vault, &subject, epoch, &person)?;
            tx.commit()?;
            Ok(Ok(seen))
        })
        .await??;
    state.live.changed(&id, &origin);
    seen.map(Json).ok_or_else(ApiError::internal)
}

/// `POST /v1/vaults/{id}/rotate`: a manager who holds the key makes the next
/// epoch. All grants are replaced in one step, so that whoever is left out
/// has no key to it.
pub async fn rotate(
    State(state): State<AppState>,
    caller: Caller,
    Path(vault): Path<String>,
    Json(new): Json<RotateVault>,
) -> Result<Json<Vault>, ApiError> {
    if !sealed_shape(&new.previous, |len| len == BOX_BYTES) {
        return Err(bad_request(
            "invalid_vault",
            "the box of the previous key is not in its format",
        ));
    }
    let now = state.clock.now();
    let person = caller.person.id;
    let origin = caller.grant_id;
    let id = vault.clone();
    let seen = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let Some(may_write) = access(&tx, &vault, &person)? else {
                return Ok(Err(not_found("vault")));
            };
            let Some((subject, epoch)) = vault_row(&tx, &vault)? else {
                return Ok(Err(not_found("vault")));
            };
            if !may_write {
                return Ok(Err(forbidden("only a manager changes a vault's key")));
            }
            if epoch.checked_add(1) != Some(new.epoch) {
                return Ok(Err(conflict("epoch", "the vault is at another epoch")));
            }
            if !new.grants.iter().any(|g| g.person_id == person) {
                return Ok(Err(bad_request(
                    "invalid_grant",
                    "the caller keeps a grant of the new epoch",
                )));
            }
            let checked = match check_grants(&tx, &subject, &new.grants)? {
                Ok(checked) => checked,
                Err(error) => return Ok(Err(error)),
            };
            tx.execute("DELETE FROM vault_grants WHERE vault_id = ?1", [&vault])?;
            tx.execute(
                "INSERT INTO vault_previous (vault_id, epoch, sealed) VALUES (?1, ?2, ?3)",
                params![vault, new.epoch, new.previous],
            )?;
            tx.execute(
                "UPDATE vaults SET epoch = ?2 WHERE id = ?1",
                params![vault, new.epoch],
            )?;
            for grant in &checked {
                put_grant(&tx, &vault, new.epoch, &person, grant, now)?;
            }
            let seen = view(&tx, &vault, &subject, new.epoch, &person)?;
            tx.commit()?;
            Ok(Ok(seen))
        })
        .await??;
    state.live.changed(&id, &origin);
    seen.map(Json).ok_or_else(ApiError::internal)
}

/// `DELETE /v1/vaults/{id}`: a manager erases the vault and everything in it.
pub async fn remove(
    State(state): State<AppState>,
    caller: Caller,
    Path(vault): Path<String>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    let origin = caller.grant_id;
    let id = vault.clone();
    let removed = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let allowed = match vault_row(&tx, &vault)? {
                Some((subject, _)) => manages(&tx, &subject, &person)?,
                None => false,
            };
            if allowed {
                tx.execute("DELETE FROM vaults WHERE id = ?1", [&vault])?;
            }
            tx.commit()?;
            Ok(allowed)
        })
        .await?;
    if !removed {
        return Err(not_found("vault"));
    }
    state.live.changed(&id, &origin);
    Ok(StatusCode::NO_CONTENT)
}

// --- records ----------------------------------------------------------------

fn not_sealed(reason: &str) -> ApiError {
    bad_request("not_sealed", reason)
}

/// Whether an operation could be a device's sealed record, for a vault that
/// is at `epoch`. The server cannot tell more.
fn check_sealed(op: &Op, epoch: u32) -> Result<(), ApiError> {
    if !lower_hex(&op.record, ID_CHARS) {
        return Err(not_sealed("a record's id is 32 lowercase hex characters"));
    }
    let Change::Set { field, value } = &op.change else {
        return Ok(());
    };
    if *field != format!("{:016x}", op.stamp.device) {
        return Err(not_sealed("a field is the writing device's slot"));
    }
    let sealed = match value {
        Value::String(text) => URL_SAFE_NO_PAD.decode(text).ok(),
        _ => None,
    };
    match sealed.as_deref().and_then(looks_like_entry) {
        Some(at) if (1..=epoch).contains(&at) => Ok(()),
        _ => Err(not_sealed("a value is a sealed entry of this vault")),
    }
}

/// What a sync of a vault answers with: the operations after the cursor, and
/// whether this request stored anything new.
pub(crate) type Synced = (Vec<(i64, String)>, bool);

/// `POST /v1/sync` for a vault, in the transaction `tx`. `ops` come with the
/// text that is stored for each, and have passed the checks every operation
/// passes.
///
/// A slot is one device's field of a record. A newer write of a slot
/// replaces the older one, and a deletion removes every older slot, so the
/// vault keeps the current slot of each device and the deletions, not every
/// version. An operation that something at least as new covers is taken and
/// not stored.
pub(crate) fn sync(
    tx: &Transaction,
    vault: &str,
    person: &str,
    cursor: i64,
    ops: &[(Op, String)],
) -> Outcome<Synced> {
    let Some(may_write) = access(tx, vault, person)? else {
        return Ok(Err(not_found("space")));
    };
    if !ops.is_empty() && !may_write {
        return Ok(Err(forbidden("only a manager writes to a vault")));
    }
    let (epoch, mut next, held): (u32, i64, i64) = tx.query_row(
        "SELECT epoch, next_seq, bytes FROM vaults WHERE id = ?1",
        [vault],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    for (op, _) in ops {
        if let Err(error) = check_sealed(op, epoch) {
            return Ok(Err(error));
        }
    }
    let mut bytes = held;
    let mut stored = false;
    for (op, body) in ops {
        let field = match &op.change {
            Change::Set { field, .. } => field.as_str(),
            Change::Delete => "",
        };
        let stamp = op.stamp.to_string();
        let covered: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM vault_ops WHERE vault_id = ?1 AND record = ?2
                            AND (field = ?3 OR field = '') AND stamp >= ?4)",
            params![vault, op.record, field, stamp],
            |row| row.get(0),
        )?;
        if covered {
            continue;
        }
        let added = tx.execute(
            "INSERT OR IGNORE INTO vault_ops (vault_id, seq, record, field, stamp, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![vault, next, op.record, field, stamp, body],
        )?;
        if added == 0 {
            continue;
        }
        next += 1;
        bytes += body.len() as i64;
        stored = true;
        let older = "vault_id = ?1 AND record = ?2 AND stamp < ?3 AND (?4 = '' OR field = ?4)";
        let freed: i64 = tx.query_row(
            &format!(
                "SELECT COALESCE(SUM(length(CAST(body AS BLOB))), 0) FROM vault_ops WHERE {older}"
            ),
            params![vault, op.record, stamp, field],
            |row| row.get(0),
        )?;
        tx.execute(
            &format!("DELETE FROM vault_ops WHERE {older}"),
            params![vault, op.record, stamp, field],
        )?;
        bytes -= freed;
    }
    if bytes > held && bytes as u64 > MAX_VAULT_BYTES {
        // Dropping the transaction takes the whole request back.
        return Ok(Err(ApiError::new(
            StatusCode::INSUFFICIENT_STORAGE,
            "vault_full",
            "the vault is full; delete something",
        )));
    }
    tx.execute(
        "UPDATE vaults SET next_seq = ?2, bytes = ?3 WHERE id = ?1",
        params![vault, next, bytes],
    )?;
    let rows = tx
        .prepare("SELECT seq, body FROM vault_ops WHERE vault_id = ?1 AND seq > ?2 ORDER BY seq LIMIT ?3")?
        .query_map(params![vault, cursor, MAX_OPS as i64 + 1], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Ok((rows, stored)))
}
