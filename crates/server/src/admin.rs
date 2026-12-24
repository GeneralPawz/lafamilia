//! What the server's administrator does from the command line: look at
//! people and households, make or end administrators, end a person's
//! sign-ins, get a new setup link, and check the data.
//!
//! These work on the data folder directly and may run beside a server: the
//! server reads the database for every request, so a change shows at once.
//! A person is an issuer and a subject at an identity provider; the email
//! address is only the profile that came with the first sign-in.

use std::path::Path;

use rusqlite::{Connection, params};
use serde::Serialize;

use crate::backup::{BLOBS_DIR, DB_FILE};
use crate::db::{self, DbError};
use crate::secrets::{KeyError, ServerKey};
use crate::{provider_context, setup, store};

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Sqlite(#[from] rusqlite::Error),
    #[error("there is no person with the id {0}: `people` lists them")]
    UnknownPerson(String),
    #[error(
        "{0} is the only administrator: removing them would leave the server without one. Make somebody else an administrator first"
    )]
    LastAdmin(String),
    #[error(
        "this server has an administrator already. A new setup link would only matter if nobody can sign in as one any more: add --force to make one anyway"
    )]
    HasAdmin,
    #[error(
        "the database is at schema version {found}, this server writes {known}: start the server once to bring it up to date"
    )]
    Schema { found: i64, known: i64 },
}

