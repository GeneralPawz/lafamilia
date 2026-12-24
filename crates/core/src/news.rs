//! What somebody else has done that a person wants to hear about at once:
//! a task given to them, a chore that waits for their word, a new note.
//!
//! The phone keeps what it has told already. It compares that with how
//! things stand rather than with a time, so nothing is told twice and
//! nothing is missed, however long the phone was away.

use std::collections::BTreeSet;

use crate::home::text;
use crate::tasks::TaskState;
use crate::{Core, CoreError, MemberRole};

pub(crate) const KEY_TOLD: &str = "news_told";
/// From this hour on, and until that one, nobody is told anything: it waits
/// for the morning.
const NIGHT: (u8, u8) = (21, 7);
/// More at once than this is no news but a new phone or a long holiday.
const MOST: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum NewsKind {
    /// Somebody gave the person a task.
    TaskGiven,
    /// A child's chore waits for a grown-up's word.
    ToCheck,
    NotePinned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct NewsItem {
    pub kind: NewsKind,
    pub id: String,
    pub title: String,
    /// Who it comes from; empty when that is not known.
    pub by: String,
}

impl Core {
    /// Everything that could be news now, each with the key it is
    /// remembered by, and whether this phone made it itself.
    fn newsworthy(
        &self,
        space: &str,
        today: &str,
    ) -> Result<Vec<(String, bool, NewsItem)>, CoreError> {
        let me = self.me()?;
        let device = self.local.device()?;
        let records = self.local.records(space)?;
        let mine = |id: &str, field: &str| {
            records
                .iter()
                .find(|(found, _)| found == id)
                .is_some_and(|(_, record)| {
                    record
                        .live_at()
                        .any(|(name, _, stamp)| name == field && stamp.device == device)
                })
        };
        let mut found = Vec::new();
        for task in self.tasks(space.to_owned(), today.to_owned())? {
            if !task.who.contains(&me) {
                continue;
            }
            // Nothing to do about it now, but it was given all the same.
            let idle = matches!(task.state, TaskState::Done | TaskState::Paused);
            found.push((
                format!("task:{}", task.id),
                idle || mine(&task.id, "who"),
                NewsItem {
                    kind: NewsKind::TaskGiven,
                    id: task.id,
                    title: task.name,
                    by: String::new(),
                },
            ));
        }
        let grown_up = self.households()?.iter().any(|household| {
            household.shared_space == space
                && matches!(household.role, MemberRole::Admin | MemberRole::Adult)
        });
        if grown_up {
            for check in self.to_check(space.to_owned())? {
                found.push((
                    format!("check:{}", check.done),
                    check.by == me,
                    NewsItem {
                        kind: NewsKind::ToCheck,
                        id: check.done,
                        title: check.name,
                        by: check.by,
                    },
                ));
            }
        }
        for (id, record) in self.of_kind(space, "note")? {
            let by = text(&record, "author_id").unwrap_or_default();
            found.push((
                format!("note:{id}"),
                by == me,
                NewsItem {
                    kind: NewsKind::NotePinned,
                    title: text(&record, "text").unwrap_or_default(),
                    id,
                    by,
                },
            ));
        }
        Ok(found)
    }

    fn remember_told(&self, now: &[(String, bool, NewsItem)]) -> Result<(), CoreError> {
        // Only what still stands is kept: a task taken away and given
        // again is news again.
        let told: BTreeSet<&str> = now.iter().map(|(key, ..)| key.as_str()).collect();
        self.local.set(KEY_TOLD, &told)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// What to tell the person in a notification now, once. `hour` is the
    /// hour on their clock. Nothing at night, nothing they did themselves,
    /// and nothing the first time a phone looks.
    pub fn news(&self, space: String, today: String, hour: u8) -> Result<Vec<NewsItem>, CoreError> {
        if hour >= NIGHT.0 || hour < NIGHT.1 {
            return Ok(Vec::new());
        }
        let now = self.newsworthy(&space, &today)?;
        let told = self.local.get::<BTreeSet<String>>(KEY_TOLD)?;
        self.remember_told(&now)?;
        let Some(told) = told else {
            return Ok(Vec::new());
        };
        let mut news: Vec<NewsItem> = now
            .into_iter()
            .filter(|(key, own, _)| !own && !told.contains(key))
            .map(|(.., item)| item)
            .collect();
        news.truncate(MOST);
        Ok(news)
    }

    /// The person has the app before them: what is there now needs no
    /// telling any more.
    pub fn news_seen(&self, space: String, today: String) -> Result<(), CoreError> {
        let now = self.newsworthy(&space, &today)?;
        self.remember_told(&now)
    }
}
