//! Calendars of others: the household subscribes to `.ics` addresses (waste
//! collection, school holidays, a club) and every phone shows their entries
//! among its own, read only, also offline.
//!
//! A subscription is an `outside_calendar` record in the household space:
//! `name`, `url`, `icon` (one of [`outside_icons`]), `who` (person ids; empty
//! is everyone), `remind` (minutes before the start; for all-day entries
//! counted from 09:00 on the first day, like events) and `hidden`. The
//! entries themselves are not records: each phone fetches the file for
//! itself (see `local/outside.rs`) and reads it with
//! [`lafamilia_model::read_calendar`], so nothing of a file travels through
//! the server and the household's records stay small.
//!
//! Fetching goes through the platform's transport like a recipe page does
//! (see [`crate::web`]): `https` only, with the same checks on the address.
//! A failed try keeps what was fetched before, and says what went wrong, so
//! that the app can word it.

use lafamilia_model::{
    ALL_DAY_REMIND_HOUR, Day, MAX_REMIND_MINUTES, MAX_REMINDERS, OutsideError, OutsideOccurrence,
    Time, last_day, local_ms, read_calendar, utc_day,
};
use lafamilia_sync::Record;
use serde_json::{Value, json};
use url::Url;

use crate::calendar::{AgendaKind, Reminder};
use crate::family::now_millis;
use crate::home::{named, text};
use crate::local::Cached;
use crate::platform::HttpHeader;
use crate::web::{Fault, MOST_BODY, check_address, header};
use crate::{Core, CoreError};

const OUTSIDE: &str = "outside_calendar";
/// What a calendar may be marked with, in the order they are shown. The
/// names are the texts `outside_icon_<id>`.
const ICONS: &[&str] = &["waste", "school", "holidays", "sport", "church", "other"];
const MAX_WHO: usize = 64;
const MAX_URL: usize = 2000;
const MS_PER_HOUR: i64 = 3_600_000;
/// A calendar is fetched again when its text is older than this.
const FRESH_HOURS: i64 = 12;
/// After a failed try, a calendar waits this long before the next one,
/// unless a person asks.
const RETRY_MINUTES: i64 = 15;
const PREVIEW_ENTRIES: usize = 5;
const ACCEPT: &str = "text/calendar, text/plain;q=0.8, */*;q=0.5";

/// What a subscription can be marked with, in the order they are shown.
#[cfg_attr(feature = "uniffi", uniffi::export)]
pub fn outside_icons() -> Vec<String> {
    ICONS.iter().map(|icon| (*icon).to_owned()).collect()
}

/// Why a calendar of others could not be fetched or read, as the app words
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum OutsideProblem {
    /// No answer: no connection, no such host, a timeout.
    Unreachable,
    /// The address, or a redirect, is not `https`.
    Insecure,
    /// The address leads to a device at home, has a password or a port.
    Refused,
    /// The address sent us on too many times, or nowhere.
    Redirects,
    /// The server answered with something other than a calendar: 404,
    /// 403, 500 ...
    Answered { status: u16 },
    /// The answer is no calendar file.
    NotACalendar,
    /// The file is larger than 4 MB.
    TooLarge,
    /// The file holds more than 5000 events.
    TooManyEvents,
}

impl OutsideProblem {
    fn code(self) -> String {
        match self {
            Self::Unreachable => "unreachable".to_owned(),
            Self::Insecure => "insecure".to_owned(),
            Self::Refused => "refused".to_owned(),
            Self::Redirects => "redirects".to_owned(),
            Self::Answered { status } => format!("answered:{status}"),
            Self::NotACalendar => "not_a_calendar".to_owned(),
            Self::TooLarge => "too_large".to_owned(),
            Self::TooManyEvents => "too_many_events".to_owned(),
        }
    }

    fn from_code(code: &str) -> Option<Self> {
        Some(match code {
            "unreachable" => Self::Unreachable,
            "insecure" => Self::Insecure,
            "refused" => Self::Refused,
            "redirects" => Self::Redirects,
            "not_a_calendar" => Self::NotACalendar,
            "too_large" => Self::TooLarge,
            "too_many_events" => Self::TooManyEvents,
            other => Self::Answered {
                status: other.strip_prefix("answered:")?.parse().ok()?,
            },
        })
    }
}

