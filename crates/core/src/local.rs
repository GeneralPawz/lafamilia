//! The phone's own database. For now it remembers which server the app is
//! connected to and who is signed in; the family's data follows.

use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde::de::DeserializeOwned;

use lafamilia_sync::{Change, Clock, Op, Record, Stamp};

use crate::CoreError;

/// Each entry moves the schema one version on and is never edited afterwards.
const MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE kv (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;
    ",
    "
    -- The family's records as this phone knows them, each the merge of
    -- every operation the phone has made or received.
    CREATE TABLE records (
        space TEXT NOT NULL,
        id TEXT NOT NULL,
        body TEXT NOT NULL,
        PRIMARY KEY (space, id)
    ) STRICT;

    -- Edits made here that the server has not confirmed yet, in order.
    CREATE TABLE outbox (
        n INTEGER PRIMARY KEY AUTOINCREMENT,
        space TEXT NOT NULL,
        body TEXT NOT NULL
    ) STRICT;

    -- How far this phone has read each space.
    CREATE TABLE cursors (
        space TEXT PRIMARY KEY,
        cursor INTEGER NOT NULL
    ) STRICT;
    ",
];

pub struct Local(Mutex<Connection>);

fn storage(error: impl std::fmt::Display) -> CoreError {
    CoreError::Storage {
        reason: error.to_string(),
    }
}

impl Local {
    /// Opens the database at `path`, or one in memory when the path is
    /// `:memory:`.
    pub fn open(path: &str) -> Result<Self, CoreError> {
        let mut conn = Connection::open(path).map_err(storage)?;
        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(storage)?;
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(storage)?;
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(storage)?;
        if version > MIGRATIONS.len() as i64 {
            return Err(storage(
                "this data was written by a newer version of the app",
            ));
        }
        for (index, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction().map_err(storage)?;
            tx.execute_batch(sql).map_err(storage)?;
            tx.pragma_update(None, "user_version", index as i64 + 1)
                .map_err(storage)?;
            tx.commit().map_err(storage)?;
        }
        Ok(Self(Mutex::new(conn)))
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, CoreError> {
        let conn = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&conn).map_err(storage)
    }

    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, CoreError> {
        let text: Option<String> = self.with(|conn| {
            conn.query_row("SELECT value FROM kv WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
        })?;
        // A value this version cannot read is treated as absent: the app
        // asks again rather than refusing to start.
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
    }

    pub fn set<T: Serialize>(&self, key: &str, value: &T) -> Result<(), CoreError> {
        let text = serde_json::to_string(value).map_err(storage)?;
        self.with(|conn| {
            conn.execute(
                "INSERT INTO kv (key, value) VALUES (?1, ?2)
                 ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                [key, &text],
            )
        })?;
        Ok(())
    }

    pub fn remove(&self, key: &str) -> Result<(), CoreError> {
        self.with(|conn| conn.execute("DELETE FROM kv WHERE key = ?1", [key]))?;
        Ok(())
    }
}

const KEY_DEVICE: &str = "device";
const KEY_CLOCK: &str = "clock";

fn kv_get(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM kv WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .optional()
}

fn kv_set(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO kv (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [key, value],
    )?;
    Ok(())
}

/// This phone's clock, continued from where it was left.
fn clock(conn: &Connection) -> rusqlite::Result<Clock> {
    let device = match kv_get(conn, KEY_DEVICE)?.and_then(|text| text.parse::<u64>().ok()) {
        Some(device) => device,
        None => {
            let mut bytes = [0u8; 8];
            getrandom::fill(&mut bytes)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.to_string().into()))?;
            let device = u64::from_le_bytes(bytes);
            kv_set(conn, KEY_DEVICE, &device.to_string())?;
            device
        }
    };
    Ok(
        match kv_get(conn, KEY_CLOCK)?.and_then(|text| text.parse::<Stamp>().ok()) {
            Some(last) => Clock::resume(device, last),
            None => Clock::new(device),
        },
    )
}

fn merge_into(
    conn: &Connection,
    space: &str,
    record: &str,
    stamp: Stamp,
    change: &Change,
) -> rusqlite::Result<bool> {
    let held: Option<String> = conn
        .query_row(
            "SELECT body FROM records WHERE space = ?1 AND id = ?2",
            [space, record],
            |row| row.get(0),
        )
        .optional()?;
    let mut merged: Record = held
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if !merged.apply(stamp, change) {
        return Ok(false);
    }
    let body = serde_json::to_string(&merged)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    conn.execute(
        "INSERT INTO records (space, id, body) VALUES (?1, ?2, ?3)
         ON CONFLICT (space, id) DO UPDATE SET body = excluded.body",
        [space, record, &body],
    )?;
    Ok(true)
}

