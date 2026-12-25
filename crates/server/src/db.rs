//! The server's SQLite database: opening it, its schema, and a handle that
//! runs queries off the async threads.

use std::path::Path;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("database: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("database: {0}")]
    Other(String),
}

/// Each entry moves the schema one version on. An entry is never edited once
/// it has shipped; a change is a new entry.
const MIGRATIONS: &[&str] = &[
    // 1: sign-in.
    "
    CREATE TABLE meta (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;

    -- Identity providers added while the server runs. Those of the
    -- configuration file are not stored here.
    CREATE TABLE providers (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        issuer TEXT NOT NULL,
        client_id TEXT NOT NULL,
        client_secret BLOB,
        scopes TEXT NOT NULL,
        created_at INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE people (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        email TEXT,
        instance_admin INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    ) STRICT;

    -- Who a person is at a provider. A person is never looked up by email.
    CREATE TABLE identities (
        issuer TEXT NOT NULL,
        subject TEXT NOT NULL,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        created_at INTEGER NOT NULL,
        last_sign_in INTEGER NOT NULL,
        PRIMARY KEY (issuer, subject)
    ) STRICT;

    -- A sign-in that is at the provider right now.
    CREATE TABLE pending_logins (
        state_digest BLOB PRIMARY KEY,
        provider TEXT NOT NULL,
        nonce TEXT NOT NULL,
        pkce_verifier TEXT NOT NULL,
        browser_digest BLOB NOT NULL,
        purpose TEXT NOT NULL,
        client_id TEXT,
        redirect_uri TEXT,
        code_challenge TEXT,
        app_state TEXT,
        setup_digest BLOB,
        expires_at INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE auth_codes (
        digest BLOB PRIMARY KEY,
        client_id TEXT NOT NULL,
        redirect_uri TEXT NOT NULL,
        code_challenge TEXT NOT NULL,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        expires_at INTEGER NOT NULL,
        spent INTEGER NOT NULL DEFAULT 0,
        grant_id TEXT
    ) STRICT;

    -- One per app that a person signed in. Only digests of its tokens.
    CREATE TABLE grants (
        id TEXT PRIMARY KEY,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        client_id TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        last_used INTEGER NOT NULL,
        refresh_digest BLOB NOT NULL UNIQUE,
        previous_digest BLOB,
        rotated_at INTEGER NOT NULL,
        access_digest BLOB NOT NULL UNIQUE,
        access_expires INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX grants_person ON grants(person_id);

    -- Refresh tokens that were replaced. Presenting one ends its grant.
    CREATE TABLE retired_refresh (
        digest BLOB PRIMARY KEY,
        grant_id TEXT NOT NULL REFERENCES grants(id) ON DELETE CASCADE
    ) STRICT;
    ",
    // 2: households, their members and spaces, and what happens in a space.
    "
    CREATE TABLE households (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        created_at INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE members (
        household_id TEXT NOT NULL REFERENCES households(id) ON DELETE CASCADE,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        role TEXT NOT NULL,
        joined_at INTEGER NOT NULL,
        PRIMARY KEY (household_id, person_id)
    ) STRICT;
    CREATE INDEX members_by_person ON members(person_id);

    -- A household space belongs to all members; a personal one to its owner.
    CREATE TABLE spaces (
        id TEXT PRIMARY KEY,
        household_id TEXT NOT NULL REFERENCES households(id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        owner_id TEXT REFERENCES people(id) ON DELETE CASCADE
    ) STRICT;
    CREATE INDEX spaces_by_household ON spaces(household_id);

    CREATE TABLE invitations (
        digest BLOB PRIMARY KEY,
        household_id TEXT NOT NULL REFERENCES households(id) ON DELETE CASCADE,
        role TEXT NOT NULL,
        created_by TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        expires_at INTEGER NOT NULL,
        used_by TEXT REFERENCES people(id) ON DELETE SET NULL
    ) STRICT;

    -- Every operation a space has accepted, numbered in the order of
    -- arrival. A device reads on from the number it has reached.
    CREATE TABLE changes (
        space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        record TEXT NOT NULL,
        stamp TEXT NOT NULL,
        body TEXT NOT NULL,
        author_id TEXT REFERENCES people(id) ON DELETE SET NULL,
        PRIMARY KEY (space_id, seq),
        UNIQUE (space_id, stamp, record)
    ) STRICT;
    ",
    // 3: who started a pending sign-in, as a keyed digest of its source, so
    // that one source cannot fill the room of everybody else.
    "
    ALTER TABLE pending_logins ADD COLUMN source_digest BLOB;
    CREATE INDEX pending_logins_source ON pending_logins(source_digest);
    ",
    // 4: consent before a code is issued (RFC 8252, section 8.6).
    "
    -- A sign-in the provider has confirmed, waiting for the person at the
    -- phone to say that it was theirs. Only digests of the one-time token
    -- and of the browser cookie.
    CREATE TABLE pending_consents (
        token_digest BLOB PRIMARY KEY,
        browser_digest BLOB NOT NULL,
        client_id TEXT NOT NULL,
        redirect_uri TEXT NOT NULL,
        code_challenge TEXT NOT NULL,
        app_state TEXT NOT NULL,
        issuer TEXT NOT NULL,
        subject TEXT NOT NULL,
        name TEXT NOT NULL,
        email TEXT,
        expires_at INTEGER NOT NULL
    ) STRICT;
    ",
    // 5: secret calendar feeds.
    "
    -- A link to a space's calendar that needs no sign-in. Only the digest of
    -- the token; the link is shown once, when the feed is made. It works for
    -- as long as its creator still belongs to the space's household.
    CREATE TABLE feeds (
        id TEXT PRIMARY KEY,
        space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        filter_person TEXT,
        tasks INTEGER NOT NULL DEFAULT 0,
        digest BLOB NOT NULL UNIQUE,
        created_at INTEGER NOT NULL,
        last_read INTEGER
    ) STRICT;
    CREATE INDEX feeds_by_space ON feeds(space_id, person_id);
    ",
    // 6: shared wishlists and who gives what.
    "
    -- A link to a wishlist's page that needs no sign-in. Only the digest of
    -- the token. The list itself is a record of the space; it is looked up
    -- when the link is read, so a list that is gone ends its links.
    CREATE TABLE wish_shares (
        id TEXT PRIMARY KEY,
        space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
        list_id TEXT NOT NULL,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        digest BLOB NOT NULL UNIQUE,
        created_at INTEGER NOT NULL,
        last_read INTEGER
    ) STRICT;
    CREATE INDEX wish_shares_by_list ON wish_shares(space_id, list_id);

    -- Who has promised a wish. Kept here and in no record, so that the
    -- phones of the list's owner never receive it. One giver per wish. A
    -- member gives under their person; somebody on the page gives under a
    -- name and is known again by the digest of a cookie.
    CREATE TABLE wish_reservations (
        space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
        list_id TEXT NOT NULL,
        entry_id TEXT NOT NULL,
        name TEXT NOT NULL,
        person_id TEXT REFERENCES people(id) ON DELETE SET NULL,
        cookie_digest BLOB,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (space_id, entry_id)
    ) STRICT;
    CREATE INDEX wish_reservations_by_list ON wish_reservations(space_id, list_id);

    -- Tries to promise a wish from the page, by keyed digest of the source,
    -- for the limit per hour.
    CREATE TABLE wish_attempts (
        source BLOB NOT NULL,
        at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX wish_attempts_by_source ON wish_attempts(source, at);
    CREATE INDEX wish_attempts_by_time ON wish_attempts(at);
    ",
    // 7: invitations can be listed and withdrawn.
    "
    -- An invitation's public name, so that an admin can list and withdraw
    -- it without its code, and when it was made. Old rows get both here:
    -- an invitation lasts seven days.
    ALTER TABLE invitations ADD COLUMN id TEXT;
    ALTER TABLE invitations ADD COLUMN created_at INTEGER;
    UPDATE invitations
       SET id = lower(hex(randomblob(16))), created_at = expires_at - 604800;
    CREATE UNIQUE INDEX invitations_by_id ON invitations(id);
    CREATE INDEX invitations_by_household ON invitations(household_id);
    ",
    // 8: keys and vaults of the health records (docs/health-vaults.md).
    "
    -- A person's public key and the identity box that the recovery key
    -- opens. Nothing here can be read without a key the server never has.
    CREATE TABLE identity_keys (
        person_id TEXT PRIMARY KEY REFERENCES people(id) ON DELETE CASCADE,
        public_key TEXT NOT NULL,
        recovery_box TEXT NOT NULL,
        created_at INTEGER NOT NULL
    ) STRICT;

    -- The sealed identity that one phone hands to another, for a short time.
    CREATE TABLE key_links (
        id TEXT PRIMARY KEY,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        sealed TEXT NOT NULL,
        expires_at INTEGER NOT NULL
    ) STRICT;

    CREATE TABLE vaults (
        id TEXT PRIMARY KEY,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        epoch INTEGER NOT NULL,
        next_seq INTEGER NOT NULL DEFAULT 1,
        bytes INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX vaults_by_person ON vaults(person_id);

    CREATE TABLE vault_previous (
        vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
        epoch INTEGER NOT NULL,
        sealed TEXT NOT NULL,
        PRIMARY KEY (vault_id, epoch)
    ) STRICT;

    -- sender_id has no foreign key: a grant outlives its sender.
    CREATE TABLE vault_grants (
        vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        epoch INTEGER NOT NULL,
        sender_id TEXT NOT NULL,
        recipient_key TEXT NOT NULL,
        sealed TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        PRIMARY KEY (vault_id, person_id)
    ) STRICT;

    -- field is '' for a deletion
    CREATE TABLE vault_ops (
        vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        record TEXT NOT NULL,
        field TEXT NOT NULL,
        stamp TEXT NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (vault_id, seq),
        UNIQUE (vault_id, stamp, record)
    ) STRICT;
    CREATE INDEX vault_ops_by_record ON vault_ops(vault_id, record, field);
    ",
    // 9: photos.
    "
    -- A photo of a space: the file is `blobs/<space>/<aa>/<hash>` in the data
    -- folder, named by the SHA-256 of its bytes. `unreferenced_since` is the
    -- first clean-up that found no live record mentioning it; a mention
    -- clears it.
    CREATE TABLE blobs (
        space_id TEXT NOT NULL REFERENCES spaces(id) ON DELETE CASCADE,
        hash TEXT NOT NULL,
        bytes INTEGER NOT NULL,
        media_type TEXT NOT NULL,
        author_id TEXT REFERENCES people(id) ON DELETE SET NULL,
        created_at INTEGER NOT NULL,
        unreferenced_since INTEGER,
        PRIMARY KEY (space_id, hash)
    ) STRICT;

    -- Finding what a record said over time, for the clean-up of photos.
    CREATE INDEX changes_by_record ON changes(space_id, record);
    ",
    // 10: rosters decide who looks after a vault (docs/health-vaults.md). The
    // vaults of the first design are dropped; nothing of it was in use.
    "
    DROP TABLE vault_ops;
    DROP TABLE vault_grants;
    DROP TABLE vault_previous;
    DROP TABLE vaults;
    -- Keys carry a signing half now; a person makes them again.
    DELETE FROM key_links;
    DELETE FROM identity_keys;

    CREATE TABLE vaults (
        id TEXT PRIMARY KEY,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        epoch INTEGER NOT NULL,
        next_seq INTEGER NOT NULL DEFAULT 1,
        bytes INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX vaults_by_person ON vaults(person_id);

    -- field is '' for a deletion
    CREATE TABLE vault_ops (
        vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        record TEXT NOT NULL,
        field TEXT NOT NULL,
        stamp TEXT NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (vault_id, seq),
        UNIQUE (vault_id, stamp, record)
    ) STRICT;
    CREATE INDEX vault_ops_by_record ON vault_ops(vault_id, record, field);

    -- The signed rosters of a vault, one per epoch, as they were sent.
    CREATE TABLE vault_epochs (
        vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
        epoch INTEGER NOT NULL,
        roster TEXT NOT NULL,
        signature TEXT NOT NULL,
        previous TEXT,
        PRIMARY KEY (vault_id, epoch)
    ) STRICT;

    -- Who holds the key of the newest epoch, as its roster says.
    CREATE TABLE vault_holders (
        vault_id TEXT NOT NULL REFERENCES vaults(id) ON DELETE CASCADE,
        person_id TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
        manages INTEGER NOT NULL,
        sealed TEXT NOT NULL,
        PRIMARY KEY (vault_id, person_id)
    ) STRICT;
    ",
    // 11: where to wake a phone whose app is closed (ADR 0010). One per
    // sign-in, so it goes when the sign-in does.
    "
    CREATE TABLE push_targets (
        grant_id TEXT PRIMARY KEY REFERENCES grants(id) ON DELETE CASCADE,
        endpoint TEXT NOT NULL,
        public_key TEXT NOT NULL,
        auth TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        failures INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    ",
    // 12: the network a pending sign-in started from (an IPv6 /48), so that
    // one line with many /64 sources cannot fill the table.
    "
    ALTER TABLE pending_logins ADD COLUMN network_digest BLOB;
    CREATE INDEX pending_logins_network ON pending_logins(network_digest);
    ",
    // 13: what the stored operations of a space add up to, so that a space
    // can be held to a quota without adding them up on every write.
    "
    ALTER TABLE spaces ADD COLUMN bytes INTEGER NOT NULL DEFAULT 0;
    UPDATE spaces SET bytes = (
        SELECT COALESCE(SUM(length(CAST(body AS BLOB))), 0)
        FROM changes WHERE changes.space_id = spaces.id);
    ",
    // 14: the ids of vaults a keeper erased. A phone that still holds one
    // must not be able to make it again with an old chain, and so put back
    // what the other keepers erased on purpose.
    "
    CREATE TABLE erased_vaults (
        id TEXT PRIMARY KEY,
        erased_at INTEGER NOT NULL
    ) STRICT;
    ",
    // 15: whose vault an erased id was. Only the same person's vault is
    // refused under it: an id that somebody else once used must not keep the
    // owner from bringing their vault back. An id erased before this, whose
    // person is not known, keeps refusing everybody (person_id is empty).
    "
    CREATE TABLE erased_vaults_by_person (
        id TEXT NOT NULL,
        person_id TEXT NOT NULL,
        erased_at INTEGER NOT NULL,
        PRIMARY KEY (id, person_id)
    ) STRICT;
    INSERT INTO erased_vaults_by_person (id, person_id, erased_at)
        SELECT id, '', erased_at FROM erased_vaults;
    DROP TABLE erased_vaults;
    ALTER TABLE erased_vaults_by_person RENAME TO erased_vaults;
    ",
];

/// The schema version this server writes and understands.
pub const fn schema_version() -> i64 {
    MIGRATIONS.len() as i64
}

/// Opens the database file of a server that has run, without making it and
/// without touching its schema: for the commands that work on the data of a
/// server, running or not.
pub fn open_existing(path: &Path) -> Result<Connection, DbError> {
    if !path.is_file() {
        return Err(DbError::Other(format!(
            "there is no database at {}",
            path.display()
        )));
    }
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    Ok(conn)
}

/// The schema version a database file is at.
pub fn user_version(conn: &Connection) -> Result<i64, DbError> {
    Ok(conn.query_row("PRAGMA user_version", [], |row| row.get(0))?)
}

/// A handle on the one connection. Queries are short, so they take turns.
#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

impl Db {
    /// Opens the database file, or makes it, and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Self, DbError> {
        crate::private::database(path).map_err(|e| DbError::Other(e.to_string()))?;
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::prepare(conn)
    }

    pub fn in_memory() -> Result<Self, DbError> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(mut conn: Connection) -> Result<Self, DbError> {
        // What is deleted is overwritten, not left in the file until its
        // page is used again.
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    /// Runs `f` with the connection on a thread that may block.
    pub async fn call<T, F>(&self, f: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, rusqlite::Error> + Send + 'static,
    {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            // A panic inside a query leaves no half-written state behind (a
            // transaction rolls back when dropped), so the lock is taken on.
            let mut conn = db.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            f(&mut conn)
        })
        .await
        .map_err(|e| DbError::Other(format!("the query did not finish: {e}")))?
        .map_err(DbError::from)
    }
}

/// A connection to an empty database with the whole schema, for tests of
/// the queries.
#[cfg(test)]
pub(crate) fn test_connection() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    migrate(&mut conn).unwrap();
    conn
}

fn migrate(conn: &mut Connection) -> Result<(), DbError> {
    let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let known = MIGRATIONS.len() as i64;
    if version > known {
        return Err(DbError::Other(format!(
            "the database has schema version {version}, this server knows {known}: \
             it was written by a newer server"
        )));
    }
    for (index, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", index as i64 + 1)?;
        tx.commit()?;
    }
    Ok(())
}

/// The time, in seconds since 1970. Tests move it forward.
#[derive(Debug, Default)]
pub struct Clock {
    ahead: AtomicI64,
}

impl Clock {
    pub fn now(&self) -> i64 {
        let system = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        system + self.ahead.load(Ordering::Relaxed)
    }

    pub fn advance(&self, seconds: i64) {
        self.ahead.fetch_add(seconds, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_database_gets_the_whole_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lafamilia.db");
        let db = Db::open(&path).unwrap();
        let conn = db.0.lock().unwrap();
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, MIGRATIONS.len() as i64);
        let tables: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'table'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(tables >= 8);
    }

    #[test]
    fn opening_again_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lafamilia.db");
        drop(Db::open(&path).unwrap());
        assert!(Db::open(&path).is_ok());
    }

    #[test]
    fn a_database_from_a_newer_server_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lafamilia.db");
        drop(Db::open(&path).unwrap());
        Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", 999)
            .unwrap();
        assert!(Db::open(&path).is_err());
    }

    #[test]
    fn invitations_from_before_get_a_name_and_a_date() {
        let conn = Connection::open_in_memory().unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| sql.contains("ALTER TABLE invitations"))
            .unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as i64)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO people (id, name, instance_admin, created_at) VALUES ('p', 'P', 0, 0);
             INSERT INTO households (id, name, created_at) VALUES ('h', 'H', 0);
             INSERT INTO invitations (digest, household_id, role, created_by, expires_at)
             VALUES (x'01', 'h', 'adult', 'p', 1000000), (x'02', 'h', 'guest', 'p', 2000000);",
        )
        .unwrap();
        let db = Db::prepare(conn).unwrap();
        let conn = db.0.lock().unwrap();
        let rows: Vec<(String, i64)> = conn
            .prepare("SELECT id, created_at FROM invitations ORDER BY expires_at")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows[0].1, 1_000_000 - 7 * 24 * 60 * 60);
        assert_eq!(rows[0].0.len(), 32);
        assert_ne!(rows[0].0, rows[1].0);
    }

    #[test]
    fn vaults_and_keys_from_before_the_rosters_are_dropped() {
        let conn = Connection::open_in_memory().unwrap();
        let before = MIGRATIONS
            .iter()
            .position(|sql| sql.contains("CREATE TABLE vault_epochs"))
            .unwrap();
        for sql in &MIGRATIONS[..before] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", before as i64)
            .unwrap();
        conn.execute_batch(
            "INSERT INTO people (id, name, instance_admin, created_at) VALUES ('p', 'P', 0, 0);
             INSERT INTO identity_keys (person_id, public_key, recovery_box, created_at)
             VALUES ('p', 'k', 'b', 0);
             INSERT INTO vaults (id, person_id, epoch, created_at) VALUES ('v', 'p', 1, 0);
             INSERT INTO vault_grants (vault_id, person_id, epoch, sender_id, recipient_key, sealed, created_at)
             VALUES ('v', 'p', 1, 'p', 'k', 's', 0);",
        )
        .unwrap();
        let db = Db::prepare(conn).unwrap();
        let conn = db.0.lock().unwrap();
        for table in ["identity_keys", "vaults", "vault_epochs", "vault_holders"] {
            let rows: i64 = conn
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(rows, 0, "{table}");
        }
        let people: i64 = conn
            .query_row("SELECT count(*) FROM people", [], |r| r.get(0))
            .unwrap();
        assert_eq!(people, 1);
    }

    #[test]
    fn the_clock_can_be_moved_forward() {
        let clock = Clock::default();
        let before = clock.now();
        clock.advance(3600);
        assert!(clock.now() >= before + 3600);
    }
}