impl From<Fault> for OutsideProblem {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Insecure => Self::Insecure,
            Fault::BadAddress | Fault::Credentials | Fault::Port | Fault::Device => Self::Refused,
            Fault::Nowhere | Fault::Redirects => Self::Redirects,
            Fault::Offline(_) => Self::Unreachable,
        }
    }
}

impl From<OutsideError> for OutsideProblem {
    fn from(error: OutsideError) -> Self {
        match error {
            OutsideError::TooLarge => Self::TooLarge,
            OutsideError::NotACalendar => Self::NotACalendar,
            OutsideError::TooManyEvents => Self::TooManyEvents,
        }
    }
}

/// A subscription, to show and to edit.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OutsideInfo {
    pub id: String,
    pub name: String,
    /// `https`, whatever was typed (`webcal://` becomes `https://`).
    pub url: String,
    /// One of [`outside_icons`].
    pub icon: String,
    /// Person ids it concerns; empty is everyone.
    pub who: Vec<String>,
    /// Minutes before the start; for all-day entries counted from 09:00 on
    /// the first day.
    pub remind: Vec<u32>,
    /// Kept, but not shown and not reminded of.
    pub hidden: bool,
    /// When this phone last fetched the file, or asked and heard that it
    /// had not changed, in UTC milliseconds. `None`: never; the calendar
    /// shows nothing yet.
    pub fetched_ms: Option<i64>,
    /// What went wrong the last time this phone tried. The entries of an
    /// earlier try are still shown.
    pub problem: Option<OutsideProblem>,
    /// How many events the file this phone holds has.
    pub events: u32,
    /// How many of them repeat by a rule that is not understood, and show
    /// their first occurrence only.
    pub simplified: u32,
}

/// What a person typed into the form of a subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OutsideDraft {
    /// Empty for a new one.
    pub id: String,
    pub name: String,
    /// `https://` or `webcal://`.
    pub url: String,
    /// One of [`outside_icons`].
    pub icon: String,
    pub who: Vec<String>,
    pub remind: Vec<u32>,
    pub hidden: bool,
}

/// One entry of a calendar that is not subscribed to yet.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OutsidePreviewEntry {
    pub title: String,
    pub place: String,
    pub all_day: bool,
    /// UTC milliseconds. All-day: midnight UTC of the first day, and of the
    /// day after the last one.
    pub start_ms: i64,
    pub end_ms: i64,
    /// The first and last day, in UTC.
    pub first_day: String,
    pub last_day: String,
    pub repeats: bool,
}

/// What is behind an address.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct OutsidePreview {
    /// The name the file gives itself; may be empty.
    pub name: String,
    /// How many events the file has; a repeating one counts once.
    pub count: u32,
    /// How many of them repeat by a rule that is not understood.
    pub simplified: u32,
    /// The first five that have not ended yet, with times in UTC.
    pub next: Vec<OutsidePreviewEntry>,
}

/// A subscription, as its record says.
#[derive(Debug, Clone)]
pub(crate) struct Subscription {
    pub id: String,
    pub(crate) name: String,
    url: String,
    pub(crate) icon: String,
    pub who: Vec<String>,
    remind: Vec<u32>,
    pub hidden: bool,
}

impl Subscription {
    fn read(id: &str, record: &Record) -> Option<Self> {
        let list = |field: &str| record.get(field).and_then(Value::as_array).cloned();
        let mut remind: Vec<u32> = list("remind")
            .unwrap_or_default()
            .iter()
            .filter_map(|v| u32::try_from(v.as_u64()?).ok())
            .filter(|m| *m <= MAX_REMIND_MINUTES)
            .collect();
        remind.sort_unstable();
        remind.dedup();
        remind.truncate(MAX_REMINDERS);
        let icon = text(record, "icon").filter(|icon| ICONS.contains(&icon.as_str()));
        Some(Self {
            id: id.to_owned(),
            name: text(record, "name")?,
            url: text(record, "url").filter(|url| !url.is_empty())?,
            icon: icon.unwrap_or_else(|| "other".to_owned()),
            who: list("who")
                .unwrap_or_default()
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            remind,
            hidden: record.get("hidden").and_then(Value::as_bool) == Some(true),
        })
    }

    fn concerns(&self, person: &str) -> bool {
        self.who.is_empty() || self.who.iter().any(|who| who == person)
    }
}

