//! The phone's own database. For now it remembers which server the app is
//! connected to and who is signed in; the family's data follows.

use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use lafamilia_sync::{Change, Clock, MAX_DRIFT_MILLIS, Op, Record, Stamp};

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
    "
    -- The photos this phone holds as files, by space and name. `pending`: the
    -- server has not got it yet, so it must not be dropped. `used` is when it
    -- was last shown, in milliseconds, for dropping the least recent.
    CREATE TABLE photos (
        space TEXT NOT NULL,
        hash TEXT NOT NULL,
        bytes INTEGER NOT NULL,
        used INTEGER NOT NULL,
        pending INTEGER NOT NULL,
        PRIMARY KEY (space, hash)
    ) STRICT;
    ",
    "
    -- The calendars of others (`outside_calendar` records) as this phone
    -- fetched them: the text, what the server said to ask again with, and how
    -- the last tries went. Not synced; each phone fetches for itself.
    CREATE TABLE outside_cache (
        space TEXT NOT NULL,
        id TEXT NOT NULL,
        url TEXT NOT NULL,
        body TEXT,
        etag TEXT,
        modified TEXT,
        fetched INTEGER,
        tried INTEGER NOT NULL,
        problem TEXT,
        PRIMARY KEY (space, id)
    ) STRICT;
    ",
];

mod outside;
pub use outside::Cached;

pub struct Local {
    conn: Mutex<Connection>,
    journal: Mutex<Journal>,
    /// The spaces that are health vaults. Their records are sealed, so only
    /// [`Local::edit_with`] may write to them, and nothing else may.
    vaults: Mutex<HashSet<String>>,
    /// Those of them this person keeps, so may write: of the others a phone
    /// queues nothing again (see [`Local::note_generation`]).
    keeping: Mutex<HashSet<String>>,
    /// The calendars of others, parsed, by space and id; dropped when their
    /// row in `outside_cache` changes.
    parsed: outside::Parsed,
}

/// How many edits can be taken back.
const JOURNAL: usize = 5_000;

/// What the latest edits made here replaced, so that they can be taken
/// back. It lives as long as the app does.
#[derive(Default)]
struct Journal {
    /// The number of the first entry still held.
    first: u64,
    entries: VecDeque<Entry>,
}

