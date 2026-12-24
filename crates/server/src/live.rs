//! Telling devices when to sync.
//!
//! `GET /v1/live` is a Server-Sent Events stream (ADR 0007). It carries no
//! data worth keeping: the first event is `hello`, then `changed` follows
//! every sync that stored something new in a space the listener belongs to,
//! and `household` follows a change of one of the listener's households: a
//! person joining, leaving or being removed, a new name or role. A listener that fell behind gets one `resync`. The client
//! answers all of them the same way: it syncs.
//!
//! Who hears what is decided when the event is sent, from the database, so a
//! person who left a space while connected stops hearing about it. A vault
//! (docs/health-vaults.md) is told as a space is, to those who hold a grant
//! to it; for that reason a vault's deletion reaches nobody, as its grants
//! are gone by then.
//!
//! The same notices wake phones whose app is closed, by Web Push (`push`).

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::IntoResponse;
use axum::response::sse::{Event, Sse};
use futures_util::stream;
use lafamilia_api::{HouseholdChanged, SpaceChanged, live_events};
use tokio::sync::{Notify, broadcast, watch};
use tokio::time::MissedTickBehavior;

use crate::AppState;
use crate::auth::Caller;
use crate::error::ApiError;
use crate::{family, store, vaults};

/// How many streams a person may keep open; the oldest is closed for a
/// seventh.
pub const MAX_STREAMS: usize = 6;
/// How often a quiet stream says so, and is checked to still be allowed.
pub const KEEP_ALIVE: Duration = Duration::from_secs(25);
/// How many notices wait for a slow listener before it is sent `resync`.
const BACKLOG: usize = 256;

/// What happened, and who caused it.
#[derive(Debug, Clone)]
pub(crate) struct Notice {
    pub(crate) what: What,
    /// The grant of the device that caused it: it knows already.
    pub(crate) origin: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum What {
    Changed {
        space: String,
    },
    /// `left` is somebody who no longer belongs, and hears it all the same.
    Household {
        household: String,
        left: Option<String>,
    },
}

/// A person's open streams, oldest first, each with the sign-in it belongs to
/// and how to close it.
type Streams = VecDeque<(u64, String, Arc<Notify>)>;

/// The open streams and what is sent into them. Lives in
/// [`AppState`](crate::AppState).
pub struct Live {
    sender: broadcast::Sender<Notice>,
    open: Mutex<HashMap<String, Streams>>,
    next_id: AtomicU64,
    keep_alive_millis: AtomicU64,
    stopped: watch::Sender<bool>,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            sender: broadcast::channel(BACKLOG).0,
            open: Mutex::default(),
            next_id: AtomicU64::new(1),
            keep_alive_millis: AtomicU64::new(KEEP_ALIVE.as_millis() as u64),
            stopped: watch::channel(false).0,
        }
    }
}

impl Live {
    /// New operations arrived in a space.
    pub(crate) fn changed(&self, space: &str, origin: &str) {
        // Nobody listening is not an error.
        let _ = self.sender.send(Notice {
            what: What::Changed {
                space: space.to_owned(),
            },
            origin: Some(origin.to_owned()),
        });
    }

    /// A household has a new member (or is new).
    pub(crate) fn household(&self, household: &str, origin: &str) {
        let _ = self.sender.send(Notice {
            what: What::Household {
                household: household.to_owned(),
                left: None,
            },
            origin: Some(origin.to_owned()),
        });
    }

    /// A member left a household or was removed from it. They are not a
    /// member any more, so they are named to hear it.
    pub(crate) fn household_left(&self, household: &str, person: &str, origin: &str) {
        let _ = self.sender.send(Notice {
            what: What::Household {
                household: household.to_owned(),
                left: Some(person.to_owned()),
            },
            origin: Some(origin.to_owned()),
        });
    }

    /// Ends every open stream and every one opened later, so that a
    /// graceful shutdown does not wait for them.
    pub fn stop(&self) {
        self.stopped.send_replace(true);
    }

    /// Changes how often streams check in, for tests.
    pub fn set_keep_alive(&self, every: Duration) {
        self.keep_alive_millis
            .store(every.as_millis().max(1) as u64, Ordering::Relaxed);
    }

    /// How many streams a person has open.
    pub fn open_streams(&self, person: &str) -> usize {
        self.open
            .lock()
            .unwrap()
            .get(person)
            .map_or(0, VecDeque::len)
    }

    /// Whether the sign-in has a stream open: its device is in the app and
    /// needs no push.
    pub(crate) fn has_stream(&self, grant: &str) -> bool {
        self.open
            .lock()
            .unwrap()
            .values()
            .any(|streams| streams.iter().any(|(_, g, _)| g == grant))
    }

    /// Every notice from now on, for the push that wakes closed apps.
    pub(crate) fn subscribe(&self) -> broadcast::Receiver<Notice> {
        self.sender.subscribe()
    }

    fn register(self: &Arc<Self>, person: &str, grant: &str) -> Registration {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let closed = Arc::new(Notify::new());
        let mut open = self.open.lock().unwrap();
        let streams = open.entry(person.to_owned()).or_default();
        streams.push_back((id, grant.to_owned(), closed.clone()));
        while streams.len() > MAX_STREAMS {
            if let Some((_, _, oldest)) = streams.pop_front() {
                // A permit is kept, so this works before the stream waits.
                oldest.notify_one();
            }
        }
        Registration {
            live: self.clone(),
            person: person.to_owned(),
            id,
            closed,
        }
    }
}

