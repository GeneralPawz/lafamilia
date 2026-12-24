//! Vaults of sealed health records: who may reach one, and what the server
//! does with what arrives.
//!
//! A vault belongs to a person, the subject. The server cannot tell what is
//! in it or what area it is for (docs/health-vaults.md, sections 1, 2 and 4).
//! Who looks after a vault and who reads it is written in its signed rosters,
//! one per key epoch, and the server enforces what they say: it checks the
//! chain, who may sign and who is given the key, and stores the grants as
//! they come. It also checks who may write, that what arrives has the shape
//! of a sealed entry, and how much is stored. A person's role counts only
//! when the first vaults are made and when a keeper is added; a later change
//! of role takes nothing away.
//!
//! A vault the asking person may not know about is answered like one that
//! does not exist.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    AdvanceVault, MAX_VAULT_BYTES, MAX_VAULT_EPOCHS, MAX_VAULTS_PER_PERSON, NewGrant, NewVaults,
    Vault, VaultEpoch, Vaults,
};
use lafamilia_crypto::{Roster, looks_like_entry, read_chain};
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

/// Whether `person` may be named a keeper of the vaults of `subject`: for a
/// child, the admins and adults of a household the child is in; for
/// everybody else, the person themself. Being the server's administrator
/// gives nothing. It is asked when a person's first vaults are made and when
/// a keeper is added, never about vaults that already have keepers.
pub(crate) fn may_keep(conn: &Connection, subject: &str, person: &str) -> rusqlite::Result<bool> {
    let child: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM members WHERE person_id = ?1 AND role = 'child')",
        [subject],
        |row| row.get(0),
    )?;
    if !child {
        return Ok(person == subject);
    }
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM members c JOIN members g ON g.household_id = c.household_id
                        WHERE c.person_id = ?1 AND c.role = 'child'
                          AND g.person_id = ?2 AND g.role IN ('admin', 'adult'))",
        [subject, person],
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

/// What a person may do in a vault: nothing (`None`), read, or also write
/// (`Some(true)`). Nothing without a place among the holders of the newest
/// epoch, which the roster decided, and nothing for somebody who is neither
/// the subject nor shares a household with them any more.
pub(crate) fn access(
    conn: &Connection,
    vault: &str,
    person: &str,
) -> rusqlite::Result<Option<bool>> {
    let Some((subject, _)) = vault_row(conn, vault)? else {
        return Ok(None);
    };
    let manages: Option<bool> = conn
        .query_row(
            "SELECT manages FROM vault_holders WHERE vault_id = ?1 AND person_id = ?2",
            params![vault, person],
            |row| row.get(0),
        )
        .optional()?;
    match manages {
        Some(manages) if shares_household(conn, &subject, person)? => Ok(Some(manages)),
        _ => Ok(None),
    }
}

// --- the listing ------------------------------------------------------------

/// The signed rosters of a vault, from epoch 1 on.
fn epochs_of(conn: &Connection, vault: &str) -> rusqlite::Result<Vec<VaultEpoch>> {
    conn.prepare(
        "SELECT roster, signature, previous FROM vault_epochs WHERE vault_id = ?1 ORDER BY epoch",
    )?
    .query_map([vault], |row| {
        Ok(VaultEpoch {
            roster: row.get(0)?,
            signature: row.get(1)?,
            previous: row.get(2)?,
        })
    })?
    .collect()
}