struct Entry {
    space: String,
    record: String,
    /// The field that was set; `None`: the record was deleted.
    field: Option<String>,
    /// What the record held before.
    before: BTreeMap<String, Value>,
    /// The space was forgotten since, and there is nothing to take back.
    forgotten: bool,
}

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
        let kept = kv_get(&conn, KEY_VAULTS)
            .map_err(storage)?
            .and_then(|text| serde_json::from_str::<Vec<crate::health::Kept>>(&text).ok())
            .unwrap_or_default();
        let pins = kv_get(&conn, crate::health::KEY_PINS)
            .map_err(storage)?
            .and_then(|text| serde_json::from_str::<crate::health::Pins>(&text).ok())
            .unwrap_or_default();
        Ok(Self {
            conn: Mutex::new(conn),
            journal: Mutex::default(),
            keeping: Mutex::new(crate::health::keeping(&kept, &pins)),
            vaults: Mutex::new(kept.into_iter().map(|kept| kept.vault.id).collect()),
            parsed: outside::Parsed::default(),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T, CoreError> {
        let conn = self
            .conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        f(&conn).map_err(storage)
    }

    fn journal(&self) -> MutexGuard<'_, Journal> {
        self.journal
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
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

/// Where the last listing of vaults is kept (see `health`): what `open`
/// reads to know which spaces are vaults.
const KEY_VAULTS: &str = crate::health::KEY_VAULTS;
/// The name of the server's data as of the last exchange (see
/// `SyncResponse::generation`).
const KEY_GENERATION: &str = "server_generation";
const KEY_DEVICE: &str = "device";
const KEY_CLOCK: &str = "clock";
/// How far the server's clock is ahead of this phone's, in milliseconds, as
/// of the last exchange. Absent: they agree well enough.
const KEY_SKEW: &str = "clock_skew";
/// Clocks that differ by less than this agree. Below it the time a message
/// takes would count as a difference.
const SKEW_MILLIS: i64 = 60_000;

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

/// The time by the server's clock, from the phone's.
fn corrected(conn: &Connection, wall_millis: u64) -> rusqlite::Result<u64> {
    let skew = kv_get(conn, KEY_SKEW)?.and_then(|text| text.parse::<i64>().ok());
    Ok(wall_millis.saturating_add_signed(skew.unwrap_or(0)))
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

fn edit_in(
    conn: &Connection,
    space: &str,
    record: &str,
    change: Change,
    now_millis: u64,
) -> rusqlite::Result<()> {
    let mut clock = clock(conn)?;
    let stamp = clock.tick(corrected(conn, now_millis)?);
    kv_set(conn, KEY_CLOCK, &stamp.to_string())?;
    queue(conn, space, record, stamp, change)
}

/// Merges an edit into its record and puts it in the outbox.
fn queue(
    conn: &Connection,
    space: &str,
    record: &str,
    stamp: Stamp,
    change: Change,
) -> rusqlite::Result<()> {
    merge_into(conn, space, record, stamp, &change)?;
    let op = Op {
        record: record.to_owned(),
        stamp,
        change,
    };
    let body = serde_json::to_string(&op)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
    conn.execute(
        "INSERT INTO outbox (space, body) VALUES (?1, ?2)",
        [space, &body],
    )?;
    Ok(())
}

/// Puts the operations that the records of `space` (every space if none)
/// are made of in the outbox again, with their old stamps, unless they wait
/// there already. Of a household's space those of this device: a server that
/// lost what the device sent gets it back. Of a vault this person keeps,
/// those of every device: a phone that took over the person's keys holds
/// what the replaced phones wrote, and the server that lost it has no other
/// source. Of a vault they only read, nothing: the server would refuse it
/// at every sync. One that has an operation takes it again and changes
/// nothing.
fn requeue_own_in(
    conn: &Connection,
    space: Option<&str>,
    vaults: &HashSet<String>,
    keeping: &HashSet<String>,
) -> rusqlite::Result<u32> {
    let device = clock(conn)?.device();
    let rows = conn
        .prepare(
            "SELECT space, id, body FROM records WHERE ?1 IS NULL OR space = ?1 ORDER BY space, id",
        )?
        .query_map([space], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut waiting: HashSet<(String, String, String)> = HashSet::new();
    for (space, body) in conn
        .prepare("SELECT space, body FROM outbox WHERE ?1 IS NULL OR space = ?1")?
        .query_map([space], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?
    {
        if let Ok(op) = serde_json::from_str::<Op>(&body) {
            waiting.insert((space, op.record, op.stamp.to_string()));
        }
    }
    let mut queued = 0;
    for (space, id, body) in rows {
        let Ok(record) = serde_json::from_str::<Record>(&body) else {
            continue;
        };
        let ops = if keeping.contains(&space) {
            record.all_ops()
        } else if vaults.contains(&space) {
            continue;
        } else {
            record.ops_of(device)
        };
        for (stamp, change) in ops {
            if !waiting.insert((space.clone(), id.clone(), stamp.to_string())) {
                continue;
            }
            let op = Op {
                record: id.clone(),
                stamp,
                change,
            };
            let text = serde_json::to_string(&op)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(e.into()))?;
            conn.execute(
                "INSERT INTO outbox (space, body) VALUES (?1, ?2)",
                [&space, &text],
            )?;
            queued += 1;
        }
    }
    Ok(queued)
}

/// The record as the phone holds it, deleted or not.
fn outer_record(conn: &Connection, space: &str, record: &str) -> rusqlite::Result<Record> {
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM records WHERE space = ?1 AND id = ?2",
            [space, record],
            |row| row.get(0),
        )
        .optional()?;
    Ok(body
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default())
}

/// What a record holds right now.
fn held(conn: &Connection, space: &str, record: &str) -> rusqlite::Result<BTreeMap<String, Value>> {
    let body: Option<String> = conn
        .query_row(
            "SELECT body FROM records WHERE space = ?1 AND id = ?2",
            [space, record],
            |row| row.get(0),
        )
        .optional()?;
    let record: Record = body
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    Ok(record
        .live()
        .map(|(field, value)| (field.to_owned(), value.clone()))
        .collect())
}

/// Merges what the server sent into a space and moves its cursor on.
/// Returns how many records changed.
fn take_in(
    conn: &Connection,
    space: &str,
    changes: &[Op],
    cursor: u64,
    now_millis: u64,
) -> rusqlite::Result<u32> {
    let mut clock = clock(conn)?;
    let now_millis = corrected(conn, now_millis)?;
    let mut changed = 0;
    for op in changes {
        // What others did is in this phone's past from now on.
        let _ = clock.observe(op.stamp, now_millis);
        if merge_into(conn, space, &op.record, op.stamp, &op.change)? {
            changed += 1;
        }
    }
    kv_set(conn, KEY_CLOCK, &clock.tick(now_millis).to_string())?;
    conn.execute(
        "INSERT INTO cursors (space, cursor) VALUES (?1, ?2)
         ON CONFLICT (space) DO UPDATE SET cursor = excluded.cursor",
        rusqlite::params![space, cursor.min(i64::MAX as u64) as i64],
    )?;
    Ok(changed)
}

/// The waiting edits of a vault: the row of the outbox, the operation, its
/// slot and what is sealed in it. Deletions hold nothing sealed and are not
/// among them. Slots of other devices count too: what this phone copied from
/// a lost vault, or queued again after a restore, waits in their slots.
fn waiting_slots(
    conn: &Connection,
    vault: &str,
) -> rusqlite::Result<Vec<(i64, Op, String, String)>> {
    let rows = conn
        .prepare("SELECT n, body FROM outbox WHERE space = ?1 ORDER BY n")?
        .query_map([vault], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows
        .into_iter()
        .filter_map(|(n, body)| {
            let op = serde_json::from_str::<Op>(&body).ok()?;
            let Change::Set { field, value } = &op.change else {
                return None;
            };
            let (field, sealed) = (field.clone(), value.as_str()?.to_owned());
            Some((n, op, field, sealed))
        })
        .collect())
}

/// A slot of a vault whose edit waits with a stamp from the future, to be
/// sealed again (see [`Local::reseal_waiting`]).
pub struct Resealing<'a> {
    pub space: &'a str,
    pub record: &'a str,
    pub slot: &'a str,
    /// What the slot holds now.
    pub sealed: &'a str,
    /// The stamp the edit gets.
    pub new: Stamp,
    /// The latest stamp that is not in the future.
    pub limit: u64,
    /// Old stamps of this device's waiting edits to their new ones.
    pub map: &'a dyn Fn(Stamp) -> Stamp,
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
        self.edit_all(space, record, vec![change], now_millis)
    }

    /// Makes several edits of one record, all or none. One write to the
    /// disk for all of them is what keeps saving quick.
    pub fn edit_all(
        &self,
        space: &str,
        record: &str,
        changes: Vec<Change>,
        now_millis: u64,
    ) -> Result<(), CoreError> {
        if changes.is_empty() {
            return Ok(());
        }
        // Whatever writes here writes plaintext. A vault takes sealed
        // records only, through `edit_with`.
        if self.is_vault(space) {
            return Err(CoreError::Invalid {
                reason: "this space holds sealed records".to_owned(),
            });
        }
        let fields: Vec<Option<String>> = changes
            .iter()
            .map(|change| match change {
                Change::Set { field, .. } => Some(field.clone()),
                Change::Delete => None,
            })
            .collect();
        let before = self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let before = held(&tx, space, record)?;
            for change in changes {
                edit_in(&tx, space, record, change, now_millis)?;
            }
            tx.commit()?;
            Ok(before)
        })?;
        let mut journal = self.journal();
        for field in fields {
            journal.entries.push_back(Entry {
                space: space.to_owned(),
                record: record.to_owned(),
                field,
                // What the record held before the first of them.
                before: before.clone(),
                forgotten: false,
            });
        }
        while journal.entries.len() > JOURNAL {
            journal.entries.pop_front();
            journal.first += 1;
        }
        Ok(())
    }

    /// Makes one edit of a vault's record. `make` is handed the stamp of the
    /// edit and the record as held, and returns what to do; if it fails,
    /// nothing is written. Not journalled: [`Local::undo_to`] does not
    /// reach into vaults, so the app asks before it deletes.
    pub fn edit_with(
        &self,
        space: &str,
        record: &str,
        now_millis: u64,
        make: impl FnOnce(Stamp, &Record) -> Result<Change, CoreError>,
    ) -> Result<(), CoreError> {
        if !self.is_vault(space) {
            return Err(CoreError::Invalid {
                reason: "this space is not a vault".to_owned(),
            });
        }
        let mut refused = None;
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let mut clock = clock(&tx)?;
            let stamp = clock.tick(corrected(&tx, now_millis)?);
            kv_set(&tx, KEY_CLOCK, &stamp.to_string())?;
            let outer = outer_record(&tx, space, record)?;
            // Edits of this record that a wrong clock stamped still wait
            // (see `mend_clock`): this one comes after them all the same.
            let stamp = match outer.latest() {
                Some(latest) if latest >= stamp => Clock::resume(clock.device(), latest).tick(0),
                _ => stamp,
            };
            match make(stamp, &outer) {
                Ok(change) => {
                    queue(&tx, space, record, stamp, change)?;
                    tx.commit()
                }
                Err(error) => {
                    refused = Some(error);
                    Ok(())
                }
            }
        })?;
        refused.map_or(Ok(()), Err)
    }

    /// Says which spaces are vaults: the ones of the latest listing, and
    /// which of them this person keeps.
    pub fn set_vaults(&self, spaces: HashSet<String>, keeping: HashSet<String>) {
        *self
            .vaults
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = spaces;
        *self
            .keeping
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = keeping;
    }

    fn keeping(&self) -> HashSet<String> {
        self.keeping
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    /// The spaces that are vaults.
    pub fn vault_spaces(&self) -> Vec<String> {
        self.vaults
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .cloned()
            .collect()
    }

    pub fn is_vault(&self, space: &str) -> bool {
        self.vaults
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .contains(space)
    }

    /// A moment to go back to with [`Local::undo_to`].
    pub fn mark(&self) -> u64 {
        let journal = self.journal();
        journal.first + journal.entries.len() as u64
    }

    /// Takes back every edit made here since `mark`: with new edits, since
    /// the old ones may have reached others already. What others wrote
    /// meanwhile into fields that were not edited here stays.
    pub fn undo_to(&self, mark: u64, now_millis: u64) -> Result<(), CoreError> {
        let mut journal = self.journal();
        let Some(keep) = mark.checked_sub(journal.first) else {
            return Err(CoreError::Invalid {
                reason: "that was too long ago to take back".to_owned(),
            });
        };
        let keep = (keep as usize).min(journal.entries.len());
        let undone = journal.entries.split_off(keep);
        // Per record: what it held before the first edit, and the fields
        // that were touched since; `None` when it was deleted.
        type Before = (BTreeMap<String, Value>, Option<BTreeSet<String>>);
        let mut records: BTreeMap<(String, String), Before> = BTreeMap::new();
        for entry in undone.into_iter().filter(|entry| !entry.forgotten) {
            let (_, touched) = records
                .entry((entry.space, entry.record))
                .or_insert_with(|| (entry.before, Some(BTreeSet::new())));
            match (entry.field, touched.as_mut()) {
                (Some(field), Some(touched)) => {
                    touched.insert(field);
                }
                (None, _) => *touched = None,
                (Some(_), None) => {}
            }
        }
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            for ((space, record), (before, touched)) in &records {
                if before.is_empty() {
                    edit_in(&tx, space, record, Change::Delete, now_millis)?;
                    continue;
                }
                let now = held(&tx, space, record)?;
                let fields: BTreeSet<&String> = match touched {
                    Some(touched) => touched.iter().collect(),
                    None => before.keys().chain(now.keys()).collect(),
                };
                for field in fields {
                    if before.get(field) == now.get(field) {
                        continue;
                    }
                    let change = Change::Set {
                        field: field.clone(),
                        value: before.get(field).cloned().unwrap_or(Value::Null),
                    };
                    edit_in(&tx, space, record, change, now_millis)?;
                }
            }
            tx.commit()
        })
    }

    /// The oldest waiting operations of a space, each with its number in
    /// the outbox, and the number of the last row.
    pub fn outbox(&self, space: &str, limit: usize) -> Result<(Vec<(i64, Op)>, i64), CoreError> {
        self.outbox_after(space, 0, limit)
    }

    /// Like [`Local::outbox`], from the row after number `after`: what
    /// comes before it stays, whatever became of it.
    pub fn outbox_after(
        &self,
        space: &str,
        after: i64,
        limit: usize,
    ) -> Result<(Vec<(i64, Op)>, i64), CoreError> {
        self.with(|conn| {
            let rows = conn
                .prepare(
                    "SELECT n, body FROM outbox WHERE space = ?1 AND n > ?2 ORDER BY n LIMIT ?3",
                )?
                .query_map(rusqlite::params![space, after, limit as i64], |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let last = rows.last().map_or(0, |(n, _)| *n);
            Ok((
                rows.iter()
                    .filter_map(|(n, body)| Some((*n, serde_json::from_str(body).ok()?)))
                    .collect(),
                last,
            ))
        })
    }

    /// Takes note of the server's time, `now_ms`, at the phone's own.
    pub fn learn_time(&self, now_ms: u64, wall_millis: u64) -> Result<(), CoreError> {
        if now_ms == 0 {
            return Ok(());
        }
        let skew = i64::try_from(i128::from(now_ms) - i128::from(wall_millis)).unwrap_or(0);
        let skew = if skew.abs() < SKEW_MILLIS { 0 } else { skew };
        self.with(|conn| {
            let known = kv_get(conn, KEY_SKEW)?
                .and_then(|text| text.parse::<i64>().ok())
                .unwrap_or(0);
            if (known - skew).abs() < SKEW_MILLIS && (known == 0) == (skew == 0) {
                Ok(())
            } else {
                kv_set(conn, KEY_SKEW, &skew.to_string())
            }
        })
    }

    /// This phone as the stamps of its edits name it.
    pub fn device(&self) -> Result<u64, CoreError> {
        self.with(|conn| Ok(clock(conn)?.device()))
    }

    /// The latest stamp the server takes at this moment.
    pub fn latest_millis(&self, wall_millis: u64) -> Result<u64, CoreError> {
        self.with(|conn| Ok(corrected(conn, wall_millis)?.saturating_add(MAX_DRIFT_MILLIS)))
    }

    /// Puts right what was stamped while the phone's clock ran ahead: edits
    /// that wait get stamps of now, in the order they were made, and the
    /// clock goes on from there. Without this the server would refuse them,
    /// and every edit after them until real time had caught up.
    ///
    /// Vaults are left alone: their stamps are sealed in with what they
    /// belong to. Those edits wait.
    pub fn mend_clock(&self, wall_millis: u64) -> Result<(), CoreError> {
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let now = corrected(&tx, wall_millis)?;
            let limit = now.saturating_add(MAX_DRIFT_MILLIS);
            let device = clock(&tx)?.device();
            let ahead = kv_get(&tx, KEY_CLOCK)?
                .and_then(|text| text.parse::<Stamp>().ok())
                .is_some_and(|last| last.millis > limit);
            if !ahead {
                return Ok(());
            }
            // What came from others counts as seen still.
            let seen = tx
                .prepare("SELECT body FROM records")?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .iter()
                .filter_map(|body| serde_json::from_str::<Record>(body).ok()?.latest())
                .filter(|stamp| stamp.millis <= limit)
                .max();
            let mut clock = seen.map_or_else(|| Clock::new(device), |s| Clock::resume(device, s));
            let waiting = tx
                .prepare("SELECT n, space, body FROM outbox ORDER BY n")?
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (n, space, body) in waiting {
                let Ok(mut op) = serde_json::from_str::<Op>(&body) else {
                    continue;
                };
                if op.stamp.millis <= limit || self.is_vault(&space) {
                    continue;
                }
                let old = std::mem::replace(&mut op.stamp, clock.tick(now));
                let mut record = outer_record(&tx, &space, &op.record)?;
                record.restamp(old, op.stamp);
                let text = |e: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(e.into());
                tx.execute(
                    "UPDATE records SET body = ?3 WHERE space = ?1 AND id = ?2",
                    [
                        &space,
                        &op.record,
                        &serde_json::to_string(&record).map_err(text)?,
                    ],
                )?;
                tx.execute(
                    "UPDATE outbox SET body = ?2 WHERE n = ?1",
                    rusqlite::params![n, serde_json::to_string(&op).map_err(text)?],
                )?;
            }
            kv_set(&tx, KEY_CLOCK, &clock.tick(now).to_string())?;
            tx.commit()
        })
    }

    /// Whether an edit of a vault waits which `old` says is sealed with a key that is not the newest any more.
    pub fn waits_sealed(&self, vault: &str, old: impl Fn(&str) -> bool) -> Result<bool, CoreError> {
        self.with(|conn| {
            Ok(waiting_slots(conn, vault)?
                .iter()
                .any(|(_, _, _, sealed)| old(sealed)))
        })
    }

    /// Hands every waiting edit of a vault to `seal`
    /// (record, slot, what is sealed) and keeps what it gives back in its
    /// place, in the record and in the outbox. The stamps stay, and so does
    /// what is inside: somebody who has the edit already changes nothing.
    pub fn rekey_waiting(
        &self,
        vault: &str,
        mut seal: impl FnMut(&str, &str, &str) -> Result<Option<String>, CoreError>,
    ) -> Result<(), CoreError> {
        let mut outcome = Ok(());
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let text = |e: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(e.into());
            for (n, op, field, sealed) in waiting_slots(&tx, vault)? {
                let again = match seal(&op.record, &field, &sealed) {
                    Ok(Some(again)) => Value::String(again),
                    Ok(None) => continue,
                    Err(error) => {
                        outcome = Err(error);
                        return Ok(());
                    }
                };
                let mut record = outer_record(&tx, vault, &op.record)?;
                record.restamp_with(op.stamp, op.stamp, &field, again.clone());
                tx.execute(
                    "UPDATE records SET body = ?3 WHERE space = ?1 AND id = ?2",
                    [
                        vault,
                        &op.record,
                        &serde_json::to_string(&record).map_err(text)?,
                    ],
                )?;
                let op = Op {
                    change: Change::Set {
                        field,
                        value: again,
                    },
                    ..op
                };
                tx.execute(
                    "UPDATE outbox SET body = ?2 WHERE n = ?1",
                    rusqlite::params![n, serde_json::to_string(&op).map_err(text)?],
                )?;
            }
            tx.commit()
        })?;
        outcome
    }

    /// Hands every live slot of every record of a vault to `seal` (record,
    /// slot, what is sealed) and keeps what it gives back in its place, in
    /// the record only: the outbox is [`Local::rekey_waiting`]'s. The stamps
    /// stay, and so does what is inside. Slots that `seal` leaves alone are
    /// not touched.
    pub fn rekey_records(
        &self,
        vault: &str,
        mut seal: impl FnMut(&str, &str, &str) -> Result<Option<String>, CoreError>,
    ) -> Result<(), CoreError> {
        let mut outcome = Ok(());
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let text = |e: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(e.into());
            let rows = tx
                .prepare("SELECT id, body FROM records WHERE space = ?1 ORDER BY id")?
                .query_map([vault], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (id, body) in rows {
                let Ok(mut record) = serde_json::from_str::<Record>(&body) else {
                    continue;
                };
                let slots: Vec<(String, Stamp, String)> = record
                    .live_at()
                    .filter_map(|(name, value, stamp)| {
                        Some((name.to_owned(), stamp, value.as_str()?.to_owned()))
                    })
                    .collect();
                let mut changed = false;
                for (slot, stamp, sealed) in slots {
                    match seal(&id, &slot, &sealed) {
                        Ok(Some(again)) => {
                            record.restamp_with(stamp, stamp, &slot, Value::String(again));
                            changed = true;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            outcome = Err(error);
                            return Ok(());
                        }
                    }
                }
                if changed {
                    tx.execute(
                        "UPDATE records SET body = ?3 WHERE space = ?1 AND id = ?2",
                        [vault, &id, &serde_json::to_string(&record).map_err(text)?],
                    )?;
                }
            }
            tx.commit()
        })?;
        outcome
    }

    /// Gives the edits of vaults that this device made while its clock ran
    /// ahead, and that still wait, stamps of now, in the order they were
    /// made. `mend_clock` leaves them alone because their stamps are sealed
    /// inside what they belong to: `seal` is handed such a slot as it was
    /// sealed, with the map from old stamps to new, and gives it sealed
    /// again, or `None` if it cannot (it then waits as before). Returns how
    /// many edits now have a present stamp.
    pub fn reseal_waiting(
        &self,
        wall_millis: u64,
        mut seal: impl FnMut(Resealing<'_>) -> Result<Option<String>, CoreError>,
    ) -> Result<u32, CoreError> {
        let mut outcome = Ok(0);
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let now = corrected(&tx, wall_millis)?;
            let limit = now.saturating_add(MAX_DRIFT_MILLIS);
            let device = clock(&tx)?.device();
            let waiting = tx
                .prepare("SELECT n, space, body FROM outbox ORDER BY n")?
                .query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut rows = Vec::new();
            for (n, space, body) in waiting {
                if !self.is_vault(&space) {
                    continue;
                }
                match serde_json::from_str::<Op>(&body) {
                    Ok(op) if op.stamp.millis > limit && op.stamp.device == device => {
                        rows.push((n, space, op));
                    }
                    _ => {}
                }
            }
            if rows.is_empty() {
                return Ok(());
            }
            // What came before counts as seen: the new stamps come after it.
            let mut seen = kv_get(&tx, KEY_CLOCK)?
                .and_then(|text| text.parse::<Stamp>().ok())
                .filter(|last| last.millis <= limit);
            for body in tx
                .prepare("SELECT body FROM records")?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
            {
                let latest = serde_json::from_str::<Record>(&body)
                    .ok()
                    .and_then(|record| {
                        record
                            .versions()
                            .into_iter()
                            .map(|(_, stamp)| stamp)
                            .filter(|stamp| stamp.millis <= limit)
                            .max()
                    });
                seen = seen.max(latest);
            }
            let mut clock = seen.map_or_else(|| Clock::new(device), |s| Clock::resume(device, s));
            let olds: BTreeSet<Stamp> = rows.iter().map(|(_, _, op)| op.stamp).collect();
            let map: BTreeMap<Stamp, Stamp> =
                olds.into_iter().map(|old| (old, clock.tick(now))).collect();
            let text = |e: serde_json::Error| rusqlite::Error::ToSqlConversionFailure(e.into());
            let mut done = 0;
            for (n, space, mut op) in rows {
                let (old, new) = (op.stamp, map[&op.stamp]);
                let mut record = outer_record(&tx, &space, &op.record)?;
                match &mut op.change {
                    Change::Delete => record.restamp(old, new),
                    Change::Set { field, value } => {
                        let sealed = value.as_str().unwrap_or_default();
                        let again = seal(Resealing {
                            space: &space,
                            record: &op.record,
                            slot: field,
                            sealed,
                            new,
                            limit,
                            map: &|stamp| map.get(&stamp).copied().unwrap_or(stamp),
                        });
                        match again {
                            Ok(Some(sealed)) => {
                                *value = Value::String(sealed.clone());
                                record.restamp_with(old, new, field, Value::String(sealed));
                            }
                            Ok(None) => continue,
                            Err(error) => {
                                outcome = Err(error);
                                return Ok(());
                            }
                        }
                    }
                }
                op.stamp = new;
                tx.execute(
                    "UPDATE records SET body = ?3 WHERE space = ?1 AND id = ?2",
                    [
                        &space,
                        &op.record,
                        &serde_json::to_string(&record).map_err(text)?,
                    ],
                )?;
                tx.execute(
                    "UPDATE outbox SET body = ?2 WHERE n = ?1",
                    rusqlite::params![n, serde_json::to_string(&op).map_err(text)?],
                )?;
                done += 1;
            }
            let last = clock.tick(now);
            let held = kv_get(&tx, KEY_CLOCK)?.and_then(|text| text.parse::<Stamp>().ok());
            if held.is_none_or(|held| held < last) {
                kv_set(&tx, KEY_CLOCK, &last.to_string())?;
            }
            tx.commit()?;
            outcome = Ok(done);
            Ok(())
        })?;
        outcome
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
            let changed = take_in(&tx, space, changes, cursor, now_millis)?;
            tx.execute(
                "DELETE FROM outbox WHERE space = ?1 AND n <= ?2",
                rusqlite::params![space, sent_up_to],
            )?;
            tx.commit()?;
            Ok(changed)
        })
    }

    /// Like [`Local::receive`], for a part of the outbox: only the rows
    /// numbered in `sent` leave it. The others stay, whether or not the
    /// server has seen them.
    pub fn receive_rows(
        &self,
        space: &str,
        changes: &[Op],
        cursor: u64,
        sent: &[i64],
        now_millis: u64,
    ) -> Result<u32, CoreError> {
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let changed = take_in(&tx, space, changes, cursor, now_millis)?;
            for n in sent {
                tx.execute("DELETE FROM outbox WHERE n = ?1", [n])?;
            }
            tx.commit()?;
            Ok(changed)
        })
    }

    /// Takes edits the server refused out of the outbox and makes the
    /// space's records what the server holds plus what still waits: the
    /// refused edits are gone from them. `everything` is the space as the
    /// server has it, read from the start, and `cursor` where that read
    /// ended. All or nothing, so an interruption repeats the whole step.
    pub fn restore(
        &self,
        space: &str,
        refused: &[i64],
        everything: &[Op],
        cursor: u64,
        now_millis: u64,
    ) -> Result<(), CoreError> {
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            for n in refused {
                tx.execute("DELETE FROM outbox WHERE n = ?1", [n])?;
            }
            tx.execute("DELETE FROM records WHERE space = ?1", [space])?;
            // The cursor is set by `take_in`, to the end of the read.
            take_in(&tx, space, everything, cursor, now_millis)?;
            let waiting = tx
                .prepare("SELECT body FROM outbox WHERE space = ?1 ORDER BY n")?
                .query_map([space], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for body in waiting {
                if let Ok(op) = serde_json::from_str::<Op>(&body) {
                    merge_into(&tx, space, &op.record, op.stamp, &op.change)?;
                }
            }
            tx.commit()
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

    /// Every record of a space as held, also those that were deleted.
    pub fn all_records(&self, space: &str) -> Result<Vec<(String, Record)>, CoreError> {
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
                .collect())
        })
    }

    /// Takes in an operation of a vault with the stamp it already has, and
    /// puts it in the outbox: for what is copied from another vault, which
    /// keeps the stamps inside and out. Not journalled, as with
    /// [`Local::edit_with`].
    pub fn queue_vault_op(
        &self,
        space: &str,
        record: &str,
        stamp: Stamp,
        change: Change,
    ) -> Result<(), CoreError> {
        if !self.is_vault(space) {
            return Err(CoreError::Invalid {
                reason: "this space is not a vault".to_owned(),
            });
        }
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            queue(&tx, space, record, stamp, change)?;
            tx.commit()
        })
    }

    /// Forgets one space: its records, what waits in the outbox for it and
    /// how far it was read. Edits that were not sent are dropped and cannot
    /// be taken back. For a space the person no longer belongs to.
    pub fn forget_space(&self, space: &str) -> Result<(), CoreError> {
        for entry in &mut self.journal().entries {
            if entry.space == space {
                entry.forgotten = true;
            }
        }
        self.parsed.drop_space(space);
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            for table in ["records", "outbox", "cursors", "outside_cache"] {
                tx.execute(&format!("DELETE FROM {table} WHERE space = ?1"), [space])?;
            }
            tx.commit()
        })
    }

    /// Takes note of the name of the server's data. When it is another one
    /// than the phone has seen, the server was restored from a backup: it
    /// may have lost what this phone sent, and may use sequence numbers
    /// again. Every space is read from its start, and every operation of
    /// this device that the records are made of waits in the outbox again,
    /// with its old stamp; merging makes repeats harmless. Says whether
    /// that happened. The first name ever seen changes nothing, and neither
    /// does none (an older server).
    pub fn note_generation(&self, generation: &str) -> Result<bool, CoreError> {
        if generation.is_empty() {
            return Ok(false);
        }
        let vaults: HashSet<String> = self.vault_spaces().into_iter().collect();
        let keeping = self.keeping();
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let known = kv_get(&tx, KEY_GENERATION)?;
            if known.as_deref() == Some(generation) {
                return Ok(false);
            }
            kv_set(&tx, KEY_GENERATION, generation)?;
            if known.is_some() {
                tx.execute("DELETE FROM cursors", [])?;
                requeue_own_in(&tx, None, &vaults, &keeping)?;
            }
            tx.commit()?;
            Ok(known.is_some())
        })
    }

    /// Forgets the name of the server's data: for another server.
    pub fn forget_generation(&self) -> Result<(), CoreError> {
        self.remove(KEY_GENERATION)
    }

    /// Puts what the records of a vault are made of in the outbox again (see
    /// [`Local::note_generation`]) and starts reading it from its start, in
    /// one step: for a vault that is about to be made on the server anew. A
    /// request that is lost afterwards leaves both done, and doing it again
    /// changes nothing. Returns how many operations were queued.
    pub fn restart_vault(&self, space: &str) -> Result<u32, CoreError> {
        let vaults: HashSet<String> = self.vault_spaces().into_iter().collect();
        let keeping = self.keeping();
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let queued = requeue_own_in(&tx, Some(space), &vaults, &keeping)?;
            tx.execute("DELETE FROM cursors WHERE space = ?1", [space])?;
            tx.commit()?;
            Ok(queued)
        })
    }

    /// Starts a space's reading from its start: a restored server may have
    /// used its sequence numbers again.
    pub fn reset_cursor(&self, space: &str) -> Result<(), CoreError> {
        self.with(|conn| conn.execute("DELETE FROM cursors WHERE space = ?1", [space]))?;
        Ok(())
    }

    /// Forgets the family's data: for signing out and changing servers. The
    /// vaults stay: their ciphertext and the edits that were not sent are
    /// the person's health records, which a sign-in that ended by itself
    /// must not cost (see `health::Ending`).
    pub fn clear_family(&self) -> Result<(), CoreError> {
        let mut journal = self.journal();
        journal.first += journal.entries.len() as u64;
        journal.entries.clear();
        drop(journal);
        self.parsed.drop_all();
        let vaults = self.vault_spaces();
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let spaces = tx
                .prepare("SELECT space FROM records UNION SELECT space FROM outbox UNION SELECT space FROM cursors")?
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for space in spaces.iter().filter(|space| !vaults.contains(space)) {
                for table in ["records", "outbox", "cursors"] {
                    tx.execute(&format!("DELETE FROM {table} WHERE space = ?1"), [space])?;
                }
            }
            tx.execute_batch("DELETE FROM photos; DELETE FROM outside_cache;")?;
            tx.commit()
        })
    }
}

