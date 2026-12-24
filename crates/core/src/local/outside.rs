//! The calendars of others as this phone fetched them.
//!
//! A row per subscription holds the text of the last good answer, what the
//! server gave to ask again with (`ETag`, `Last-Modified`), when that was,
//! and how the last try went. The rows are not synced: every phone fetches
//! for itself, so that a phone that is offline shows what it last had.
//! Parsing a file takes longer than reading a row, so the parsed calendar of
//! a row is kept in memory until the row changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lafamilia_model::{OutsideCalendar, read_calendar};
use rusqlite::OptionalExtension;

use super::Local;
use crate::CoreError;

/// A row of `outside_cache`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cached {
    /// The address the text is from. A subscription that has another
    /// address now has no use for it.
    pub url: String,
    pub body: Option<String>,
    pub etag: Option<String>,
    pub modified: Option<String>,
    /// When the text was last fetched or confirmed, UTC milliseconds.
    pub fetched: Option<i64>,
    /// When the last try was, whether it worked or not.
    pub tried: i64,
    /// What went wrong on the last try, as the core words it for itself.
    pub problem: Option<String>,
}

/// Parsed calendars, by space and id, with the address they were read for.
type Held = HashMap<(String, String), (String, Arc<OutsideCalendar>)>;

#[derive(Default)]
pub(super) struct Parsed(Mutex<Held>);

impl Parsed {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn drop_one(&self, space: &str, id: &str) {
        self.held().remove(&(space.to_owned(), id.to_owned()));
    }

    pub(super) fn drop_space(&self, space: &str) {
        self.held().retain(|(held, _), _| held != space);
    }

    pub(super) fn drop_all(&self) {
        self.held().clear();
    }
}

impl Local {
    pub fn outside_row(&self, space: &str, id: &str) -> Result<Option<Cached>, CoreError> {
        self.with(|conn| {
            conn.query_row(
                "SELECT url, body, etag, modified, fetched, tried, problem
                 FROM outside_cache WHERE space = ?1 AND id = ?2",
                [space, id],
                |row| {
                    Ok(Cached {
                        url: row.get(0)?,
                        body: row.get(1)?,
                        etag: row.get(2)?,
                        modified: row.get(3)?,
                        fetched: row.get(4)?,
                        tried: row.get(5)?,
                        problem: row.get(6)?,
                    })
                },
            )
            .optional()
        })
    }

    /// The calendar of a subscription with this address, parsed; `None`
    /// when nothing was fetched for it yet, or only for another address.
    pub fn outside_calendar(
        &self,
        space: &str,
        id: &str,
        url: &str,
    ) -> Result<Option<Arc<OutsideCalendar>>, CoreError> {
        if let Some((held, calendar)) = self
            .parsed
            .held()
            .get(&(space.to_owned(), id.to_owned()))
            .cloned()
            && held == url
        {
            return Ok(Some(calendar));
        }
        let Some(row) = self.outside_row(space, id)? else {
            return Ok(None);
        };
        // The text was checked when it was stored; a failure here is a row
        // from an older version, and counts as nothing fetched.
        let Some(calendar) = row
            .body
            .filter(|_| row.url == url)
            .and_then(|body| read_calendar(&body).ok())
        else {
            return Ok(None);
        };
        let calendar = Arc::new(calendar);
        self.parsed.held().insert(
            (space.to_owned(), id.to_owned()),
            (url.to_owned(), calendar.clone()),
        );
        Ok(Some(calendar))
    }

