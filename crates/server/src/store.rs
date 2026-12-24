//! Every query of the sign-in tables, in one place.
//!
//! Functions take the connection; the routes run them through [`crate::db::Db::call`].
//! Whatever must happen together happens in one transaction here.

use rusqlite::{Connection, OptionalExtension, params};

use crate::config::Sessions;
use crate::oidc::Identity;
use crate::secrets;

type Result<T> = std::result::Result<T, rusqlite::Error>;

/// At most this many sign-ins may be at a provider at once. Starting one
/// needs no credentials, so the table must not grow without bound.
pub const MAX_PENDING_LOGINS: i64 = 2_000;
/// How many unfinished sign-ins one source may have.
pub const MAX_PENDING_PER_SOURCE: i64 = 20;
/// How many unfinished sign-ins one network (an IPv6 /48, or the IPv4
/// address) may have: a /56 holds 256 sources, and a line must not be able
/// to fill the table with them.
pub const MAX_PENDING_PER_NETWORK: i64 = 60;
/// A sign-in at the provider must come back within this time.
pub const PENDING_SECONDS: i64 = 600;
/// An app must redeem its code within this time.
pub const CODE_SECONDS: i64 = 60;
/// The person at the phone must answer the consent page within this time.
pub const CONSENT_SECONDS: i64 = 300;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub instance_admin: bool,
}

// --- meta -------------------------------------------------------------------

pub fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

pub fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

pub fn meta_delete(conn: &Connection, key: &str) -> Result<()> {
    conn.execute("DELETE FROM meta WHERE key = ?1", [key])?;
    Ok(())
}

/// Names the server's data, so that a device can tell that it was restored
/// from a backup (see `SyncResponse::generation`). Made when first asked for.
pub fn generation(conn: &Connection) -> Result<String> {
    if let Some(known) = meta_get(conn, GENERATION)? {
        return Ok(known);
    }
    renew_generation(conn)
}

/// Gives the data a new name: a restore does, because what a device sent
/// since the backup is gone and sequence numbers may be used again.
pub fn renew_generation(conn: &Connection) -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system has no source of randomness");
    let name: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    meta_set(conn, GENERATION, &name)?;
    Ok(name)
}

const GENERATION: &str = "generation";

// --- people -----------------------------------------------------------------

fn person_from_row(row: &rusqlite::Row<'_>) -> Result<Person> {
    Ok(Person {
        id: row.get(0)?,
        name: row.get(1)?,
        email: row.get(2)?,
        instance_admin: row.get::<_, i64>(3)? != 0,
    })
}

pub fn person(conn: &Connection, id: &str) -> Result<Option<Person>> {
    conn.query_row(
        "SELECT id, name, email, instance_admin FROM people WHERE id = ?1",
        [id],
        person_from_row,
    )
    .optional()
}

/// The person behind an identity, made on their first sign-in. A person is
/// found by issuer and subject only; the name and email of a first sign-in
/// become their profile and are not overwritten by later ones.
pub fn person_for_identity(conn: &mut Connection, identity: &Identity, now: i64) -> Result<Person> {
    let tx = conn.transaction()?;
    let known: Option<String> = tx
        .query_row(
            "SELECT person_id FROM identities WHERE issuer = ?1 AND subject = ?2",
            [&identity.issuer, &identity.subject],
            |row| row.get(0),
        )
        .optional()?;
    let id = match known {
        Some(id) => {
            tx.execute(
                "UPDATE identities SET last_sign_in = ?3 WHERE issuer = ?1 AND subject = ?2",
                params![identity.issuer, identity.subject, now],
            )?;
            id
        }
        None => {
            let id = secrets::new_id();
            tx.execute(
                "INSERT INTO people (id, name, email, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![id, identity.name, identity.email, now],
            )?;
            tx.execute(
                "INSERT INTO identities (issuer, subject, person_id, created_at, last_sign_in)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![identity.issuer, identity.subject, id, now],
            )?;
            id
        }
    };
    let person = tx.query_row(
        "SELECT id, name, email, instance_admin FROM people WHERE id = ?1",
        [&id],
        person_from_row,
    )?;
    tx.commit()?;
    Ok(person)
}

pub fn any_admin(conn: &Connection) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM people WHERE instance_admin = 1)",
        [],
        |row| row.get::<_, i64>(0).map(|n| n != 0),
    )
}

// --- providers --------------------------------------------------------------

/// A provider as the database holds it: the secret still sealed.
#[derive(Debug, Clone)]
pub struct StoredProvider {
    pub id: String,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub sealed_secret: Option<Vec<u8>>,
    pub scopes: Vec<String>,
}

pub fn stored_providers(conn: &Connection) -> Result<Vec<StoredProvider>> {
    let mut statement = conn.prepare(
        "SELECT id, name, issuer, client_id, client_secret, scopes FROM providers ORDER BY created_at, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(StoredProvider {
            id: row.get(0)?,
            name: row.get(1)?,
            issuer: row.get(2)?,
            client_id: row.get(3)?,
            sealed_secret: row.get(4)?,
            scopes: row
                .get::<_, String>(5)?
                .split(' ')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    })?;
    rows.collect()
}

/// Adds a provider. `false` when one with this id exists already.
pub fn insert_provider(conn: &Connection, provider: &StoredProvider, now: i64) -> Result<bool> {
    let changed = conn.execute(
        "INSERT INTO providers (id, name, issuer, client_id, client_secret, scopes, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT (id) DO NOTHING",
        params![
            provider.id,
            provider.name,
            provider.issuer,
            provider.client_id,
            provider.sealed_secret,
            provider.scopes.join(" "),
            now
        ],
    )?;
    Ok(changed == 1)
}

// --- sign-ins at a provider -------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Purpose {
    /// An app signs a person in.
    App {
        client_id: String,
        redirect_uri: String,
        code_challenge: String,
        app_state: String,
    },
    /// The first administrator claims the server with the setup link.
    Claim { setup_digest: Vec<u8> },
}