/// An open stream's place among its person's streams.
struct Registration {
    live: Arc<Live>,
    person: String,
    id: u64,
    closed: Arc<Notify>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        let mut open = self.live.open.lock().unwrap();
        if let Some(streams) = open.get_mut(&self.person) {
            streams.retain(|(id, _, _)| *id != self.id);
            if streams.is_empty() {
                open.remove(&self.person);
            }
        }
    }
}

struct Listener {
    state: AppState,
    person: String,
    grant: String,
    /// When the access token the stream was opened with ends.
    until: i64,
    received: broadcast::Receiver<Notice>,
    stopped: watch::Receiver<bool>,
    check_in: tokio::time::Interval,
    greeted: bool,
    registration: Registration,
}

/// Whether a person belongs to what a notice is about. Open streams and the
/// push for closed apps ask the same question of the database.
pub(crate) fn hears(
    conn: &rusqlite::Connection,
    person: &str,
    what: &What,
) -> rusqlite::Result<bool> {
    match what {
        What::Changed { space } => Ok(family::access(conn, space, person)?.is_some()
            || vaults::access(conn, space, person)?.is_some()),
        What::Household { household, left } => {
            Ok(left.as_deref() == Some(person)
                || family::role_of(conn, household, person)?.is_some())
        }
    }
}

fn event(name: &str, data: &impl serde::Serialize) -> Event {
    Event::default()
        .event(name)
        .json_data(data)
        .unwrap_or_else(|_| Event::default().event(name))
}

impl Listener {
    /// Whether the listener belongs to what the notice is about.
    async fn hears(&self, what: &What) -> bool {
        let person = self.person.clone();
        let what = what.clone();
        let found = self
            .state
            .db
            .call(move |conn| hears(conn, &person, &what))
            .await;
        match found {
            Ok(hears) => hears,
            Err(error) => {
                tracing::warn!(%error, "who hears an event could not be read; it is not sent");
                false
            }
        }
    }

    /// Whether the sign-in the stream belongs to is still good.
    async fn allowed(&self) -> bool {
        let now = self.state.clock.now();
        if now >= self.until {
            return false;
        }
        let (grant, sessions) = (self.grant.clone(), self.state.config.sessions);
        match self
            .state
            .db
            .call(move |conn| store::grant_access_expires(conn, &grant, now, &sessions))
            .await
        {
            Ok(alive) => alive.is_some(),
            Err(error) => {
                tracing::warn!(%error, "a stream's sign-in could not be checked; it is closed");
                false
            }
        }
    }

    /// The next event, or `None` when the stream is over.
    async fn next(mut self) -> Option<(Result<Event, Infallible>, Self)> {
        if !self.greeted {
            self.greeted = true;
            return Some((
                Ok(Event::default().event(live_events::HELLO).data("")),
                self,
            ));
        }
        loop {
            let woken = tokio::select! {
                biased;
                _ = self.stopped.wait_for(|stopped| *stopped) => Wake::Stop,
                () = self.registration.closed.notified() => Wake::Stop,
                _ = self.check_in.tick() => Wake::CheckIn,
                received = self.received.recv() => Wake::Received(received),
            };
            match woken {
                Wake::Stop => return None,
                Wake::CheckIn => {
                    if !self.allowed().await {
                        return None;
                    }
                    return Some((Ok(Event::default().comment("keep-alive")), self));
                }
                Wake::Received(Ok(notice)) => {
                    if notice.origin.as_deref() == Some(self.grant.as_str())
                        || !self.hears(&notice.what).await
                    {
                        continue;
                    }
                    let sent = match &notice.what {
                        What::Changed { space } => event(
                            live_events::CHANGED,
                            &SpaceChanged {
                                space: space.clone(),
                            },
                        ),
                        What::Household { household, .. } => event(
                            live_events::HOUSEHOLD,
                            &HouseholdChanged {
                                household: household.clone(),
                            },
                        ),
                    };
                    return Some((Ok(sent), self));
                }
                Wake::Received(Err(broadcast::error::RecvError::Lagged(_))) => {
                    let resync = Event::default().event(live_events::RESYNC).data("");
                    return Some((Ok(resync), self));
                }
                Wake::Received(Err(broadcast::error::RecvError::Closed)) => return None,
            }
        }
    }
}

enum Wake {
    Stop,
    CheckIn,
    Received(Result<Notice, broadcast::error::RecvError>),
}

/// `GET /v1/live`
pub async fn stream(
    State(state): State<AppState>,
    caller: Caller,
) -> Result<impl IntoResponse, ApiError> {
    let now = state.clock.now();
    let (grant, sessions) = (caller.grant_id.clone(), state.config.sessions);
    let until = state
        .db
        .call(move |conn| store::grant_access_expires(conn, &grant, now, &sessions))
        .await?
        .ok_or_else(ApiError::invalid_token)?;
    // Subscribing comes before anything is read, so that nothing between
    // the two is missed.
    let received = state.live.sender.subscribe();
    let registration = state.live.register(&caller.person.id, &caller.grant_id);
    let every = Duration::from_millis(state.live.keep_alive_millis.load(Ordering::Relaxed));
    let mut check_in = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
    check_in.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let listener = Listener {
        stopped: state.live.stopped.subscribe(),
        state,
        person: caller.person.id,
        grant: caller.grant_id,
        until,
        received,
        check_in,
        greeted: false,
        registration,
    };
    let mut response = Sse::new(stream::unfold(listener, Listener::next)).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert("x-accel-buffering", HeaderValue::from_static("no"));
    Ok(response)
}