fn invalid(reason: impl Into<String>) -> CoreError {
    CoreError::Invalid {
        reason: reason.into(),
    }
}

/// The address a person typed, as an `https` address that may be fetched.
/// `webcal://` is `https://`; plain `http` is refused.
fn outside_url(typed: &str) -> Result<Url, CoreError> {
    let typed = typed.trim();
    if typed.len() > MAX_URL {
        return Err(invalid(format!(
            "an address has at most {MAX_URL} characters"
        )));
    }
    let lower = typed.to_ascii_lowercase();
    let typed = ["webcals://", "webcal://"]
        .iter()
        .find(|scheme| lower.starts_with(**scheme))
        .map_or_else(
            || typed.to_owned(),
            |scheme| format!("https://{}", &typed[scheme.len()..]),
        );
    let mut url = Url::parse(&typed).map_err(|_| CoreError::BadAddress)?;
    match url.scheme() {
        "https" => {}
        "http" => return Err(CoreError::Insecure),
        _ => return Err(CoreError::BadAddress),
    }
    url.set_fragment(None);
    check_address(&url)?;
    Ok(url)
}

type Checked = (String, String, String, Vec<String>, Vec<u32>);

/// What a draft says, checked: the name, the address, the icon, who it
/// concerns and when to remind.
fn checked(draft: &OutsideDraft) -> Result<Checked, CoreError> {
    let url = outside_url(&draft.url)?.to_string();
    let icon = draft.icon.trim();
    if !ICONS.contains(&icon) {
        return Err(invalid("that is not one of the icons of a calendar"));
    }
    let mut who = draft.who.clone();
    who.sort();
    who.dedup();
    if who.len() > MAX_WHO || who.iter().any(|id| id.is_empty() || id.len() > 64) {
        return Err(invalid("a calendar concerns at most 64 people"));
    }
    let mut remind = draft.remind.clone();
    remind.sort_unstable();
    remind.dedup();
    if remind.len() > MAX_REMINDERS || remind.last().is_some_and(|m| *m > MAX_REMIND_MINUTES) {
        return Err(invalid(format!(
            "a calendar has at most {MAX_REMINDERS} reminders, each at most 28 days ahead"
        )));
    }
    Ok((named(&draft.name)?, url, icon.to_owned(), who, remind))
}

impl Core {
    fn subscriptions(&self, space: &str) -> Result<Vec<Subscription>, CoreError> {
        Ok(self
            .of_kind(space, OUTSIDE)?
            .iter()
            .filter_map(|(id, record)| Subscription::read(id, record))
            .collect())
    }

    /// What the subscriptions show from `from` to `to` in `zone`, each with
    /// what this phone has fetched for it. Hidden ones and those not
    /// fetched yet are left out.
    pub(crate) fn outside_shown(
        &self,
        space: &str,
        from: Day,
        to: Day,
        zone: &str,
    ) -> Result<Vec<(Subscription, Vec<OutsideOccurrence>)>, CoreError> {
        let mut shown = Vec::new();
        for sub in self.subscriptions(space)?.into_iter().filter(|s| !s.hidden) {
            if let Some(calendar) = self.local.outside_calendar(space, &sub.id, &sub.url)? {
                let occurrences = calendar.occurrences(from, to, zone);
                shown.push((sub, occurrences));
            }
        }
        Ok(shown)
    }