fn vaults_of(conn: &Connection, caller: &str) -> rusqlite::Result<Vec<Vault>> {
    let candidates = conn
        .prepare(
            "SELECT v.id, v.person_id, h.sealed FROM vaults v
             JOIN vault_holders h ON h.vault_id = v.id AND h.person_id = ?1
             ORDER BY v.created_at, v.id",
        )?
        .query_map([caller], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut vaults = Vec::new();
    for (id, subject, grant) in candidates {
        if access(conn, &id, caller)?.is_none() {
            continue;
        }
        vaults.push(Vault {
            epochs: epochs_of(conn, &id)?,
            id,
            person_id: subject,
            grant: Some(grant),
        });
    }
    Ok(vaults)
}

/// `GET /v1/vaults`: the vaults the person holds a place in.
pub async fn list(State(state): State<AppState>, caller: Caller) -> Result<Json<Vaults>, ApiError> {
    let person = caller.person.id;
    let vaults = state.db.call(move |conn| vaults_of(conn, &person)).await?;
    Ok(Json(Vaults { vaults }))
}

// --- rosters ----------------------------------------------------------------

/// Checks what makes a vault's next epochs acceptable, and gives the holders
/// of the last one. `stored` are the epochs the server has, `new` follow.
/// The first failure is answered, in this order: too many epochs; a chain
/// that does not verify or is for another vault or subject; boxes of the
/// previous key; a caller who does not keep the vault in the last roster; a
/// keeper the roles do not allow; grants that are not the given members';
/// recipients outside the subject's circle; keys that are not the roster's.
fn check_epochs<'a>(
    conn: &Connection,
    vault: &str,
    subject: &str,
    caller: &str,
    stored: &[VaultEpoch],
    new: &[VaultEpoch],
    grants: &'a [NewGrant],
) -> Outcome<Vec<Holder<'a>>> {
    if stored.len() + new.len() > MAX_VAULT_EPOCHS {
        return Ok(Err(bad_request(
            "too_many_epochs",
            "a vault has at most 500 epochs",
        )));
    }
    let invalid_roster = || bad_request("invalid_roster", "the rosters are not a valid chain");
    let links = stored.iter().chain(new);
    let Ok(chain) = read_chain(links.map(|e| (e.roster.as_str(), e.signature.as_str()))) else {
        return Ok(Err(invalid_roster()));
    };
    if new.is_empty()
        || chain
            .rosters
            .iter()
            .any(|r| r.vault != vault || r.subject != subject)
    {
        return Ok(Err(invalid_roster()));
    }
    for (index, epoch) in stored.iter().chain(new).enumerate() {
        let fits = match &epoch.previous {
            None => index == 0,
            Some(sealed) => index > 0 && sealed_shape(sealed, |len| len == BOX_BYTES),
        };
        if !fits {
            return Ok(Err(bad_request(
                "invalid_vault",
                "the box of the previous key is missing or not in its format",
            )));
        }
    }
    let last = chain
        .rosters
        .last()
        .ok_or(rusqlite::Error::QueryReturnedNoRows)?;
    match last.member(caller) {
        Some(me) if me.manages && me.given => {}
        _ => {
            return Ok(Err(bad_request(
                "invalid_roster",
                "the caller keeps the vault in its newest roster",
            )));
        }
    }
    // Who is new among the keepers of each roster that arrives. A vault made
    // again with the chain its keeper holds is judged by its last roster
    // alone: the earlier ones were allowed when they were made.
    let again = stored.is_empty() && new.len() > 1;
    let before = if again {
        chain.rosters.len() - 1
    } else {
        chain.rosters.len() - new.len()
    };
    for index in before..chain.rosters.len() {
        let earlier = index
            .checked_sub(1)
            .filter(|_| !again)
            .map(|i| &chain.rosters[i]);
        for member in chain.rosters[index].members.iter().filter(|m| m.manages) {
            let kept = earlier
                .and_then(|r| r.member(&member.person))
                .is_some_and(|m| m.manages);
            if !kept && !may_keep(conn, subject, &member.person)? {
                return Ok(Err(bad_request(
                    "invalid_keeper",
                    "this person may not look after this person's vaults",
                )));
            }
        }
    }
    check_grants(conn, subject, last, grants)
}

/// A person who holds the key of the newest epoch.
struct Holder<'a> {
    person: &'a str,
    manages: bool,
    sealed: &'a str,
}