    /// Keeps a fetched text, and what to ask again with.
    pub fn outside_store(&self, space: &str, id: &str, row: &Cached) -> Result<(), CoreError> {
        self.parsed.drop_one(space, id);
        self.with(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO outside_cache
                 (space, id, url, body, etag, modified, fetched, tried, problem)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![
                    space,
                    id,
                    row.url,
                    row.body,
                    row.etag,
                    row.modified,
                    row.fetched,
                    row.tried,
                    row.problem
                ],
            )
        })?;
        Ok(())
    }

    /// Forgets what was fetched for a subscription.
    pub fn outside_forget(&self, space: &str, id: &str) -> Result<(), CoreError> {
        self.parsed.drop_one(space, id);
        self.with(|conn| {
            conn.execute(
                "DELETE FROM outside_cache WHERE space = ?1 AND id = ?2",
                [space, id],
            )
        })?;
        Ok(())
    }

    /// Forgets what was fetched for the subscriptions of a space that are
    /// not in `keep`: they were deleted on another phone.
    pub fn outside_keep(&self, space: &str, keep: &[String]) -> Result<(), CoreError> {
        let held: Vec<String> = self.with(|conn| {
            conn.prepare("SELECT id FROM outside_cache WHERE space = ?1")?
                .query_map([space], |row| row.get(0))?
                .collect()
        })?;
        for id in held.iter().filter(|id| !keep.contains(id)) {
            self.outside_forget(space, id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "BEGIN:VCALENDAR\nBEGIN:VEVENT\nUID:a\nDTSTART;VALUE=DATE:20270105\n\
        SUMMARY:A\nEND:VEVENT\nEND:VCALENDAR\n";
    const URL: &str = "https://a.example/k.ics";

    fn row(url: &str) -> Cached {
        Cached {
            url: url.to_owned(),
            body: Some(FILE.to_owned()),
            etag: Some("\"1\"".to_owned()),
            modified: None,
            fetched: Some(5),
            tried: 5,
            problem: None,
        }
    }

    #[test]
    fn a_row_comes_back_and_is_read_once_until_it_changes() {
        let local = Local::open(":memory:").unwrap();
        assert_eq!(local.outside_calendar("s", "c", URL).unwrap(), None);
        local.outside_store("s", "c", &row(URL)).unwrap();
        assert_eq!(local.outside_row("s", "c").unwrap(), Some(row(URL)));
        let first = local.outside_calendar("s", "c", URL).unwrap().unwrap();
        let second = local.outside_calendar("s", "c", URL).unwrap().unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        // Another address has no use for the text.
        assert_eq!(
            local
                .outside_calendar("s", "c", "https://b.example/k.ics")
                .unwrap(),
            None
        );
        // A changed row is read again.
        let mut changed = row(URL);
        changed.body = Some(FILE.replace("SUMMARY:A", "SUMMARY:B"));
        local.outside_store("s", "c", &changed).unwrap();
        let third = local.outside_calendar("s", "c", URL).unwrap().unwrap();
        assert!(!Arc::ptr_eq(&first, &third));
        assert_eq!(third.events[0].title, "B");
    }

    #[test]
    fn leaving_a_space_and_signing_out_take_the_rows_with_them() {
        let local = Local::open(":memory:").unwrap();
        for (space, id) in [("s", "a"), ("s", "b"), ("t", "a")] {
            local.outside_store(space, id, &row(URL)).unwrap();
            local.outside_calendar(space, id, URL).unwrap().unwrap();
        }
        local.forget_space("s").unwrap();
        assert_eq!(local.outside_row("s", "a").unwrap(), None);
        assert_eq!(local.outside_calendar("s", "b", URL).unwrap(), None);
        assert!(local.outside_row("t", "a").unwrap().is_some());
        assert!(local.outside_calendar("t", "a", URL).unwrap().is_some());
        local.clear_family().unwrap();
        assert_eq!(local.outside_row("t", "a").unwrap(), None);
        assert_eq!(local.outside_calendar("t", "a", URL).unwrap(), None);
    }

    #[test]
    fn rows_of_subscriptions_that_are_gone_are_dropped() {
        let local = Local::open(":memory:").unwrap();
        for id in ["a", "b", "c"] {
            local.outside_store("s", id, &row(URL)).unwrap();
        }
        local.outside_keep("s", &["b".to_owned()]).unwrap();
        assert_eq!(local.outside_row("s", "a").unwrap(), None);
        assert!(local.outside_row("s", "b").unwrap().is_some());
        assert_eq!(local.outside_row("s", "c").unwrap(), None);
    }
}