#[derive(Debug, Clone)]
pub struct PendingLogin {
    pub state_digest: Vec<u8>,
    pub provider: String,
    pub nonce: String,
    pub pkce_verifier: String,
    pub browser_digest: Vec<u8>,
    pub purpose: Purpose,
    pub expires_at: i64,
}

/// What became of a sign-in that asked to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    Stored,
    /// Too many are waiting for everybody together and none could make room.
    Busy,
    /// This source has too many waiting; a place frees in this many seconds.
    SourceBusy {
        retry_after: i64,
    },
}

/// Remembers a sign-in that goes to the provider now, for the source and the
/// network whose digests are given. Counting the rows needs nothing else: a
/// row that finishes or expires is gone and no longer counts. The limits of
/// the source and of its network are checked first. When the table is full,
/// the oldest waiting row of the network that holds the most rows makes room,
/// so whoever fills the table loses their own rows and nobody else is shut
/// out.
pub fn insert_pending(
    conn: &mut Connection,
    login: &PendingLogin,
    source_digest: &[u8],
    network_digest: &[u8],
    now: i64,
) -> Result<Admission> {
    let tx = conn.transaction()?;
    tx.execute("DELETE FROM pending_logins WHERE expires_at < ?1", [now])?;
    let (from_source, soonest): (i64, Option<i64>) = tx.query_row(
        "SELECT count(*), min(expires_at) FROM pending_logins WHERE source_digest = ?1",
        [source_digest],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if from_source >= MAX_PENDING_PER_SOURCE {
        let retry_after = soonest.map_or(1, |at| (at - now + 1).max(1));
        return Ok(Admission::SourceBusy { retry_after });
    }
    let (from_network, soonest): (i64, Option<i64>) = tx.query_row(
        "SELECT count(*), min(expires_at) FROM pending_logins WHERE network_digest = ?1",
        [network_digest],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if from_network >= MAX_PENDING_PER_NETWORK {
        let retry_after = soonest.map_or(1, |at| (at - now + 1).max(1));
        return Ok(Admission::SourceBusy { retry_after });
    }
    let waiting: i64 = tx.query_row("SELECT count(*) FROM pending_logins", [], |row| row.get(0))?;
    if waiting >= MAX_PENDING_LOGINS {
        // A row from before the networks were told counts as its own.
        let evicted = tx.execute(
            "DELETE FROM pending_logins WHERE rowid = (
                 SELECT rowid FROM pending_logins
                 WHERE coalesce(network_digest, source_digest, state_digest) = (
                     SELECT coalesce(network_digest, source_digest, state_digest) AS net
                     FROM pending_logins GROUP BY net ORDER BY count(*) DESC LIMIT 1)
                 ORDER BY expires_at, rowid LIMIT 1)",
            [],
        )?;
        if evicted == 0 {
            return Ok(Admission::Busy);
        }
    }
    let (purpose, client_id, redirect_uri, code_challenge, app_state, setup_digest) = match &login
        .purpose
    {
        Purpose::App {
            client_id,
            redirect_uri,
            code_challenge,
            app_state,
        } => (
            "app",
            Some(client_id),
            Some(redirect_uri),
            Some(code_challenge),
            Some(app_state),
            None,
        ),
        Purpose::Claim { setup_digest } => ("claim", None, None, None, None, Some(setup_digest)),
    };
    tx.execute(
        "INSERT INTO pending_logins (state_digest, provider, nonce, pkce_verifier, browser_digest,
             purpose, client_id, redirect_uri, code_challenge, app_state, setup_digest, expires_at,
             source_digest, network_digest)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            login.state_digest,
            login.provider,
            login.nonce,
            login.pkce_verifier,
            login.browser_digest,
            purpose,
            client_id,
            redirect_uri,
            code_challenge,
            app_state,
            setup_digest,
            login.expires_at,
            source_digest,
            network_digest
        ],
    )?;
    tx.commit()?;
    Ok(Admission::Stored)
}

/// Takes a sign-in out, so its `state` works once. An expired one is gone.
pub fn take_pending(
    conn: &mut Connection,
    state_digest: &[u8],
    now: i64,
) -> Result<Option<PendingLogin>> {
    let tx = conn.transaction()?;
    let found = tx
        .query_row(
            "SELECT provider, nonce, pkce_verifier, browser_digest, purpose, client_id,
                    redirect_uri, code_challenge, app_state, setup_digest, expires_at
             FROM pending_logins WHERE state_digest = ?1",
            [state_digest],
            |row| {
                let purpose: String = row.get(4)?;
                let purpose = if purpose == "app" {
                    Purpose::App {
                        client_id: row.get(5)?,
                        redirect_uri: row.get(6)?,
                        code_challenge: row.get(7)?,
                        app_state: row.get(8)?,
                    }
                } else {
                    Purpose::Claim {
                        setup_digest: row.get(9)?,
                    }
                };
                Ok(PendingLogin {
                    state_digest: state_digest.to_vec(),
                    provider: row.get(0)?,
                    nonce: row.get(1)?,
                    pkce_verifier: row.get(2)?,
                    browser_digest: row.get(3)?,
                    purpose,
                    expires_at: row.get(10)?,
                })
            },
        )
        .optional()?;
    tx.execute(
        "DELETE FROM pending_logins WHERE state_digest = ?1",
        [state_digest],
    )?;
    tx.commit()?;
    Ok(found.filter(|login| login.expires_at >= now))
}

// --- consent ---------------------------------------------------------------

/// A sign-in for an app that the provider confirmed and that waits for the
/// person at the phone. No person is made, and no code issued, before then.
#[derive(Debug, Clone)]
pub struct ConsentRow {
    pub browser_digest: Vec<u8>,
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub app_state: String,
    pub identity: Identity,
    pub expires_at: i64,
}