fn check_grants<'a>(
    conn: &Connection,
    subject: &str,
    last: &Roster,
    grants: &'a [NewGrant],
) -> Outcome<Vec<Holder<'a>>> {
    let invalid = || bad_request("invalid_grant", "the grants are those of the given members");
    let given: Vec<_> = last.members.iter().filter(|m| m.given).collect();
    if grants.len() != given.len()
        || grants.iter().enumerate().any(|(i, g)| {
            grants[..i].iter().any(|o| o.person_id == g.person_id)
                || !sealed_shape(&g.sealed, |len| len == GRANT_BYTES)
        })
    {
        return Ok(Err(invalid()));
    }
    let mut holders = Vec::with_capacity(grants.len());
    for grant in grants {
        let Some(member) = given.iter().find(|m| m.person == grant.person_id) else {
            return Ok(Err(invalid()));
        };
        holders.push((member, grant));
    }
    for (member, _) in &holders {
        if !shares_household(conn, subject, &member.person)? {
            return Ok(Err(bad_request(
                "invalid_recipient",
                "a grant goes to somebody in the person's household",
            )));
        }
    }
    for (member, _) in &holders {
        let current: Option<String> = conn
            .query_row(
                "SELECT public_key FROM identity_keys WHERE person_id = ?1",
                [&member.person],
                |row| row.get(0),
            )
            .optional()?;
        if current != canonical_key(&member.key) {
            return Ok(Err(conflict(
                "key_changed",
                "the recipient has other keys than the roster names",
            )));
        }
    }
    Ok(Ok(holders
        .into_iter()
        .map(|(member, grant)| Holder {
            person: &grant.person_id,
            manages: member.manages,
            sealed: &grant.sealed,
        })
        .collect()))
}

/// Stores epochs that passed [`check_epochs`] and makes `holders` the
/// people who hold the newest key.
fn store_epochs(
    tx: &Transaction,
    vault: &str,
    first: u32,
    new: &[VaultEpoch],
    holders: &[Holder],
) -> rusqlite::Result<()> {
    for (offset, epoch) in new.iter().enumerate() {
        tx.execute(
            "INSERT INTO vault_epochs (vault_id, epoch, roster, signature, previous)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                vault,
                first + offset as u32,
                epoch.roster,
                epoch.signature,
                epoch.previous
            ],
        )?;
    }
    tx.execute(
        "UPDATE vaults SET epoch = ?2 WHERE id = ?1",
        params![vault, first + new.len() as u32 - 1],
    )?;
    tx.execute("DELETE FROM vault_holders WHERE vault_id = ?1", [vault])?;
    for holder in holders {
        tx.execute(
            "INSERT INTO vault_holders (vault_id, person_id, manages, sealed)
             VALUES (?1, ?2, ?3, ?4)",
            params![vault, holder.person, holder.manages, holder.sealed],
        )?;
    }
    Ok(())
}

fn has_keys(conn: &Connection, person: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM identity_keys WHERE person_id = ?1)",
        [person],
        |row| row.get(0),
    )
}