/// Opens the database of a data folder for the commands that change it.
pub fn open(data_dir: &Path) -> Result<Connection, AdminError> {
    let conn = db::open_existing(&data_dir.join(DB_FILE))?;
    let found = db::user_version(&conn)?;
    let known = db::schema_version();
    if found != known {
        return Err(AdminError::Schema { found, known });
    }
    Ok(conn)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub issuer: String,
    pub subject: String,
    pub last_sign_in: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PersonRow {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub instance_admin: bool,
    pub created_at: i64,
    pub identities: Vec<Identity>,
    pub households: i64,
}

/// Everybody, the oldest first; with `only_admins`, the administrators.
pub fn people(conn: &Connection, only_admins: bool) -> rusqlite::Result<Vec<PersonRow>> {
    let mut statement = conn.prepare(
        "SELECT id, name, email, instance_admin, created_at,
                (SELECT count(*) FROM members WHERE person_id = people.id)
         FROM people WHERE instance_admin = 1 OR NOT ?1
         ORDER BY created_at, id",
    )?;
    let mut rows = statement
        .query_map([only_admins], |row| {
            Ok(PersonRow {
                id: row.get(0)?,
                name: row.get(1)?,
                email: row.get(2)?,
                instance_admin: row.get::<_, i64>(3)? != 0,
                created_at: row.get(4)?,
                identities: Vec::new(),
                households: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut identities = conn.prepare(
        "SELECT issuer, subject, last_sign_in FROM identities WHERE person_id = ?1
         ORDER BY created_at, issuer, subject",
    )?;
    for person in &mut rows {
        person.identities = identities
            .query_map([&person.id], |row| {
                Ok(Identity {
                    issuer: row.get(0)?,
                    subject: row.get(1)?,
                    last_sign_in: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(rows)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemberRow {
    pub person_id: String,
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HouseholdRow {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub spaces: i64,
    pub members: Vec<MemberRow>,
}

pub fn households(conn: &Connection) -> rusqlite::Result<Vec<HouseholdRow>> {
    let mut statement = conn.prepare(
        "SELECT id, name, created_at,
                (SELECT count(*) FROM spaces WHERE household_id = households.id)
         FROM households ORDER BY created_at, id",
    )?;
    let mut rows = statement
        .query_map([], |row| {
            Ok(HouseholdRow {
                id: row.get(0)?,
                name: row.get(1)?,
                created_at: row.get(2)?,
                spaces: row.get(3)?,
                members: Vec::new(),
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut members = conn.prepare(
        "SELECT p.id, p.name, m.role FROM members m JOIN people p ON p.id = m.person_id
         WHERE m.household_id = ?1 ORDER BY m.joined_at, p.id",
    )?;
    for household in &mut rows {
        household.members = members
            .query_map([&household.id], |row| {
                Ok(MemberRow {
                    person_id: row.get(0)?,
                    name: row.get(1)?,
                    role: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(rows)
}

/// Makes a person an administrator, or ends it. Returns whether anything
/// changed. The last administrator cannot be removed.
pub fn set_admin(conn: &mut Connection, id: &str, admin: bool) -> Result<bool, AdminError> {
    let tx = conn.transaction()?;
    let person = store::person(&tx, id)?.ok_or_else(|| AdminError::UnknownPerson(id.to_owned()))?;
    if person.instance_admin == admin {
        return Ok(false);
    }
    if !admin {
        let admins: i64 = tx.query_row(
            "SELECT count(*) FROM people WHERE instance_admin = 1",
            [],
            |row| row.get(0),
        )?;
        if admins <= 1 {
            return Err(AdminError::LastAdmin(person.name));
        }
    }
    tx.execute(
        "UPDATE people SET instance_admin = ?2 WHERE id = ?1",
        params![id, admin],
    )?;
    tx.commit()?;
    Ok(true)
}

/// Ends every sign-in of a person: their grants, and the codes not yet
/// redeemed. Their phones are signed out at the next request. Returns how
/// many grants ended.
pub fn sign_out(conn: &mut Connection, id: &str) -> Result<usize, AdminError> {
    let tx = conn.transaction()?;
    store::person(&tx, id)?.ok_or_else(|| AdminError::UnknownPerson(id.to_owned()))?;
    tx.execute("DELETE FROM auth_codes WHERE person_id = ?1", [id])?;
    let ended = tx.execute("DELETE FROM grants WHERE person_id = ?1", [id])?;
    tx.commit()?;
    Ok(ended)
}

/// A new setup link. Without `force` only while nobody administers yet.
pub fn setup_link(conn: &Connection, public_url: &str, force: bool) -> Result<String, AdminError> {
    if store::any_admin(conn)? && !force {
        return Err(AdminError::HasAdmin);
    }
    Ok(setup::issue_link(conn, public_url, force)?)
}

// --- check ------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub ok: bool,
    pub checks: Vec<Check>,
    pub sizes: Sizes,
    pub counts: Vec<(String, i64)>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Sizes {
    pub database_bytes: u64,
    pub blob_files: u64,
    pub blob_bytes: u64,
}

/// Looks at the data folder: the database is whole, its foreign keys hold,
/// it is not from a newer server, and the key opens what the key sealed.
/// Counts and sizes are for the person reading.
pub fn check(data_dir: &Path) -> Report {
    if is_new(data_dir) {
        return Report {
            ok: true,
            checks: vec![Check {
                name: "data folder",
                ok: true,
                detail: "empty: a new server, nothing to check yet".to_owned(),
            }],
            sizes: Sizes::default(),
            counts: Vec::new(),
        };
    }
    let mut checks = Vec::new();
    let mut note = |name, result: Result<String, String>| {
        let (ok, detail) = match result {
            Ok(detail) => (true, detail),
            Err(detail) => (false, detail),
        };
        checks.push(Check { name, ok, detail });
    };
    let mut counts = Vec::new();
    let mut sizes = Sizes::default();
    let path = data_dir.join(DB_FILE);
    sizes.database_bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
    match db::open_existing(&path) {
        Err(error) => note("database", Err(error.to_string())),
        Ok(conn) => {
            note("database", Ok(format!("opens: {}", path.display())));
            note("schema", schema_check(&conn));
            note("integrity", integrity_check(&conn));
            note("foreign keys", foreign_keys_check(&conn));
            note("server key", key_check(data_dir, &conn));
            for table in [
                "people",
                "households",
                "spaces",
                "changes",
                "grants",
                "providers",
            ] {
                if let Ok(n) = conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                }) {
                    counts.push((table.to_owned(), n));
                }
            }
        }
    }
    let blobs = data_dir.join(BLOBS_DIR);
    if blobs.is_dir() {
        match count_files(&blobs) {
            Ok((files, bytes)) => {
                sizes.blob_files = files;
                sizes.blob_bytes = bytes;
                note("blobs", Ok(format!("{files} files, {bytes} bytes")));
            }
            Err(error) => note(
                "blobs",
                Err(format!("cannot read {}: {error}", blobs.display())),
            ),
        }
    }
    Report {
        ok: checks.iter().all(|c| c.ok),
        checks,
        sizes,
        counts,
    }
}

/// A data folder that has nothing in it yet (but maybe the lock file).
fn is_new(data_dir: &Path) -> bool {
    match std::fs::read_dir(data_dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .all(|e| e.file_name() == crate::lock::LOCK_FILE),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

fn schema_check(conn: &Connection) -> Result<String, String> {
    let found = db::user_version(conn).map_err(|e| e.to_string())?;
    let known = db::schema_version();
    match found.cmp(&known) {
        std::cmp::Ordering::Equal => Ok(format!("version {found}, current")),
        std::cmp::Ordering::Less => Ok(format!(
            "version {found}, this server writes {known}: the server brings it up at its next start"
        )),
        std::cmp::Ordering::Greater => Err(format!(
            "version {found}, this server writes {known}: the data is from a newer server"
        )),
    }
}

fn integrity_check(conn: &Connection) -> Result<String, String> {
    let mut statement = conn
        .prepare("PRAGMA integrity_check")
        .map_err(|e| e.to_string())?;
    let lines = statement
        .query_map([], |row| row.get::<_, String>(0))
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(|e| e.to_string())?;
    if lines == ["ok"] {
        Ok("ok".to_owned())
    } else {
        let shown: Vec<_> = lines.iter().take(5).cloned().collect();
        Err(format!(
            "{} problems, first: {}",
            lines.len(),
            shown.join("; ")
        ))
    }
}

fn foreign_keys_check(conn: &Connection) -> Result<String, String> {
    let mut statement = conn
        .prepare("PRAGMA foreign_key_check")
        .map_err(|e| e.to_string())?;
    let broken = statement
        .query_map([], |row| {
            Ok(format!(
                "{} row {:?} points to a missing row of {}",
                row.get::<_, String>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?
            ))
        })
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(|e| e.to_string())?;
    if broken.is_empty() {
        Ok("ok".to_owned())
    } else {
        Err(format!(
            "{} broken, first: {}",
            broken.len(),
            broken[..broken.len().min(3)].join("; ")
        ))
    }
}

/// The key file is there, has the right size, and opens every secret of the
/// providers that were added while the server ran.
fn key_check(data_dir: &Path, conn: &Connection) -> Result<String, String> {
    let key = ServerKey::load(data_dir).map_err(|e: KeyError| e.to_string())?;
    let mut statement = conn
        .prepare("SELECT id, client_secret FROM providers WHERE client_secret IS NOT NULL")
        .map_err(|e| e.to_string())?;
    let sealed = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .and_then(Iterator::collect::<rusqlite::Result<Vec<_>>>)
        .map_err(|e| e.to_string())?;
    let mut bad = Vec::new();
    for (id, secret) in &sealed {
        if key.open(&provider_context(id), secret).is_err() {
            bad.push(id.as_str());
        }
    }
    if bad.is_empty() {
        Ok(format!("opens {} sealed provider secrets", sealed.len()))
    } else {
        Err(format!(
            "does not open the secret of the provider {}: the key file is not the one that sealed it",
            bad.join(", ")
        ))
    }
}

fn count_files(dir: &Path) -> std::io::Result<(u64, u64)> {
    let (mut files, mut bytes) = (0, 0);
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            let (f, b) = count_files(&entry.path())?;
            files += f;
            bytes += b;
        } else if kind.is_file() {
            files += 1;
            bytes += entry.metadata()?.len();
        }
    }
    Ok((files, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;

    fn conn() -> (tempfile::TempDir, Connection) {
        let dir = tempfile::tempdir().unwrap();
        drop(Db::open(&dir.path().join(DB_FILE)).unwrap());
        crate::secrets::ServerKey::load_or_create(dir.path()).unwrap();
        let conn = open(dir.path()).unwrap();
        (dir, conn)
    }

    fn person(conn: &Connection, id: &str, admin: bool) {
        conn.execute(
            "INSERT INTO people (id, name, email, instance_admin, created_at) VALUES (?1, ?2, NULL, ?3, 1)",
            params![id, format!("Name of {id}"), admin],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO identities (issuer, subject, person_id, created_at, last_sign_in)
             VALUES ('https://id.example.org', ?1, ?1, 1, 2)",
            [id],
        )
        .unwrap();
    }

    #[test]
    fn administrators_are_made_and_ended_but_never_the_last_one() {
        let (_dir, mut conn) = conn();
        person(&conn, "ada", true);
        person(&conn, "bo", false);
        assert!(set_admin(&mut conn, "bo", true).unwrap());
        assert!(!set_admin(&mut conn, "bo", true).unwrap(), "already one");
        assert_eq!(people(&conn, true).unwrap().len(), 2);
        assert!(set_admin(&mut conn, "ada", false).unwrap());
        assert!(matches!(
            set_admin(&mut conn, "bo", false),
            Err(AdminError::LastAdmin(_))
        ));
        assert!(matches!(
            set_admin(&mut conn, "nobody", true),
            Err(AdminError::UnknownPerson(_))
        ));
        let all = people(&conn, false).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].identities[0].subject, "ada");
    }

    #[test]
    fn signing_a_person_out_ends_their_grants_and_nobody_elses() {
        let (_dir, mut conn) = conn();
        person(&conn, "ada", true);
        person(&conn, "bo", false);
        for (n, owner) in [("g1", "ada"), ("g2", "ada"), ("g3", "bo")] {
            conn.execute(
                "INSERT INTO grants (id, person_id, client_id, created_at, last_used, refresh_digest,
                                     rotated_at, access_digest, access_expires)
                 VALUES (?1, ?2, 'app', 1, 1, CAST(?1 AS BLOB), 1, CAST(?1 || 'a' AS BLOB), 1)",
                [n, owner],
            )
            .unwrap();
        }
        assert_eq!(sign_out(&mut conn, "ada").unwrap(), 2);
        let left: i64 = conn
            .query_row("SELECT count(*) FROM grants", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1);
        assert!(matches!(
            sign_out(&mut conn, "nobody"),
            Err(AdminError::UnknownPerson(_))
        ));
    }

    #[test]
    fn a_setup_link_comes_without_an_administrator_or_when_forced() {
        let (_dir, conn) = conn();
        let first = setup_link(&conn, "https://family.example.org", false).unwrap();
        assert!(first.starts_with("https://family.example.org/setup?token=lfs_"));
        let second = setup_link(&conn, "https://family.example.org", false).unwrap();
        assert_ne!(first, second, "a new link replaces the old one");
        person(&conn, "ada", true);
        assert!(matches!(
            setup_link(&conn, "https://family.example.org", false),
            Err(AdminError::HasAdmin)
        ));
        assert!(setup_link(&conn, "https://family.example.org", true).is_ok());
    }

    #[test]
    fn the_check_passes_on_good_data_and_names_what_is_wrong() {
        let (dir, conn) = conn();
        let key = crate::secrets::ServerKey::load(dir.path()).unwrap();
        conn.execute(
            "INSERT INTO providers (id, name, issuer, client_id, client_secret, scopes, created_at)
             VALUES ('kc', 'KC', 'https://id.example.org', 'c', ?1, 'openid', 1)",
            [key.seal(&provider_context("kc"), "secret")],
        )
        .unwrap();
        std::fs::create_dir_all(dir.path().join("blobs/s")).unwrap();
        std::fs::write(dir.path().join("blobs/s/x"), b"12345").unwrap();
        let report = check(dir.path());
        assert!(report.ok, "{report:?}");
        assert_eq!(report.sizes.blob_files, 1);
        assert_eq!(report.sizes.blob_bytes, 5);
        assert!(report.counts.contains(&("providers".to_owned(), 1)));

        // Another key does not open the sealed secret.
        std::fs::write(dir.path().join("keys/server.key"), [9u8; 32]).unwrap();
        let report = check(dir.path());
        assert!(!report.ok);
        let failed = report.checks.iter().find(|c| !c.ok).unwrap();
        assert_eq!(failed.name, "server key");
        assert!(failed.detail.contains("kc"), "{}", failed.detail);

        // No key file at all.
        std::fs::remove_file(dir.path().join("keys/server.key")).unwrap();
        assert!(!check(dir.path()).ok);
        // No database in a folder that has other things in it.
        std::fs::remove_file(dir.path().join(DB_FILE)).unwrap();
        assert!(!check(dir.path()).ok);
        // A folder with nothing in it is a new server.
        assert!(check(&dir.path().join("elsewhere")).ok);
    }

    #[test]
    fn households_list_their_members() {
        let (_dir, conn) = conn();
        person(&conn, "ada", true);
        conn.execute("INSERT INTO households VALUES ('h', 'The Smiths', 1)", [])
            .unwrap();
        conn.execute("INSERT INTO members VALUES ('h', 'ada', 'admin', 1)", [])
            .unwrap();
        let rows = households(&conn).unwrap();
        assert_eq!(rows[0].name, "The Smiths");
        assert_eq!(rows[0].members[0].person_id, "ada");
        assert_eq!(people(&conn, false).unwrap()[0].households, 1);
    }
}