pub fn insert_consent(
    conn: &Connection,
    token_digest: &[u8],
    consent: &ConsentRow,
    now: i64,
) -> Result<()> {
    conn.execute("DELETE FROM pending_consents WHERE expires_at < ?1", [now])?;
    conn.execute(
        "INSERT INTO pending_consents (token_digest, browser_digest, client_id, redirect_uri,
             code_challenge, app_state, issuer, subject, name, email, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            token_digest,
            consent.browser_digest,
            consent.client_id,
            consent.redirect_uri,
            consent.code_challenge,
            consent.app_state,
            consent.identity.issuer,
            consent.identity.subject,
            consent.identity.name,
            consent.identity.email,
            consent.expires_at
        ],
    )?;
    Ok(())
}

/// Takes a waiting consent out, so its token works once. An expired one is gone.
pub fn take_consent(
    conn: &mut Connection,
    token_digest: &[u8],
    now: i64,
) -> Result<Option<ConsentRow>> {
    let tx = conn.transaction()?;
    let found = tx
        .query_row(
            "SELECT browser_digest, client_id, redirect_uri, code_challenge, app_state, issuer,
                    subject, name, email, expires_at
             FROM pending_consents WHERE token_digest = ?1",
            [token_digest],
            |row| {
                Ok(ConsentRow {
                    browser_digest: row.get(0)?,
                    client_id: row.get(1)?,
                    redirect_uri: row.get(2)?,
                    code_challenge: row.get(3)?,
                    app_state: row.get(4)?,
                    identity: Identity {
                        issuer: row.get(5)?,
                        subject: row.get(6)?,
                        name: row.get(7)?,
                        email: row.get(8)?,
                    },
                    expires_at: row.get(9)?,
                })
            },
        )
        .optional()?;
    tx.execute(
        "DELETE FROM pending_consents WHERE token_digest = ?1",
        [token_digest],
    )?;
    tx.commit()?;
    Ok(found.filter(|consent| consent.expires_at >= now))
}

// --- codes ------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct CodeRow {
    pub client_id: String,
    pub redirect_uri: String,
    pub code_challenge: String,
    pub person_id: String,
    pub expires_at: i64,
}

pub fn insert_code(conn: &Connection, digest: &[u8], code: &CodeRow, now: i64) -> Result<()> {
    // A spent code is kept a while longer, so that presenting it again is
    // recognised for what it is.
    conn.execute(
        "DELETE FROM auth_codes WHERE expires_at < ?1",
        [now - PENDING_SECONDS],
    )?;
    conn.execute(
        "INSERT INTO auth_codes (digest, client_id, redirect_uri, code_challenge, person_id, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![digest, code.client_id, code.redirect_uri, code.code_challenge, code.person_id, code.expires_at],
    )?;
    Ok(())
}

#[derive(Debug)]
pub enum CodeOutcome {
    /// The code exists and was not used before. It is spent now, whatever the
    /// caller finds wrong with the rest of the request.
    Fresh(CodeRow),
    /// The code was used before. The grant it produced, if any, is ended.
    Replayed,
    Unknown,
}

pub fn spend_code(conn: &mut Connection, digest: &[u8]) -> Result<CodeOutcome> {
    let tx = conn.transaction()?;
    let found = tx
        .query_row(
            "SELECT client_id, redirect_uri, code_challenge, person_id, expires_at, spent, grant_id
             FROM auth_codes WHERE digest = ?1",
            [digest],
            |row| {
                Ok((
                    CodeRow {
                        client_id: row.get(0)?,
                        redirect_uri: row.get(1)?,
                        code_challenge: row.get(2)?,
                        person_id: row.get(3)?,
                        expires_at: row.get(4)?,
                    },
                    row.get::<_, i64>(5)? != 0,
                    row.get::<_, Option<String>>(6)?,
                ))
            },
        )
        .optional()?;
    let outcome = match found {
        None => CodeOutcome::Unknown,
        Some((_, true, grant)) => {
            if let Some(grant) = grant {
                tx.execute("DELETE FROM grants WHERE id = ?1", [grant])?;
            }
            // The first use may not have made its grant yet. Mark the code,
            // so that it never does.
            tx.execute(
                "UPDATE auth_codes SET spent = 2 WHERE digest = ?1",
                [digest],
            )?;
            CodeOutcome::Replayed
        }
        Some((row, false, _)) => {
            tx.execute(
                "UPDATE auth_codes SET spent = 1 WHERE digest = ?1",
                [digest],
            )?;
            CodeOutcome::Fresh(row)
        }
    };
    tx.commit()?;
    Ok(outcome)
}

// --- grants -----------------------------------------------------------------

/// Digests of the tokens a grant gets, and when the access token ends.
pub struct NewTokens {
    pub refresh_digest: Vec<u8>,
    pub access_digest: Vec<u8>,
}

/// When a grant ends: a fixed time after sign-in, or after it lay unused.
fn grant_end(created_at: i64, last_used: i64, sessions: &Sessions) -> i64 {
    (created_at + sessions.max_seconds).min(last_used + sessions.idle_seconds)
}

/// Makes the grant of a redeemed code and returns the seconds its access
/// token lasts.
pub fn create_grant(
    conn: &mut Connection,
    code_digest: &[u8],
    code: &CodeRow,
    tokens: &NewTokens,
    now: i64,
    sessions: &Sessions,
) -> Result<Option<i64>> {
    let tx = conn.transaction()?;
    let id = secrets::new_id();
    let expires = now + sessions.access_seconds.min(sessions.max_seconds);
    // The code buys one grant, and none once it was presented a second time.
    let bought = tx.execute(
        "UPDATE auth_codes SET grant_id = ?2 WHERE digest = ?1 AND spent = 1 AND grant_id IS NULL",
        params![code_digest, id],
    )?;
    if bought == 0 {
        return Ok(None);
    }
    tx.execute(
        "INSERT INTO grants (id, person_id, client_id, created_at, last_used, refresh_digest,
             rotated_at, access_digest, access_expires)
         VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?4, ?6, ?7)",
        params![
            id,
            code.person_id,
            code.client_id,
            now,
            tokens.refresh_digest,
            tokens.access_digest,
            expires
        ],
    )?;
    tx.commit()?;
    Ok(Some(expires - now))
}