/// `POST /v1/vaults`: a keeper makes a batch of vaults for the subject, each
/// with its rosters and the grants that open it. A vault is new, with one
/// roster, or made again after the server lost it, with the chain its keeper
/// holds.
///
/// The first vaults of a person are made by somebody the role rules allow to
/// keep them. Once the person has vaults, only somebody who keeps one of them
/// makes more; anybody else the roles would have allowed is told they exist.
/// Somebody who is not a child may always make their own: vaults of theirs
/// that they do not keep (a guardian made them while they were a child) do
/// not count.
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    Json(new): Json<NewVaults>,
) -> Result<StatusCode, ApiError> {
    if new.vaults.is_empty() || new.vaults.iter().any(|v| !lower_hex(&v.id, ID_CHARS)) {
        return Err(bad_request(
            "invalid_vault",
            "a vault's id is 32 lowercase hex characters",
        ));
    }
    if new
        .vaults
        .iter()
        .any(|v| v.grants.is_empty() || v.epochs.is_empty())
    {
        return Err(bad_request(
            "invalid_grant",
            "a vault needs a roster and a grant",
        ));
    }
    let now = state.clock.now();
    let person = caller.person.id;
    let origin = caller.grant_id;
    let ids: Vec<String> = new.vaults.iter().map(|v| v.id.clone()).collect();
    state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let child: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM members WHERE person_id = ?1 AND role = 'child')",
                [&new.person_id],
                |row| row.get(0),
            )?;
            let own = !child && new.person_id == person;
            // A vault that no keeper reaches any more counts for nothing: it
            // blocks nobody, and an admin may erase it.
            let kept_by = |who: &str| -> rusqlite::Result<i64> {
                tx.query_row(
                    &format!(
                        "SELECT count(*) FROM vaults v JOIN vault_holders h ON h.vault_id = v.id
                         WHERE v.person_id = ?1 AND h.person_id = ?2 AND h.manages = 1
                           AND NOT {STRANDED}"
                    ),
                    [&new.person_id, who],
                    |row| row.get(0),
                )
            };
            let all: i64 = tx.query_row(
                &format!(
                    "SELECT count(*) FROM vaults v WHERE v.person_id = ?1 AND NOT {STRANDED}"
                ),
                [&new.person_id],
                |row| row.get(0),
            )?;
            let held: i64 = tx.query_row(
                "SELECT count(*) FROM vaults WHERE person_id = ?1",
                [&new.person_id],
                |row| row.get(0),
            )?;
            let mine = kept_by(&person)?;
            // What the caller must know about: for one's own vaults, those
            // one keeps; for a child's, all of them.
            let have = if own { mine } else { all };
            if have == 0 || mine == 0 {
                if !may_keep(&tx, &new.person_id, &person)? {
                    return Ok(Err(not_found("person")));
                }
                if have > 0 {
                    return Ok(Err(conflict(
                        "vaults_exist",
                        "the person has vaults that somebody else keeps",
                    )));
                }
            }
            if have != i64::from(new.known) {
                return Ok(Err(conflict(
                    "vaults_exist",
                    "the person has other vaults than the caller knows",
                )));
            }
            if held as usize + new.vaults.len() > MAX_VAULTS_PER_PERSON {
                return Ok(Err(bad_request("too_many_vaults", "a person has at most 8 vaults")));
            }
            if !has_keys(&tx, &person)? {
                return Ok(Err(conflict("no_keys", "make your keys first")));
            }
            for vault in &new.vaults {
                // Only a vault of the person it was erased for: somebody
                // else's use of the id does not matter. One erased before
                // the server knew whose it was (empty) refuses everybody.
                let erased: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM erased_vaults
                      WHERE id = ?1 AND person_id IN (?2, ''))",
                    params![vault.id, new.person_id],
                    |row| row.get(0),
                )?;
                if erased {
                    return Ok(Err(conflict("erased", "this vault was erased")));
                }
                let added = tx.execute(
                    "INSERT OR IGNORE INTO vaults (id, person_id, epoch, created_at) VALUES (?1, ?2, 1, ?3)",
                    params![vault.id, new.person_id, now],
                )?;
                if added == 0 {
                    // Another person's vault holds the id: the caller makes
                    // theirs under a new one.
                    let taken = vault_row(&tx, &vault.id)?
                        .is_some_and(|(subject, _)| subject != new.person_id);
                    return Ok(Err(if taken {
                        conflict("vault_id_taken", "another person's vault has this id")
                    } else {
                        conflict("vaults_exist", "a vault with this id exists")
                    }));
                }
                let holders = match check_epochs(
                    &tx,
                    &vault.id,
                    &new.person_id,
                    &person,
                    &[],
                    &vault.epochs,
                    &vault.grants,
                )? {
                    Ok(holders) => holders,
                    Err(error) => return Ok(Err(error)),
                };
                // A new vault's roster is the caller's own.
                let signed_by_caller = vault.epochs.len() > 1
                    || Roster::parse(&vault.epochs[0].roster)
                        .is_ok_and(|roster| roster.signer == person);
                if !signed_by_caller {
                    return Ok(Err(bad_request(
                        "invalid_roster",
                        "the first roster is signed by the person making the vault",
                    )));
                }
                store_epochs(&tx, &vault.id, 1, &vault.epochs, &holders)?;
            }
            tx.commit()?;
            Ok(Ok(()))
        })
        .await??;
    for id in &ids {
        state.live.changed(id, &origin);
    }
    Ok(StatusCode::CREATED)
}