    /// The reminders of the subscriptions for `person` that are due in
    /// `from_ms..to_ms`.
    pub(crate) fn outside_reminders(
        &self,
        space: &str,
        person: &str,
        from_ms: i64,
        to_ms: i64,
        zone: &str,
    ) -> Result<Vec<Reminder>, CoreError> {
        let nine = Time::new(ALL_DAY_REMIND_HOUR, 0).expect("09:00 is a time");
        let mut reminders = Vec::new();
        for sub in self.subscriptions(space)? {
            let Some(latest) = sub.remind.last() else {
                continue;
            };
            if sub.hidden || !sub.concerns(person) {
                continue;
            }
            // A day of zone offset either way, and the longest lead.
            let first = utc_day(from_ms).and_then(|d| d.plus_days(-2));
            let last = utc_day(to_ms.saturating_add(i64::from(*latest) * 60_000))
                .and_then(|d| d.plus_days(2));
            let (Some(first), Some(last)) = (first, last) else {
                continue;
            };
            let Some(calendar) = self.local.outside_calendar(space, &sub.id, &sub.url)? else {
                continue;
            };
            for occurrence in calendar.occurrences(first, last, zone) {
                let shown = occurrence.shown;
                let base = if shown.all_day {
                    local_ms(shown.start, nine, zone)
                } else {
                    Some(shown.start_ms)
                };
                let Some(base) = base else { continue };
                for minutes in &sub.remind {
                    let at_ms = base - i64::from(*minutes) * 60_000;
                    if at_ms >= from_ms && at_ms < to_ms {
                        reminders.push(Reminder {
                            key: format!(
                                "outside:{}:{}:{}:{minutes}",
                                sub.id, occurrence.uid, shown.day
                            ),
                            at_ms,
                            kind: AgendaKind::Outside,
                            id: sub.id.clone(),
                            title: occurrence.title.clone(),
                            place: occurrence.place.clone(),
                            start_ms: shown.start_ms,
                            all_day: shown.all_day,
                            person: String::new(),
                        });
                    }
                }
            }
        }
        Ok(reminders)
    }

    /// Asks for a calendar's file, with what the last answer said to ask
    /// again with.
    async fn outside_answer(&self, sub: &Subscription, prior: Option<&Cached>) -> Answer {
        let Ok(url) = Url::parse(&sub.url) else {
            return Answer::Failed(OutsideProblem::Refused);
        };
        let mut more = Vec::new();
        if let Some(prior) = prior.filter(|prior| prior.body.is_some()) {
            for (name, value) in [
                ("If-None-Match", &prior.etag),
                ("If-Modified-Since", &prior.modified),
            ] {
                if let Some(value) = value {
                    more.push(HttpHeader {
                        name: name.to_owned(),
                        value: value.clone(),
                    });
                }
            }
        }
        let response = match self.fetch(url, ACCEPT, more).await {
            Ok(response) => response,
            Err(fault) => return Answer::Failed(fault.into()),
        };
        if response.status == 304 && prior.is_some_and(|prior| prior.body.is_some()) {
            return Answer::Same;
        }
        if !(200..300).contains(&response.status) {
            return Answer::Failed(OutsideProblem::Answered {
                status: response.status,
            });
        }
        if response.body.len() > MOST_BODY {
            return Answer::Failed(OutsideProblem::TooLarge);
        }
        let body = String::from_utf8_lossy(&response.body).into_owned();
        if let Err(error) = read_calendar(&body) {
            return Answer::Failed(error.into());
        }
        Answer::Fresh {
            body,
            etag: header(&response, "etag").map(str::to_owned),
            modified: header(&response, "last-modified").map(str::to_owned),
        }
    }
}

/// Whether a calendar is to be fetched now: never fetched, older than 12
/// hours, or asked for; but not again within a quarter of an hour of a
/// failed try, unless asked for.
fn due(row: Option<&Cached>, now: i64, force: bool) -> bool {
    let Some(row) = row else { return true };
    if force {
        return true;
    }
    let fresh = row
        .fetched
        .is_some_and(|at| now - at < FRESH_HOURS * MS_PER_HOUR);
    let resting = row.problem.is_some() && now - row.tried < RETRY_MINUTES * 60_000;
    !fresh && !resting
}

/// What a calendar's address answered.
enum Answer {
    /// A calendar file that was read.
    Fresh {
        body: String,
        etag: Option<String>,
        modified: Option<String>,
    },
    /// `304`: the text held is still the text.
    Same,
    Failed(OutsideProblem),
}