/// The photos held as files, and which of them still wait for the server.
impl Local {
    /// Notes a photo that is here now and counts it as used. With `pending`
    /// the server has to be given it (again); without, a photo that was
    /// waiting still waits.
    pub fn photo_note(
        &self,
        space: &str,
        hash: &str,
        bytes: u64,
        now_millis: u64,
        pending: bool,
    ) -> Result<(), CoreError> {
        self.with(|conn| {
            conn.execute(
                "INSERT INTO photos (space, hash, bytes, used, pending) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (space, hash) DO UPDATE SET
                    used = excluded.used, pending = MAX(pending, excluded.pending)",
                rusqlite::params![
                    space,
                    hash,
                    bytes.min(i64::MAX as u64) as i64,
                    now_millis.min(i64::MAX as u64) as i64,
                    pending
                ],
            )
        })?;
        Ok(())
    }

    /// The photos of a space that the server has not got yet, oldest first.
    pub fn photos_waiting(&self, space: &str) -> Result<Vec<String>, CoreError> {
        self.with(|conn| {
            conn.prepare("SELECT hash FROM photos WHERE space = ?1 AND pending = 1 ORDER BY rowid")?
                .query_map([space], |row| row.get(0))?
                .collect()
        })
    }

    /// The photo no longer waits: the server has it, or will not take it.
    pub fn photo_settled(&self, space: &str, hash: &str) -> Result<(), CoreError> {
        self.with(|conn| {
            conn.execute(
                "UPDATE photos SET pending = 0 WHERE space = ?1 AND hash = ?2",
                [space, hash],
            )
        })?;
        Ok(())
    }

