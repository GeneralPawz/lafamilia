//! The phone's own database. For now it remembers which server the app is
//! connected to and who is signed in; the family's data follows.

use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::CoreError;

/// Each entry moves the schema one version on and is never edited afterwards.
const MIGRATIONS: &[&str] = &["
    CREATE TABLE kv (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) STRICT;
    "];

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