fn info_of(sub: Subscription, row: Option<Cached>, parsed: Option<(u32, u32)>) -> OutsideInfo {
    let (events, simplified) = parsed.unwrap_or_default();
    OutsideInfo {
        id: sub.id,
        name: sub.name,
        url: sub.url,
        icon: sub.icon,
        who: sub.who,
        remind: sub.remind,
        hidden: sub.hidden,
        fetched_ms: row.as_ref().and_then(|row| row.fetched),
        problem: row
            .and_then(|row| row.problem)
            .and_then(|code| OutsideProblem::from_code(&code)),
        events,
        simplified,
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// The calendars of others the household subscribes to, by name, with
    /// what this phone knows of each.
    pub fn outside_calendars(&self, space: String) -> Result<Vec<OutsideInfo>, CoreError> {
        let mut found = Vec::new();
        for sub in self.subscriptions(&space)? {
            let row = self
                .local
                .outside_row(&space, &sub.id)?
                .filter(|row| row.url == sub.url);
            let parsed = self
                .local
                .outside_calendar(&space, &sub.id, &sub.url)?
                .map(|calendar| (calendar.events.len() as u32, calendar.simplified));
            found.push(info_of(sub, row, parsed));
        }
        found.sort_by(|a, b| (a.name.to_lowercase(), &a.id).cmp(&(b.name.to_lowercase(), &b.id)));
        Ok(found)
    }

    /// Makes a subscription, or changes the one with `draft.id`, and returns
    /// its id. Only what differs is written. A new address makes the phone
    /// forget what it fetched for the old one; ask
    /// [`Core::refresh_outside_calendars`] (forced) to fetch the new one.
    pub fn save_outside_calendar(
        &self,
        space: String,
        draft: OutsideDraft,
    ) -> Result<String, CoreError> {
        let (name, url, icon, who, remind) = checked(&draft)?;
        let fields = vec![
            ("name", json!(name)),
            ("url", json!(url)),
            ("icon", json!(icon)),
            ("who", json!(who)),
            ("remind", json!(remind)),
            ("hidden", json!(draft.hidden)),
        ];
        if draft.id.is_empty() {
            return self.create(&space, OUTSIDE, fields);
        }
        let record = self.one(&space, OUTSIDE, &draft.id)?;
        if text(&record, "url").as_deref() != Some(url.as_str()) {
            self.local.outside_forget(&space, &draft.id)?;
        }
        let changed: Vec<_> = fields
            .into_iter()
            .filter(|(field, value)| record.get(field) != Some(value))
            .collect();
        self.put(&space, &draft.id, changed)?;
        Ok(draft.id)
    }

    /// Deletes a subscription, and what this phone fetched for it.
    pub fn delete_outside_calendar(&self, space: String, id: String) -> Result<(), CoreError> {
        self.one(&space, OUTSIDE, &id)?;
        self.remove(&space, &id)?;
        self.local.outside_forget(&space, &id)
    }

    /// Fetches the calendars whose text is older than 12 hours, or all of
    /// them when `force`, and returns how many got other entries than they
    /// had. A calendar that failed to be fetched keeps its entries and says
    /// why in [`OutsideInfo::problem`]; it is asked again after a quarter of
    /// an hour. Each phone fetches for itself: an `ETag` or `Last-Modified`
    /// the server gave is sent back, so that an unchanged file costs a
    /// `304`.
    pub async fn refresh_outside_calendars(
        &self,
        space: String,
        force: bool,
    ) -> Result<u32, CoreError> {
        let subs = self.subscriptions(&space)?;
        // Subscriptions deleted on another phone leave their text here.
        let ids: Vec<String> = subs.iter().map(|sub| sub.id.clone()).collect();
        self.local.outside_keep(&space, &ids)?;
        let mut changed = 0;
        for sub in subs {
            let prior = self.local.outside_row(&space, &sub.id)?;
            let prior = match prior {
                Some(row) if row.url != sub.url => {
                    self.local.outside_forget(&space, &sub.id)?;
                    None
                }
                other => other,
            };
            let now = now_millis() as i64;
            if !due(prior.as_ref(), now, force) {
                continue;
            }
            let held = prior.clone().unwrap_or(Cached {
                url: sub.url.clone(),
                body: None,
                etag: None,
                modified: None,
                fetched: None,
                tried: now,
                problem: None,
            });
            let row = match self.outside_answer(&sub, prior.as_ref()).await {
                Answer::Fresh {
                    body,
                    etag,
                    modified,
                } => {
                    if held.body.as_ref() != Some(&body) {
                        changed += 1;
                    }
                    Cached {
                        body: Some(body),
                        etag,
                        modified,
                        fetched: Some(now),
                        tried: now,
                        problem: None,
                        ..held
                    }
                }
                Answer::Same => Cached {
                    fetched: Some(now),
                    tried: now,
                    problem: None,
                    ..held
                },
                Answer::Failed(problem) => Cached {
                    tried: now,
                    problem: Some(problem.code()),
                    ..held
                },
            };
            self.local.outside_store(&space, &sub.id, &row)?;
        }
        Ok(changed)
    }

    /// What is behind an address, before it is saved: the calendar's own
    /// name, how many events it has and the next five. Nothing is stored.
    /// Times are in UTC.
    pub async fn preview_outside_calendar(&self, url: String) -> Result<OutsidePreview, CoreError> {
        let url = outside_url(&url)?;
        let response = self.fetch(url, ACCEPT, Vec::new()).await?;
        if !(200..300).contains(&response.status) {
            return Err(invalid(format!(
                "the address answered {} instead of a calendar",
                response.status
            )));
        }
        if response.body.len() > MOST_BODY {
            return Err(invalid(OutsideError::TooLarge.to_string()));
        }
        let calendar = read_calendar(&String::from_utf8_lossy(&response.body))
            .map_err(|error| invalid(error.to_string()))?;
        let now = now_millis() as i64;
        let next = match utc_day(now) {
            Some(today) => calendar
                .occurrences(today, today.plus_days(400).unwrap_or(Day::MAX), "UTC")
                .into_iter()
                .filter(|o| o.shown.end_ms > now)
                .take(PREVIEW_ENTRIES)
                .map(|o| OutsidePreviewEntry {
                    all_day: o.shown.all_day,
                    start_ms: o.shown.start_ms,
                    end_ms: o.shown.end_ms,
                    first_day: o.shown.start.to_string(),
                    last_day: last_day(&o.shown).to_string(),
                    repeats: o.repeats,
                    title: o.title,
                    place: o.place,
                })
                .collect(),
            None => Vec::new(),
        };
        Ok(OutsidePreview {
            name: calendar.name.clone(),
            count: calendar.events.len() as u32,
            simplified: calendar.simplified,
            next,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(fetched: Option<i64>, tried: i64, problem: Option<&str>) -> Cached {
        Cached {
            url: "https://x.example/k.ics".to_owned(),
            body: fetched.map(|_| String::new()),
            etag: None,
            modified: None,
            fetched,
            tried,
            problem: problem.map(str::to_owned),
        }
    }

    #[test]
    fn a_calendar_is_due_after_twelve_hours_or_when_asked() {
        let hour = MS_PER_HOUR;
        let now = 100 * hour;
        assert!(due(None, now, false));
        assert!(!due(
            Some(&row(Some(now - 11 * hour), now - 11 * hour, None)),
            now,
            false
        ));
        assert!(due(
            Some(&row(Some(now - 12 * hour), now - 12 * hour, None)),
            now,
            false
        ));
        assert!(due(
            Some(&row(Some(now - hour), now - hour, None)),
            now,
            true
        ));
    }

    #[test]
    fn a_failed_try_rests_a_quarter_of_an_hour() {
        let now = 100 * MS_PER_HOUR;
        let old = Some(now - 30 * MS_PER_HOUR);
        let failed = |ago: i64| row(old, now - ago * 60_000, Some("unreachable"));
        assert!(!due(Some(&failed(14)), now, false));
        assert!(due(Some(&failed(15)), now, false));
        assert!(due(Some(&failed(1)), now, true));
        // Never fetched, and failed just now.
        assert!(!due(
            Some(&row(None, now - 60_000, Some("answered:404"))),
            now,
            false
        ));
    }

    #[test]
    fn problems_are_kept_as_codes_and_read_back() {
        for problem in [
            OutsideProblem::Unreachable,
            OutsideProblem::Insecure,
            OutsideProblem::Refused,
            OutsideProblem::Redirects,
            OutsideProblem::Answered { status: 503 },
            OutsideProblem::NotACalendar,
            OutsideProblem::TooLarge,
            OutsideProblem::TooManyEvents,
        ] {
            assert_eq!(OutsideProblem::from_code(&problem.code()), Some(problem));
        }
        assert_eq!(OutsideProblem::from_code("nonsense"), None);
    }

    #[test]
    fn webcal_addresses_become_https_and_plain_http_is_refused() {
        assert_eq!(
            outside_url(" WebCal://a.example/k.ics ").unwrap().as_str(),
            "https://a.example/k.ics"
        );
        assert_eq!(
            outside_url("webcals://a.example/k.ics").unwrap().as_str(),
            "https://a.example/k.ics"
        );
        assert_eq!(
            outside_url("http://a.example/k.ics"),
            Err(CoreError::Insecure)
        );
    }
}