#[derive(Debug, PartialEq, Eq)]
pub enum RefreshOutcome {
    /// New tokens are in place; the access token lasts this many seconds.
    Rotated {
        expires_in: i64,
    },
    /// The token was replaced before. Its grant is ended: either the app
    /// kept an old token or somebody else has a copy.
    Reused,
    /// The grant has run out.
    Ended,
    /// The token belongs to another app. Nothing changes.
    WrongClient,
    Unknown,
}

/// Replaces a grant's tokens when its current refresh token is presented.
pub fn rotate_refresh(
    conn: &mut Connection,
    presented: &[u8],
    client_id: &str,
    tokens: &NewTokens,
    now: i64,
    sessions: &Sessions,
) -> Result<RefreshOutcome> {
    struct Grant {
        id: String,
        client_id: String,
        created_at: i64,
        last_used: i64,
        refresh_digest: Vec<u8>,
        previous_digest: Option<Vec<u8>>,
        rotated_at: i64,
    }
    let tx = conn.transaction()?;
    let grant = tx
        .query_row(
            "SELECT id, client_id, created_at, last_used, refresh_digest, previous_digest, rotated_at
             FROM grants WHERE refresh_digest = ?1 OR previous_digest = ?1",
            [presented],
            |row| {
                Ok(Grant {
                    id: row.get(0)?,
                    client_id: row.get(1)?,
                    created_at: row.get(2)?,
                    last_used: row.get(3)?,
                    refresh_digest: row.get(4)?,
                    previous_digest: row.get(5)?,
                    rotated_at: row.get(6)?,
                })
            },
        )
        .optional()?;

    let Some(grant) = grant else {
        // A token that was replaced long ago still names its grant.
        let retired: Option<String> = tx
            .query_row(
                "SELECT grant_id FROM retired_refresh WHERE digest = ?1",
                [presented],
                |row| row.get(0),
            )
            .optional()?;
        let outcome = match retired {
            Some(id) => {
                tx.execute("DELETE FROM grants WHERE id = ?1", [id])?;
                RefreshOutcome::Reused
            }
            None => RefreshOutcome::Unknown,
        };
        tx.commit()?;
        return Ok(outcome);
    };

    if grant.client_id != client_id {
        return Ok(RefreshOutcome::WrongClient);
    }
    let end = grant_end(grant.created_at, grant.last_used, sessions);
    if now >= end {
        tx.execute("DELETE FROM grants WHERE id = ?1", [&grant.id])?;
        tx.commit()?;
        return Ok(RefreshOutcome::Ended);
    }
    let end = grant_end(grant.created_at, now, sessions);
    let expires = (now + sessions.access_seconds).min(end);

    if grant.refresh_digest == presented {
        // The usual case. The token before the presented one can never be
        // right again.
        if let Some(older) = &grant.previous_digest {
            tx.execute(
                "INSERT OR IGNORE INTO retired_refresh (digest, grant_id) VALUES (?1, ?2)",
                params![older, grant.id],
            )?;
        }
        tx.execute(
            "UPDATE grants SET previous_digest = refresh_digest, refresh_digest = ?2, rotated_at = ?3,
                 access_digest = ?4, access_expires = ?5, last_used = ?3
             WHERE id = ?1",
            params![grant.id, tokens.refresh_digest, now, tokens.access_digest, expires],
        )?;
    } else if now - grant.rotated_at <= sessions.refresh_leeway_seconds {
        // The token replaced a moment ago comes again: the answer that
        // carried its successor was lost on the way. That successor is
        // retired unseen, and the leeway still counts from the first answer.
        tx.execute(
            "INSERT OR IGNORE INTO retired_refresh (digest, grant_id) VALUES (?1, ?2)",
            params![grant.refresh_digest, grant.id],
        )?;
        tx.execute(
            "UPDATE grants SET refresh_digest = ?2, access_digest = ?3, access_expires = ?4, last_used = ?5
             WHERE id = ?1",
            params![grant.id, tokens.refresh_digest, tokens.access_digest, expires, now],
        )?;
    } else {
        tx.execute("DELETE FROM grants WHERE id = ?1", [&grant.id])?;
        tx.commit()?;
        return Ok(RefreshOutcome::Reused);
    }
    tx.commit()?;
    Ok(RefreshOutcome::Rotated {
        expires_in: expires - now,
    })
}

/// Ends the grant a token belongs to, for the app it was given to.
pub fn revoke_by_token(conn: &Connection, digest: &[u8], client_id: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM grants WHERE client_id = ?2
             AND (refresh_digest = ?1 OR previous_digest = ?1 OR access_digest = ?1)",
        params![digest, client_id],
    )?;
    Ok(())
}

/// The person an access token speaks for, if it is still good. Using it
/// counts as use of its grant.
pub fn caller(
    conn: &Connection,
    access_digest: &[u8],
    now: i64,
    sessions: &Sessions,
) -> Result<Option<(Person, String)>> {
    let found = conn
        .query_row(
            "SELECT g.id, g.created_at, g.last_used, g.access_expires,
                    p.id, p.name, p.email, p.instance_admin
             FROM grants g JOIN people p ON p.id = g.person_id
             WHERE g.access_digest = ?1",
            [access_digest],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    Person {
                        id: row.get(4)?,
                        name: row.get(5)?,
                        email: row.get(6)?,
                        instance_admin: row.get::<_, i64>(7)? != 0,
                    },
                ))
            },
        )
        .optional()?;
    let Some((grant_id, created_at, last_used, access_expires, person)) = found else {
        return Ok(None);
    };
    if now >= access_expires || now >= grant_end(created_at, last_used, sessions) {
        return Ok(None);
    }
    // Once a minute is often enough to know a grant is in use.
    if now - last_used >= 60 {
        conn.execute(
            "UPDATE grants SET last_used = ?2 WHERE id = ?1",
            params![grant_id, now],
        )?;
    }
    Ok(Some((person, grant_id)))
}