    pub fn photo_forget(&self, space: &str, hash: &str) -> Result<(), CoreError> {
        self.with(|conn| {
            conn.execute(
                "DELETE FROM photos WHERE space = ?1 AND hash = ?2",
                [space, hash],
            )
        })?;
        Ok(())
    }

    /// Forgets every photo of the spaces not in `keep`. Returns those
    /// spaces.
    pub fn photos_forget_spaces_but(&self, keep: &[String]) -> Result<Vec<String>, CoreError> {
        self.with(|conn| {
            let held: Vec<String> = conn
                .prepare("SELECT DISTINCT space FROM photos")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            let gone: Vec<String> = held.into_iter().filter(|s| !keep.contains(s)).collect();
            for space in &gone {
                conn.execute("DELETE FROM photos WHERE space = ?1", [space])?;
            }
            Ok(gone)
        })
    }

    /// Drops the photos that were used longest ago, those the server has
    /// got only, until the rest weighs at most `limit` bytes. Returns what
    /// was dropped.
    pub fn photos_evict(&self, limit: u64) -> Result<Vec<(String, String)>, CoreError> {
        self.with(|conn| {
            let tx = conn.unchecked_transaction()?;
            let total: i64 =
                tx.query_row("SELECT COALESCE(SUM(bytes), 0) FROM photos", [], |r| {
                    r.get(0)
                })?;
            let mut excess = (total.max(0) as u64).saturating_sub(limit);
            let mut dropped = Vec::new();
            if excess > 0 {
                let candidates = tx
                    .prepare(
                        "SELECT space, hash, bytes FROM photos WHERE pending = 0
                         ORDER BY used, rowid",
                    )?
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                for (space, hash, bytes) in candidates {
                    if excess == 0 {
                        break;
                    }
                    tx.execute(
                        "DELETE FROM photos WHERE space = ?1 AND hash = ?2",
                        [&space, &hash],
                    )?;
                    excess = excess.saturating_sub(bytes.max(0) as u64);
                    dropped.push((space, hash));
                }
            }
            tx.commit()?;
            Ok(dropped)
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

    fn set(local: &Local, record: &str, field: &str, value: &str) {
        let change = Change::Set {
            field: field.to_owned(),
            value: value.into(),
        };
        local.edit("home", record, change, 1_000).unwrap();
    }

    fn shown(local: &Local) -> Vec<(String, String)> {
        local
            .records("home")
            .unwrap()
            .iter()
            .flat_map(|(id, record)| {
                record
                    .live()
                    .map(|(field, value)| (format!("{id}.{field}"), value.to_string()))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn edits_can_be_taken_back() {
        let local = Local::open(":memory:").unwrap();
        set(&local, "milk", "name", "Milk");
        set(&local, "milk", "place", "fridge");
        let before = shown(&local);

        // Changed, given a new field, deleted, and a record that is new.
        let mark = local.mark();
        set(&local, "milk", "name", "Oat milk");
        set(&local, "milk", "note", "half full");
        local.edit("home", "milk", Change::Delete, 1_000).unwrap();
        set(&local, "eggs", "name", "Eggs");
        assert_eq!(shown(&local).len(), 1);
        local.undo_to(mark, 1_000).unwrap();
        assert_eq!(shown(&local), before);

        // Taking it back travels to the others like any edit.
        let (ops, _) = local.outbox("home", 100).unwrap();
        assert!(ops.len() > 6);
        // A second time there is nothing left to take back.
        local.undo_to(mark, 1_000).unwrap();
        assert_eq!(shown(&local), before);
    }

    #[test]
    fn taking_back_leaves_what_others_wrote_meanwhile() {
        let local = Local::open(":memory:").unwrap();
        set(&local, "milk", "name", "Milk");
        let mark = local.mark();
        set(&local, "milk", "name", "Oat milk");
        let theirs = Op {
            record: "milk".to_owned(),
            stamp: Stamp {
                millis: 2_000,
                counter: 0,
                device: 7,
            },
            change: Change::Set {
                field: "note".to_owned(),
                value: "from Grace".into(),
            },
        };
        local.receive("home", &[theirs], 1, 0, 2_000).unwrap();
        local.undo_to(mark, 3_000).unwrap();
        assert_eq!(
            shown(&local),
            [
                ("milk.name".to_owned(), "\"Milk\"".to_owned()),
                ("milk.note".to_owned(), "\"from Grace\"".to_owned()),
            ]
        );
    }

    #[test]
    fn a_forgotten_space_leaves_nothing_behind_and_the_others_stay() {
        let local = Local::open(":memory:").unwrap();
        local
            .edit(
                "gone",
                "milk",
                Change::Set {
                    field: "name".to_owned(),
                    value: "Milk".into(),
                },
                1_000,
            )
            .unwrap();
        local.edit("gone", "milk", Change::Delete, 1_000).unwrap();
        local
            .edit(
                "kept",
                "eggs",
                Change::Set {
                    field: "name".to_owned(),
                    value: "Eggs".into(),
                },
                1_000,
            )
            .unwrap();
        local.receive("gone", &[], 7, 0, 1_000).unwrap();
        assert_eq!(local.cursor("gone").unwrap(), 7);

        local.forget_space("gone").unwrap();

        assert!(local.records("gone").unwrap().is_empty());
        assert!(local.outbox("gone", 100).unwrap().0.is_empty());
        assert_eq!(local.cursor("gone").unwrap(), 0);
        assert_eq!(local.records("kept").unwrap().len(), 1);
        assert_eq!(local.outbox("kept", 100).unwrap().0.len(), 1);
        assert_eq!(local.waiting().unwrap(), 1);
        // Taking edits back does not bring the space's records back.
        local.undo_to(0, 2_000).unwrap();
        assert!(local.records("gone").unwrap().is_empty());
        assert!(local.outbox("gone", 100).unwrap().0.is_empty());
    }

    #[test]
    fn a_vault_takes_sealed_edits_only_and_they_are_not_journalled() {
        let local = Local::open(":memory:").unwrap();
        let vault = || -> HashSet<String> { ["vault".to_owned()].into() };
        let set = |field: &str| Change::Set {
            field: field.to_owned(),
            value: "x".into(),
        };
        // Before it is known as a vault, a space is an ordinary one, and
        // `edit_with` is for vaults.
        assert!(
            local
                .edit_with("vault", "r", 1_000, |_, _| Ok(set("a")))
                .is_err()
        );
        local.set_vaults(vault(), HashSet::new());
        assert!(matches!(
            local.edit("vault", "r", set("a"), 1_000),
            Err(CoreError::Invalid { .. })
        ));
        assert!(matches!(
            local.edit_all("vault", "r", vec![set("a")], 1_000),
            Err(CoreError::Invalid { .. })
        ));
        assert_eq!(local.waiting().unwrap(), 0);

        let mark = local.mark();
        local
            .edit_with("vault", "r", 1_000, |stamp, held| {
                assert!(held.is_gone());
                assert_eq!(stamp.millis, 1_000);
                Ok(set("slot"))
            })
            .unwrap();
        assert_eq!(local.mark(), mark);
        assert_eq!(local.records("vault").unwrap().len(), 1);
        assert_eq!(local.waiting().unwrap(), 1);
        local.undo_to(mark, 2_000).unwrap();
        assert_eq!(local.records("vault").unwrap().len(), 1);

        // A refusal leaves no trace: no record, no outbox row, no stamp.
        let refusal = CoreError::Invalid {
            reason: "no".to_owned(),
        };
        let refused = local.edit_with("vault", "s", 5_000, |_, _| Err(refusal.clone()));
        assert_eq!(refused, Err(refusal));
        assert_eq!(local.records("vault").unwrap().len(), 1);
        assert_eq!(local.waiting().unwrap(), 1);
        local
            .edit_with("vault", "s", 1_000, |stamp, _| {
                assert_eq!(stamp.millis, 1_000);
                Ok(set("slot"))
            })
            .unwrap();
    }

    #[test]
    fn restarting_a_vault_queues_what_it_holds_only_if_this_person_keeps_it() {
        let local = Local::open(":memory:").unwrap();
        let spaces: HashSet<String> = ["kept".to_owned(), "read".to_owned()].into();
        local.set_vaults(spaces, ["kept".to_owned()].into());
        let slot = || Change::Set {
            field: "slot".to_owned(),
            value: "x".into(),
        };
        for space in ["kept", "read"] {
            local
                .edit_with(space, "r", 1_000, |_, _| Ok(slot()))
                .unwrap();
            // The server took it: the outbox is empty, the cursor moved.
            local.receive(space, &[], 9, i64::MAX, 2_000).unwrap();
            assert_eq!(local.cursor(space).unwrap(), 9);
        }
        assert_eq!(local.waiting().unwrap(), 0);
        assert_eq!(local.restart_vault("read").unwrap(), 0);
        assert_eq!(local.restart_vault("kept").unwrap(), 1);
        assert_eq!(local.waiting().unwrap(), 1);
        // The cursor goes back with it, and doing it again adds nothing.
        assert_eq!(local.cursor("kept").unwrap(), 0);
        assert_eq!(local.restart_vault("kept").unwrap(), 0);
    }
}