/// The records, the outbox and the cursors.
impl Local {
    /// Makes an edit: the record changes at once, and the operation waits
    /// in the outbox for the server. Both or neither.
    pub fn edit(
        &self,
        space: &str,
        record: &str,
        change: Change,
        now_millis: u64,
    ) -> Result<(), CoreError> {
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut clock = clock(&tx)?;
            let stamp = clock.tick(now_millis);
            kv_set(&tx, KEY_CLOCK, &stamp.to_string())?;
            merge_into(&tx, space, record, stamp, &change)?;
            let op = Op {
                record: record.to_owned(),
                stamp,
                change,
            };
            let body = serde_json::to_string(&op)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
            tx.execute(
                "INSERT INTO outbox (space, body) VALUES (?1, ?2)",
                [space, &body],
            )?;
            tx.commit()
        })
    }

    /// The oldest waiting operations of a space, with the number of the
    /// last one.
    pub fn outbox(&self, space: &str, limit: usize) -> Result<(Vec<Op>, i64), CoreError> {
        self.with(|conn| {
            let rows = conn
                .prepare("SELECT n, body FROM outbox WHERE space = ?1 ORDER BY n LIMIT ?2")?
                .query_map(rusqlite::params![space, limit as i64], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let last = rows.last().map_or(0, |(n, _)| *n);
            Ok((
                rows.iter()
                    .filter_map(|(_, body)| serde_json::from_str(body).ok())
                    .collect(),
                last,
            ))
        })
    }

    pub fn waiting(&self) -> Result<u32, CoreError> {
        self.with(|conn| conn.query_row("SELECT count(*) FROM outbox", [], |row| row.get(0)))
    }

    pub fn cursor(&self, space: &str) -> Result<u64, CoreError> {
        let cursor: Option<i64> = self.with(|conn| {
            conn.query_row(
                "SELECT cursor FROM cursors WHERE space = ?1",
                [space],
                |row| row.get(0),
            )
            .optional()
        })?;
        Ok(cursor.unwrap_or(0).max(0) as u64)
    }

    /// Takes the server's answer in: its changes are merged, the cursor
    /// moves on, and what was sent leaves the outbox. All or nothing, so
    /// an interruption repeats the exchange instead of losing a part.
    /// Returns how many records the answer changed.
    pub fn receive(
        &self,
        space: &str,
        changes: &[Op],
        cursor: u64,
        sent_up_to: i64,
        now_millis: u64,
    ) -> Result<u32, CoreError> {
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut clock = clock(&tx)?;
            let mut changed = 0;
            for op in changes {
                // What others did is in this phone's past from now on.
                let _ = clock.observe(op.stamp, now_millis);
                if merge_into(&tx, space, &op.record, op.stamp, &op.change)? {
                    changed += 1;
                }
            }
            kv_set(&tx, KEY_CLOCK, &clock.tick(now_millis).to_string())?;
            tx.execute(
                "INSERT INTO cursors (space, cursor) VALUES (?1, ?2)
                 ON CONFLICT (space) DO UPDATE SET cursor = excluded.cursor",
                rusqlite::params![space, cursor.min(i64::MAX as u64) as i64],
            )?;
            tx.execute(
                "DELETE FROM outbox WHERE space = ?1 AND n <= ?2",
                rusqlite::params![space, sent_up_to],
            )?;
            tx.commit()?;
            Ok(changed)
        })
    }

    /// The records of a space that have something to show.
    pub fn records(&self, space: &str) -> Result<Vec<(String, Record)>, CoreError> {
        self.with(|conn| {
            let rows = conn
                .prepare("SELECT id, body FROM records WHERE space = ?1 ORDER BY id")?
                .query_map([space], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows
                .into_iter()
                .filter_map(|(id, body)| Some((id, serde_json::from_str::<Record>(&body).ok()?)))
                .filter(|(_, record)| !record.is_gone())
                .collect())
        })
    }

    /// Forgets the family's data: for signing out and changing servers.
    pub fn clear_family(&self) -> Result<(), CoreError> {
        self.with(|conn| {
            conn.execute_batch("DELETE FROM records; DELETE FROM outbox; DELETE FROM cursors;")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_and_go_away() {
        let local = Local::open(":memory:").unwrap();
        assert_eq!(local.get::<Vec<u32>>("k").unwrap(), None);
        local.set("k", &vec![1, 2, 3]).unwrap();
        local.set("k", &vec![4]).unwrap();
        assert_eq!(local.get::<Vec<u32>>("k").unwrap(), Some(vec![4]));
        local.remove("k").unwrap();
        assert_eq!(local.get::<Vec<u32>>("k").unwrap(), None);
    }

    #[test]
    fn a_value_of_another_shape_counts_as_absent() {
        let local = Local::open(":memory:").unwrap();
        local.set("k", &"text").unwrap();
        assert_eq!(local.get::<Vec<u32>>("k").unwrap(), None);
    }

    #[test]
    fn the_file_keeps_what_was_stored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let path = path.to_str().unwrap();
        Local::open(path).unwrap().set("k", &7).unwrap();
        assert_eq!(Local::open(path).unwrap().get::<i32>("k").unwrap(), Some(7));
    }
}