/// `POST /v1/vaults/{id}/epochs`: a keeper adds the next epochs of the vault.
/// Every change of who may open it is one: the new roster, its box of the
/// previous key, and the grants of everybody given the key. All of it happens
/// in one step, so that whoever is left out has no key to the new epoch.
pub async fn advance(
    State(state): State<AppState>,
    caller: Caller,
    Path(vault): Path<String>,
    Json(new): Json<AdvanceVault>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    let origin = caller.grant_id;
    let id = vault.clone();
    state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let Some(keeper) = access(&tx, &vault, &person)? else {
                return Ok(Err(not_found("vault")));
            };
            let Some((subject, epoch)) = vault_row(&tx, &vault)? else {
                return Ok(Err(not_found("vault")));
            };
            if !keeper {
                return Ok(Err(forbidden("only a keeper changes who opens a vault")));
            }
            if epoch.checked_add(1) != Some(new.epoch) {
                return Ok(Err(conflict("epoch", "the vault is at another epoch")));
            }
            let stored = epochs_of(&tx, &vault)?;
            let holders = match check_epochs(
                &tx,
                &vault,
                &subject,
                &person,
                &stored,
                &new.epochs,
                &new.grants,
            )? {
                Ok(holders) => holders,
                Err(error) => return Ok(Err(error)),
            };
            store_epochs(&tx, &vault, new.epoch, &new.epochs, &holders)?;
            tx.commit()?;
            Ok(Ok(()))
        })
        .await??;
    state.live.changed(&id, &origin);
    Ok(StatusCode::NO_CONTENT)
}

/// A condition on a vault `v`: no keeper who holds its key is the subject or
/// shares a household with them, so nobody reaches it any more.
const STRANDED: &str = "NOT EXISTS (
    SELECT 1 FROM vault_holders h
    WHERE h.vault_id = v.id AND h.manages = 1
      AND (h.person_id = v.person_id
           OR EXISTS (SELECT 1 FROM members x JOIN members y
                        ON y.household_id = x.household_id
                      WHERE x.person_id = h.person_id AND y.person_id = v.person_id)))";

/// `DELETE /v1/vaults/{id}`: a keeper erases the vault and everything in it.
/// So does an admin of a household of the subject, if no keeper reaches the
/// vault any more (an admin removed them and left the vaults): nobody else
/// could, and such a vault would block the child's other guardians. Its id
/// is remembered, so that it is not made again.
pub async fn remove(
    State(state): State<AppState>,
    caller: Caller,
    Path(vault): Path<String>,
) -> Result<StatusCode, ApiError> {
    let person = caller.person.id;
    let origin = caller.grant_id;
    let id = vault.clone();
    let now = state.clock.now();
    let removed = state
        .db
        .call(move |conn| {
            let tx = conn.transaction()?;
            let allowed = access(&tx, &vault, &person)? == Some(true)
                || tx.query_row(
                    &format!(
                        "SELECT EXISTS (SELECT 1 FROM vaults v
                          JOIN members s ON s.person_id = v.person_id
                          JOIN members a ON a.household_id = s.household_id
                         WHERE v.id = ?1 AND a.person_id = ?2 AND a.role = 'admin'
                           AND {STRANDED})"
                    ),
                    params![vault, person],
                    |row| row.get::<_, bool>(0),
                )?;
            if allowed {
                let subject = vault_row(&tx, &vault)?.map(|(subject, _)| subject);
                tx.execute("DELETE FROM vaults WHERE id = ?1", [&vault])?;
                if let Some(subject) = subject {
                    tx.execute(
                        "INSERT OR IGNORE INTO erased_vaults (id, person_id, erased_at) VALUES (?1, ?2, ?3)",
                        params![vault, subject, now],
                    )?;
                }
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

/// How many vaults have no keeper who holds the key and can reach it: the
/// subject, or somebody in a household with them. A removal that raises this
/// number would leave health entries that nobody can open.
pub(crate) fn vaults_left_behind(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row(
        &format!("SELECT count(*) FROM vaults v WHERE {STRANDED}"),
        [],
        |row| row.get(0),
    )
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