/// When the access token of a grant ends, if the grant still lives: it may
/// have been revoked, or have run out.
pub fn grant_access_expires(
    conn: &Connection,
    grant: &str,
    now: i64,
    sessions: &Sessions,
) -> Result<Option<i64>> {
    let found: Option<(i64, i64, i64)> = conn
        .query_row(
            "SELECT created_at, last_used, access_expires FROM grants WHERE id = ?1",
            [grant],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(found.and_then(|(created_at, last_used, access_expires)| {
        (now < grant_end(created_at, last_used, sessions)).then_some(access_expires)
    }))
}

/// How many rows a clean-up removed, by kind.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Purged {
    pub pending_logins: usize,
    pub codes: usize,
    pub grants: usize,
    pub invitations: usize,
    pub key_links: usize,
    /// Photos no record mentioned for 30 days.
    pub blobs: usize,
}

/// Deletes what has run out, in one transaction. A grant goes when it was
/// unused too long or reached its latest end; its retired refresh tokens go
/// with it, which is when reuse detection has nothing left to protect. A
/// code is kept for [`PENDING_SECONDS`] after it expires, as `insert_code`
/// does, so that a replay is still recognised. An invitation that was used
/// is a record and stays. A link between two phones goes when its time is
/// up.
pub fn purge_expired(conn: &mut Connection, now: i64, sessions: &Sessions) -> Result<Purged> {
    let tx = conn.transaction()?;
    let purged = Purged {
        pending_logins: tx.execute("DELETE FROM pending_logins WHERE expires_at < ?1", [now])?,
        codes: tx.execute(
            "DELETE FROM auth_codes WHERE expires_at < ?1",
            [now - PENDING_SECONDS],
        )?,
        grants: tx.execute(
            "DELETE FROM grants WHERE created_at + ?2 <= ?1 OR last_used + ?3 <= ?1",
            params![now, sessions.max_seconds, sessions.idle_seconds],
        )?,
        invitations: tx.execute(
            "DELETE FROM invitations WHERE expires_at < ?1 AND used_by IS NULL",
            [now],
        )?,
        key_links: tx.execute("DELETE FROM key_links WHERE expires_at <= ?1", [now])?,
        blobs: 0,
    };
    tx.commit()?;
    Ok(purged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        crate::db::test_connection()
    }

    fn ada() -> Identity {
        Identity {
            issuer: "https://id.example.org".into(),
            subject: "sub-ada".into(),
            name: "Ada".into(),
            email: Some("ada@example.org".into()),
        }
    }

    fn tokens(n: u8) -> NewTokens {
        NewTokens {
            refresh_digest: vec![n, 1],
            access_digest: vec![n, 2],
        }
    }

    fn code_for(person: &Person) -> CodeRow {
        CodeRow {
            client_id: "app".into(),
            redirect_uri: "io.example.app:/oauth".into(),
            code_challenge: "challenge".into(),
            person_id: person.id.clone(),
            expires_at: 1_060,
        }
    }

    fn signed_in(conn: &mut Connection, sessions: &Sessions) -> Person {
        let person = person_for_identity(conn, &ada(), 1_000).unwrap();
        let code = code_for(&person);
        insert_code(conn, b"code", &code, 1_000).unwrap();
        assert!(matches!(
            spend_code(conn, b"code").unwrap(),
            CodeOutcome::Fresh(_)
        ));
        create_grant(conn, b"code", &code, &tokens(1), 1_000, sessions).unwrap();
        person
    }

    #[test]
    fn a_person_is_made_once_and_found_by_issuer_and_subject() {
        let mut conn = conn();
        let first = person_for_identity(&mut conn, &ada(), 1_000).unwrap();
        let mut renamed = ada();
        renamed.name = "Ada L.".into();
        renamed.email = None;
        let again = person_for_identity(&mut conn, &renamed, 2_000).unwrap();
        assert_eq!(
            first, again,
            "a later sign-in does not overwrite the profile"
        );

        let mut other_issuer = ada();
        other_issuer.issuer = "https://other.example.org".into();
        let other = person_for_identity(&mut conn, &other_issuer, 2_000).unwrap();
        assert_ne!(
            first.id, other.id,
            "the same subject at another issuer is another person"
        );
    }

    #[test]
    fn a_waiting_consent_works_once_and_makes_nobody() {
        let mut conn = conn();
        let consent = ConsentRow {
            browser_digest: b"b".to_vec(),
            client_id: "app".into(),
            redirect_uri: "io.example.app:/oauth".into(),
            code_challenge: "c".into(),
            app_state: "st".into(),
            identity: ada(),
            expires_at: 1_300,
        };
        insert_consent(&conn, b"t1", &consent, 1_000).unwrap();
        insert_consent(&conn, b"t2", &consent, 1_000).unwrap();
        let people: i64 = conn
            .query_row("SELECT count(*) FROM people", [], |r| r.get(0))
            .unwrap();
        assert_eq!(people, 0);
        let taken = take_consent(&mut conn, b"t1", 1_100).unwrap().unwrap();
        assert_eq!(taken.identity, ada());
        assert!(take_consent(&mut conn, b"t1", 1_100).unwrap().is_none());
        assert!(take_consent(&mut conn, b"t2", 1_301).unwrap().is_none());
    }

    #[test]
    fn a_pending_login_works_once_and_not_after_its_time() {
        let mut conn = conn();
        let login = PendingLogin {
            state_digest: b"s1".to_vec(),
            provider: "kc".into(),
            nonce: "n".into(),
            pkce_verifier: "v".into(),
            browser_digest: b"b".to_vec(),
            purpose: Purpose::App {
                client_id: "app".into(),
                redirect_uri: "io.example.app:/oauth".into(),
                code_challenge: "c".into(),
                app_state: "st".into(),
            },
            expires_at: 1_600,
        };
        assert_eq!(
            insert_pending(&mut conn, &login, b"x", b"x", 1_000).unwrap(),
            Admission::Stored
        );
        let taken = take_pending(&mut conn, b"s1", 1_100).unwrap().unwrap();
        assert_eq!(taken.purpose, login.purpose);
        assert!(take_pending(&mut conn, b"s1", 1_100).unwrap().is_none());

        let mut late = login.clone();
        late.state_digest = b"s2".to_vec();
        assert_eq!(
            insert_pending(&mut conn, &late, b"x", b"x", 1_000).unwrap(),
            Admission::Stored
        );
        assert!(take_pending(&mut conn, b"s2", 1_601).unwrap().is_none());
    }

    #[test]
    fn a_code_is_spent_by_its_first_use_and_a_replay_ends_the_grant() {
        let mut conn = conn();
        let sessions = Sessions::default();
        signed_in(&mut conn, &sessions);
        assert!(
            caller(&conn, &tokens(1).access_digest, 1_010, &sessions)
                .unwrap()
                .is_some()
        );

        assert!(matches!(
            spend_code(&mut conn, b"code").unwrap(),
            CodeOutcome::Replayed
        ));
        assert!(
            caller(&conn, &tokens(1).access_digest, 1_010, &sessions)
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            spend_code(&mut conn, b"nope").unwrap(),
            CodeOutcome::Unknown
        ));
    }

    #[test]
    fn refreshing_replaces_both_tokens() {
        let mut conn = conn();
        let sessions = Sessions::default();
        signed_in(&mut conn, &sessions);
        let outcome = rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(2),
            1_500,
            &sessions,
        )
        .unwrap();
        assert_eq!(
            outcome,
            RefreshOutcome::Rotated {
                expires_in: sessions.access_seconds
            }
        );
        assert!(
            caller(&conn, &tokens(1).access_digest, 1_500, &sessions)
                .unwrap()
                .is_none()
        );
        assert!(
            caller(&conn, &tokens(2).access_digest, 1_500, &sessions)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn a_lost_answer_may_be_asked_for_again_within_the_leeway() {
        let mut conn = conn();
        let sessions = Sessions::default();
        signed_in(&mut conn, &sessions);
        rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(2),
            1_500,
            &sessions,
        )
        .unwrap();
        // The answer with tokens 2 never arrived; the app asks again.
        let again = rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(3),
            1_530,
            &sessions,
        )
        .unwrap();
        assert!(matches!(again, RefreshOutcome::Rotated { .. }));
        assert!(
            caller(&conn, &tokens(3).access_digest, 1_530, &sessions)
                .unwrap()
                .is_some()
        );
        // The tokens of the lost answer are worth nothing, and showing them ends the grant.
        let lost = rotate_refresh(
            &mut conn,
            &tokens(2).refresh_digest,
            "app",
            &tokens(4),
            1_540,
            &sessions,
        )
        .unwrap();
        assert_eq!(lost, RefreshOutcome::Reused);
        assert!(
            caller(&conn, &tokens(3).access_digest, 1_540, &sessions)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn an_old_refresh_token_ends_the_grant() {
        let mut conn = conn();
        let sessions = Sessions::default();
        signed_in(&mut conn, &sessions);
        rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(2),
            1_500,
            &sessions,
        )
        .unwrap();
        let late = 1_500 + sessions.refresh_leeway_seconds + 1;
        let outcome = rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(3),
            late,
            &sessions,
        )
        .unwrap();
        assert_eq!(outcome, RefreshOutcome::Reused);
        let current = rotate_refresh(
            &mut conn,
            &tokens(2).refresh_digest,
            "app",
            &tokens(4),
            late,
            &sessions,
        )
        .unwrap();
        assert_eq!(
            current,
            RefreshOutcome::Unknown,
            "the grant is gone for its rightful holder too"
        );
    }

    #[test]
    fn a_token_replaced_two_rounds_ago_ends_the_grant() {
        let mut conn = conn();
        let sessions = Sessions::default();
        signed_in(&mut conn, &sessions);
        rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(2),
            2_000,
            &sessions,
        )
        .unwrap();
        rotate_refresh(
            &mut conn,
            &tokens(2).refresh_digest,
            "app",
            &tokens(3),
            3_000,
            &sessions,
        )
        .unwrap();
        let outcome = rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(4),
            3_010,
            &sessions,
        )
        .unwrap();
        assert_eq!(outcome, RefreshOutcome::Reused);
        assert!(
            caller(&conn, &tokens(3).access_digest, 3_010, &sessions)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn another_app_cannot_use_or_end_a_grant() {
        let mut conn = conn();
        let sessions = Sessions::default();
        signed_in(&mut conn, &sessions);
        let outcome = rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "other",
            &tokens(2),
            1_500,
            &sessions,
        )
        .unwrap();
        assert_eq!(outcome, RefreshOutcome::WrongClient);
        revoke_by_token(&conn, &tokens(1).refresh_digest, "other").unwrap();
        assert!(
            caller(&conn, &tokens(1).access_digest, 1_010, &sessions)
                .unwrap()
                .is_some()
        );
        revoke_by_token(&conn, &tokens(1).refresh_digest, "app").unwrap();
        assert!(
            caller(&conn, &tokens(1).access_digest, 1_010, &sessions)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn a_grant_ends_when_unused_and_at_its_latest_end() {
        let mut conn = conn();
        let sessions = Sessions {
            idle_seconds: 1_000,
            max_seconds: 5_000,
            ..Sessions::default()
        };
        signed_in(&mut conn, &sessions);
        // The access token ends first.
        assert!(
            caller(
                &conn,
                &tokens(1).access_digest,
                1_000 + sessions.access_seconds,
                &sessions
            )
            .unwrap()
            .is_none()
        );
        // Unused for longer than allowed.
        let idle = rotate_refresh(
            &mut conn,
            &tokens(1).refresh_digest,
            "app",
            &tokens(2),
            2_001,
            &sessions,
        )
        .unwrap();
        assert_eq!(idle, RefreshOutcome::Ended);

        let mut conn = self::conn();
        signed_in(&mut conn, &sessions);
        let mut at = 1_000;
        let mut n = 1;
        // Used often enough, it still ends at its latest end.
        loop {
            at += 900;
            let outcome = rotate_refresh(
                &mut conn,
                &tokens(n).refresh_digest,
                "app",
                &tokens(n + 1),
                at,
                &sessions,
            )
            .unwrap();
            n += 1;
            match outcome {
                RefreshOutcome::Rotated { expires_in } => {
                    assert!(at + expires_in <= 1_000 + sessions.max_seconds);
                }
                RefreshOutcome::Ended => break,
                other => panic!("unexpected {other:?}"),
            }
        }
        assert!(at >= 1_000 + sessions.max_seconds);
    }

    #[test]
    fn removing_a_person_ends_their_grants() {
        let mut conn = conn();
        let sessions = Sessions::default();
        let person = signed_in(&mut conn, &sessions);
        conn.execute("DELETE FROM people WHERE id = ?1", [&person.id])
            .unwrap();
        assert!(
            caller(&conn, &tokens(1).access_digest, 1_010, &sessions)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn the_table_of_waiting_sign_ins_is_bounded() {
        let mut conn = conn();
        let mut login = PendingLogin {
            state_digest: Vec::new(),
            provider: "kc".into(),
            nonce: "n".into(),
            pkce_verifier: "v".into(),
            browser_digest: b"b".to_vec(),
            purpose: Purpose::Claim {
                setup_digest: b"d".to_vec(),
            },
            expires_at: 1_600,
        };
        for n in 0..MAX_PENDING_LOGINS {
            login.state_digest = n.to_be_bytes().to_vec();
            // Every one of its own source, so that only the global cap speaks.
            let source = n.to_be_bytes();
            assert_eq!(
                insert_pending(&mut conn, &login, &source, &source, 1_000).unwrap(),
                Admission::Stored
            );
        }
        // A full table makes room instead of refusing; it stays at its size.
        login.state_digest = b"one more".to_vec();
        assert_eq!(
            insert_pending(&mut conn, &login, b"new", b"new", 1_000).unwrap(),
            Admission::Stored
        );
        let waiting: i64 = conn
            .query_row("SELECT count(*) FROM pending_logins", [], |row| row.get(0))
            .unwrap();
        assert_eq!(waiting, MAX_PENDING_LOGINS);
    }

    #[test]
    fn one_network_is_stopped_at_its_limit_over_all_its_sources() {
        let mut conn = conn();
        let login = PendingLogin {
            state_digest: Vec::new(),
            provider: "kc".into(),
            nonce: "n".into(),
            pkce_verifier: "v".into(),
            browser_digest: b"b".to_vec(),
            purpose: Purpose::Claim {
                setup_digest: b"d".to_vec(),
            },
            expires_at: 1_600,
        };
        for n in 0..MAX_PENDING_PER_NETWORK {
            let login = PendingLogin {
                state_digest: n.to_be_bytes().to_vec(),
                ..login.clone()
            };
            // A source of its own each, so that only the network speaks.
            let admitted =
                insert_pending(&mut conn, &login, &n.to_be_bytes(), b"net", 1_000).unwrap();
            assert_eq!(admitted, Admission::Stored);
        }
        let more = PendingLogin {
            state_digest: b"more".to_vec(),
            ..login.clone()
        };
        assert_eq!(
            insert_pending(&mut conn, &more, b"another", b"net", 1_000).unwrap(),
            Admission::SourceBusy { retry_after: 601 }
        );
        assert_eq!(
            insert_pending(&mut conn, &more, b"another", b"other net", 1_000).unwrap(),
            Admission::Stored
        );
    }

    #[test]
    fn a_full_table_drops_the_oldest_row_of_the_biggest_network() {
        let mut conn = conn();
        let mut login = PendingLogin {
            state_digest: Vec::new(),
            provider: "kc".into(),
            nonce: "n".into(),
            pkce_verifier: "v".into(),
            browser_digest: b"b".to_vec(),
            purpose: Purpose::Claim {
                setup_digest: b"d".to_vec(),
            },
            expires_at: 1_600,
        };
        let mut put = |conn: &mut Connection, n: i64, network: &[u8], at: i64| {
            login.state_digest = n.to_be_bytes().to_vec();
            login.expires_at = at;
            insert_pending(conn, &login, &n.to_be_bytes(), network, 1_000).unwrap()
        };
        let mut n = 0;
        // One big network, then small ones of two rows each.
        for _ in 0..MAX_PENDING_PER_NETWORK {
            assert_eq!(put(&mut conn, n, b"flood", 1_100 + n), Admission::Stored);
            n += 1;
        }
        let mut small = 0;
        while n < MAX_PENDING_LOGINS {
            let network = format!("n{}", small / 2).into_bytes();
            assert_eq!(put(&mut conn, n, &network, 1_500), Admission::Stored);
            n += 1;
            small += 1;
        }
        // Somebody new gets in; the oldest flood row (the first) is gone.
        assert_eq!(put(&mut conn, n, b"newcomer", 1_600), Admission::Stored);
        assert!(
            take_pending(&mut conn, &0i64.to_be_bytes(), 1_000)
                .unwrap()
                .is_none()
        );
        assert!(
            take_pending(&mut conn, &1i64.to_be_bytes(), 1_000)
                .unwrap()
                .is_some()
        );
        assert!(
            take_pending(&mut conn, &n.to_be_bytes(), 1_000)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn a_source_is_stopped_at_its_limit_and_others_go_on() {
        let mut conn = conn();
        let mut login = PendingLogin {
            state_digest: Vec::new(),
            provider: "kc".into(),
            nonce: "n".into(),
            pkce_verifier: "v".into(),
            browser_digest: b"b".to_vec(),
            purpose: Purpose::Claim {
                setup_digest: b"d".to_vec(),
            },
            expires_at: 1_600,
        };
        for n in 0..MAX_PENDING_PER_SOURCE {
            login.state_digest = n.to_be_bytes().to_vec();
            login.expires_at = 1_600 + n;
            let admitted = insert_pending(&mut conn, &login, b"loud", b"loud", 1_000).unwrap();
            assert_eq!(admitted, Admission::Stored);
        }
        login.state_digest = b"extra".to_vec();
        // The oldest of its sign-ins runs out at 1_600.
        assert_eq!(
            insert_pending(&mut conn, &login, b"loud", b"loud", 1_000).unwrap(),
            Admission::SourceBusy { retry_after: 601 }
        );
        assert_eq!(
            insert_pending(&mut conn, &login, b"quiet", b"quiet", 1_000).unwrap(),
            Admission::Stored
        );

        // Finishing one frees a place.
        assert!(
            take_pending(&mut conn, &0i64.to_be_bytes(), 1_000)
                .unwrap()
                .is_some()
        );
        login.state_digest = b"again".to_vec();
        assert_eq!(
            insert_pending(&mut conn, &login, b"loud", b"loud", 1_000).unwrap(),
            Admission::Stored
        );
        assert!(matches!(
            insert_pending(&mut conn, &login, b"loud", b"loud", 1_000).unwrap(),
            Admission::SourceBusy { .. }
        ));

        // Expiry frees places: the second one has run out by 1_602.
        login.state_digest = b"later".to_vec();
        login.expires_at = 5_000;
        assert_eq!(
            insert_pending(&mut conn, &login, b"loud", b"loud", 1_602).unwrap(),
            Admission::Stored
        );
    }

    #[test]
    fn a_code_presented_again_before_its_grant_exists_buys_none() {
        let mut conn = crate::db::test_connection();
        let person = person_for_identity(&mut conn, &ada(), 1_000).unwrap();
        let code = code_for(&person);
        insert_code(&conn, b"code", &code, 1_000).unwrap();
        assert!(matches!(
            spend_code(&mut conn, b"code").unwrap(),
            CodeOutcome::Fresh(_)
        ));
        // The second presentation overtakes the first one's grant.
        assert!(matches!(
            spend_code(&mut conn, b"code").unwrap(),
            CodeOutcome::Replayed
        ));
        let sessions = &Sessions::default();
        assert_eq!(
            create_grant(&mut conn, b"code", &code, &tokens(1), 1_000, sessions).unwrap(),
            None
        );
        let grants: i64 = conn
            .query_row("SELECT count(*) FROM grants", [], |r| r.get(0))
            .unwrap();
        assert_eq!(grants, 0);
    }

    #[test]
    fn what_ran_out_is_purged_and_what_is_needed_stays() {
        let mut conn = conn();
        let sessions = Sessions::default();
        let person = signed_in(&mut conn, &sessions);
        // A second grant, so that one outlives the first.
        let code = code_for(&person);
        insert_code(&conn, b"code2", &code, 1_000).unwrap();
        spend_code(&mut conn, b"code2").unwrap();
        create_grant(&mut conn, b"code2", &code, &tokens(2), 1_000, &sessions).unwrap();
        // The first grant's token was replaced once; the second is used later.
        rotate_refresh(&mut conn, &[1, 1], "app", &tokens(3), 1_010, &sessions).unwrap();
        rotate_refresh(&mut conn, &[3, 1], "app", &tokens(4), 1_020, &sessions).unwrap();
        rotate_refresh(&mut conn, &[4, 1], "app", &tokens(5), 1_030, &sessions).unwrap();
        let later = 1_000 + sessions.idle_seconds - 10;
        rotate_refresh(&mut conn, &[2, 1], "app", &tokens(6), later, &sessions).unwrap();
        let count = |conn: &Connection, table: &str| -> i64 {
            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert!(count(&conn, "retired_refresh") > 0);

        // Nothing has run out yet, and an expired code is still remembered.
        let early = purge_expired(&mut conn, 1_100, &sessions).unwrap();
        assert_eq!(early, Purged::default());
        assert_eq!(count(&conn, "grants"), 2);

        // The first grant sat unused for the idle time; the second was used.
        let at = 1_030 + sessions.idle_seconds;
        let purged = purge_expired(&mut conn, at, &sessions).unwrap();
        assert_eq!(purged.grants, 1);
        assert_eq!(count(&conn, "grants"), 1);
        assert_eq!(count(&conn, "retired_refresh"), 0);
        assert_eq!(purged.codes, 2);
        assert_eq!(count(&conn, "auth_codes"), 0);

        // The remaining one goes at its latest end, however busy.
        let end = 1_000 + sessions.max_seconds;
        assert_eq!(purge_expired(&mut conn, end, &sessions).unwrap().grants, 1);
        assert_eq!(count(&conn, "grants"), 0);
        // The person stays.
        assert!(person_for_identity(&mut conn, &ada(), end).unwrap().id == person.id);
    }
}
