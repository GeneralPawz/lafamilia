//! Waking phones whose app is closed (ADR 0010).
//!
//! A phone that has a UnifiedPush distributor gives the server the address
//! its push service accepts messages at (`PUT /v1/push`), one per sign-in.
//! Whenever the live stream's notices go out (ADR 0007), the sign-ins that
//! would hear them, apart from the device that caused them and those with an
//! open stream, get one Web Push message. It is the same few bytes for every
//! reason and says nothing; the phone answers it by syncing, as it answers
//! an event of the stream.
//!
//! Sending never delays a request. The notices are read from the same
//! broadcast channel the streams read, a bounded queue hands messages to a
//! few workers, and a full queue drops the message: the periodic sync of the
//! phone is the net below it. Per sign-in at most one message goes out every
//! [`GAP`]; what comes in meanwhile is one more message at the end of it, so
//! the last change is never left waiting.
//!
//! The endpoint is an address chosen by a member, and the server calls it.
//! So it must be `https`, is never followed to a redirect, and must not lead
//! into the family's own network: the name is resolved by the server's own
//! resolver, which refuses every private, loopback, link-local, multicast and
//! shared address, and the connection goes to an address that passed. Only a
//! host the administrator lists in `push_hosts` (a family's own ntfy) is
//! exempt. The answer's body is never read.

use std::collections::{BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{MAX_PUSH_ENDPOINT_CHARS, PushKey, PushTarget};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use rusqlite::{Connection, params};
use tokio::sync::{OnceCell, broadcast, mpsc};
use tokio::time::Instant;
use url::{Host, Url};

use crate::AppState;
use crate::auth::Caller;
use crate::config::Sessions;
use crate::db::DbError;
use crate::error::ApiError;
use crate::family::bad_request;
use crate::live::{self, Notice};
use crate::secrets::KeyError;
use crate::store;
use crate::webpush::{Receiver, Vapid};

/// What every message holds. It must say nothing: not what changed, not for
/// whom.
const PAYLOAD: &[u8] = b"sync";
/// How long a push service keeps a message for a phone that is off.
const TTL_SECONDS: u32 = 86_400;
/// The least time between two messages to one sign-in.
pub const GAP: Duration = Duration::from_secs(10);
/// How many messages wait for a worker.
const QUEUE: usize = 256;
const WORKERS: usize = 4;
/// After so many failures in a row the sign-in's target is forgotten.
const MAX_FAILURES: i64 = 20;
/// The longest a failing target is left alone.
const MAX_BACKOFF: Duration = Duration::from_secs(6 * 3600);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a VAPID token is good for; the RFC allows a day at most.
const TOKEN_SECONDS: i64 = 12 * 3600;
/// What the sealed VAPID secret is bound to.
const VAPID_CONTEXT: &str = "push:vapid";
const VAPID_META: &str = "push_vapid";

/// A sign-in's place to send messages to.
#[derive(Debug, Clone)]
pub(crate) struct Target {
    grant: String,
    endpoint: String,
    public_key: String,
    auth: String,
}

/// What came of one message.
#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Delivered,
    /// The push service says the endpoint is gone for good (404, 410).
    Gone,
    Failed(String),
}

/// What a worker did to the target's row.
#[derive(Debug, PartialEq, Eq)]
enum Recorded {
    Kept,
    Forgotten,
    /// The target failed this many times in a row.
    Failing(i64),
}

/// When a sign-in was last sent a message, and whether one waits.
#[derive(Default)]
struct Pace {
    last: Option<Instant>,
    /// A message is waiting for the gap to pass; it reads the newest state.
    pending: bool,
    /// After failures: not before.
    quiet_until: Option<Instant>,
}

impl Pace {
    fn earliest(&self, gap: Duration) -> Option<Instant> {
        match (self.last.map(|last| last + gap), self.quiet_until) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }
}

pub struct Push {
    client: reqwest::Client,
    hosts: Arc<BTreeSet<String>>,
    allow_http: bool,
    /// Where members can be reached, for the push services' sake.
    contact: String,
    vapid: OnceCell<Vapid>,
    paces: Mutex<HashMap<String, Pace>>,
    queue: mpsc::Sender<Target>,
    waiting: Mutex<Option<mpsc::Receiver<Target>>>,
    gap_millis: AtomicU64,
}

/// Why an endpoint is not used.
#[derive(Debug, PartialEq, Eq)]
struct Refused(&'static str);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Refused {}

/// Looks names up and refuses those that lead into the family's network.
/// The addresses it returns are the ones the connection is made to, so what
/// was checked is what is used.
struct Guard {
    hosts: Arc<BTreeSet<String>>,
}

impl Resolve for Guard {
    fn resolve(&self, name: Name) -> Resolving {
        let listed = self.hosts.contains(name.as_str());
        Box::pin(async move {
            let found: Vec<SocketAddr> =
                tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.is_empty() {
                return Err(Box::new(Refused("the name has no address")) as _);
            }
            // One address that is not public spoils the name: a service
            // that answers with a mix is no push service.
            if !listed && found.iter().any(|addr| !is_public(addr.ip())) {
                return Err(Box::new(Refused("the name leads into a private network")) as _);
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

impl Push {
    pub(crate) fn new(
        hosts: &[String],
        allow_http: bool,
        public_url: &str,
        extra_ca: Option<&[u8]>,
    ) -> Result<Self, String> {
        let hosts: Arc<BTreeSet<String>> = Arc::new(hosts.iter().cloned().collect());
        let mut builder = reqwest::Client::builder()
            // A push service that redirects is not followed: that is how a
            // server is made to fetch addresses it should not.
            .redirect(reqwest::redirect::Policy::none())
            // The system's proxy would make the connection, and so decide
            // where it goes.
            .no_proxy()
            .dns_resolver(Arc::new(Guard {
                hosts: hosts.clone(),
            }))
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent(concat!("lafamilia-server/", env!("CARGO_PKG_VERSION")));
        if let Some(pem) = extra_ca {
            let certs = reqwest::Certificate::from_pem_bundle(pem)
                .map_err(|e| format!("extra_ca_file: {e}"))?;
            for cert in certs {
                builder = builder.add_root_certificate(cert);
            }
        }
        let client = builder
            .build()
            .map_err(|e| format!("cannot set up the HTTP client for push: {e}"))?;
        let (queue, waiting) = mpsc::channel(QUEUE);
        Ok(Self {
            client,
            hosts,
            allow_http,
            contact: public_url.to_owned(),
            vapid: OnceCell::new(),
            paces: Mutex::default(),
            queue,
            waiting: Mutex::new(Some(waiting)),
            gap_millis: AtomicU64::new(GAP.as_millis() as u64),
        })
    }

    /// Changes the time between two messages to one sign-in, for tests.
    pub fn set_gap(&self, gap: Duration) {
        self.gap_millis
            .store(gap.as_millis().max(1) as u64, Ordering::Relaxed);
    }

    fn gap(&self) -> Duration {
        Duration::from_millis(self.gap_millis.load(Ordering::Relaxed))
    }

    /// The address as it will be used, or why it will not be. Names are
    /// checked when they are looked up, at every message.
    fn check_endpoint(&self, text: &str) -> Result<Url, Refused> {
        if text.len() > MAX_PUSH_ENDPOINT_CHARS {
            return Err(Refused("the endpoint is too long"));
        }
        let url = Url::parse(text).map_err(|_| Refused("the endpoint is no address"))?;
        let host = url.host().ok_or(Refused("the endpoint has no host"))?;
        let listed = self.hosts.contains(&host.to_string().to_ascii_lowercase());
        match url.scheme() {
            "https" => {}
            // Only for a development setup and a host the administrator
            // trusts: nothing sensitive crosses the wire (the message is
            // encrypted), but the address is a promise of https.
            "http" if self.allow_http && listed => {}
            _ => return Err(Refused("the endpoint must be an https address")),
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err(Refused("the endpoint must not hold a password"));
        }
        let literal = match host {
            Host::Ipv4(ip) => Some(IpAddr::V4(ip)),
            Host::Ipv6(ip) => Some(IpAddr::V6(ip)),
            Host::Domain(_) => None,
        };
        if literal.is_some_and(|ip| !is_public(ip)) && !listed {
            return Err(Refused("the endpoint leads into a private network"));
        }
        Ok(url)
    }

    /// The server's VAPID key, made on first use and kept sealed in the
    /// database, where a backup finds it.
    async fn vapid(&self, state: &AppState) -> Result<&Vapid, VapidError> {
        self.vapid
            .get_or_try_init(|| async {
                let key = state.key.clone();
                state
                    .db
                    .call(move |conn| Ok(load_or_make_vapid(conn, &key)))
                    .await?
            })
            .await
    }

    /// Asks for a message to this sign-in, unless one went out just now: then
    /// one goes at the end of the gap instead, and further requests until
    /// then are that same one.
    pub(crate) fn poke(&self, state: &AppState, target: Target) {
        let now = Instant::now();
        let gap = self.gap();
        let wait = {
            let mut paces = self.paces.lock().unwrap_or_else(|p| p.into_inner());
            // What lies far in the past needs no memory.
            paces.retain(|_, pace| pace.pending || pace.earliest(gap).is_some_and(|at| at > now));
            let pace = paces.entry(target.grant.clone()).or_default();
            if pace.pending {
                return;
            }
            match pace.earliest(gap) {
                Some(at) if at > now => {
                    pace.pending = true;
                    true
                }
                _ => {
                    pace.last = Some(now);
                    false
                }
            }
        };
        if wait {
            let state = state.clone();
            let grant = target.grant;
            tokio::spawn(async move { state.push.trail(&state, &grant).await });
        } else {
            self.enqueue(target);
        }
    }

    /// The message that waited out the gap. It looks again at who the
    /// sign-in is by then: the phone may have signed out, or opened the app.
    async fn trail(&self, state: &AppState, grant: &str) {
        loop {
            let at = {
                let paces = self.paces.lock().unwrap_or_else(|p| p.into_inner());
                paces.get(grant).and_then(|pace| pace.earliest(self.gap()))
            };
            match at {
                Some(at) if at > Instant::now() => tokio::time::sleep_until(at).await,
                _ => break,
            }
        }
        let wanted = if state.live.has_stream(grant) {
            None
        } else {
            let id = grant.to_owned();
            state
                .db
                .call(move |conn| target_of(conn, &id))
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "a push target could not be read");
                    None
                })
        };
        let mut paces = self.paces.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(pace) = paces.get_mut(grant) {
            pace.pending = false;
            if wanted.is_some() {
                pace.last = Some(Instant::now());
            }
        }
        drop(paces);
        if let Some(target) = wanted {
            self.enqueue(target);
        }
    }

    fn enqueue(&self, target: Target) {
        if self.queue.try_send(target).is_err() {
            // The phone's periodic sync finds what this message would have.
            tracing::warn!("the push queue is full; a message is dropped");
        }
    }

    /// Starts the readers of the notices and the workers that send. Call it
    /// once, inside the runtime.
    pub(crate) fn spawn(state: &AppState) {
        let Some(waiting) = state
            .push
            .waiting
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        else {
            return;
        };
        let waiting = Arc::new(tokio::sync::Mutex::new(waiting));
        for _ in 0..WORKERS {
            let (state, waiting) = (state.clone(), waiting.clone());
            tokio::spawn(async move {
                loop {
                    let next = waiting.lock().await.recv().await;
                    let Some(target) = next else { break };
                    state.push.deliver(&state, target).await;
                }
            });
        }
        // Subscribed before the task runs, so that no notice is missed.
        let mut received = state.live.subscribe();
        let state = state.clone();
        tokio::spawn(async move {
            loop {
                let notice = match received.recv().await {
                    Ok(notice) => Some(notice),
                    // Missed notices are not known: everybody is poked.
                    Err(broadcast::error::RecvError::Lagged(_)) => None,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                state.push.wake(&state, notice).await;
            }
        });
    }

    /// Pokes the sign-ins that would hear the notice and are not listening.
    async fn wake(&self, state: &AppState, notice: Option<Notice>) {
        let (now, sessions) = (state.clock.now(), state.config.sessions);
        let found = state
            .db
            .call(move |conn| audience(conn, notice.as_ref(), now, &sessions))
            .await;
        match found {
            Ok(targets) => {
                for target in targets {
                    if !state.live.has_stream(&target.grant) {
                        self.poke(state, target);
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "who is to be pushed could not be read"),
        }
    }

    async fn deliver(&self, state: &AppState, target: Target) {
        let outcome = match self.vapid(state).await {
            Ok(vapid) => self.send(vapid, state.clock.now(), &target).await,
            Err(error) => {
                tracing::error!(%error, "the push key cannot be used; nothing is pushed");
                return;
            }
        };
        let (grant, endpoint) = (target.grant.clone(), target.endpoint.clone());
        let noted = outcome_note(&outcome);
        let recorded = state
            .db
            .call(move |conn| record(conn, &grant, &endpoint, &outcome))
            .await;
        match recorded {
            Ok(Recorded::Failing(failures)) => {
                tracing::debug!(failures, reason = ?noted, "a push did not arrive");
                let wait = (self.gap() * 2u32.saturating_pow((failures - 1).clamp(0, 30) as u32))
                    .min(MAX_BACKOFF);
                let mut paces = self.paces.lock().unwrap_or_else(|p| p.into_inner());
                paces.entry(target.grant).or_default().quiet_until = Some(Instant::now() + wait);
            }
            Ok(Recorded::Forgotten) => {
                tracing::debug!(reason = ?noted, "a push target is forgotten")
            }
            Ok(Recorded::Kept) => {}
            Err(error) => tracing::warn!(%error, "the result of a push could not be written"),
        }
    }

    async fn send(&self, vapid: &Vapid, now: i64, target: &Target) -> Outcome {
        let url = match self.check_endpoint(&target.endpoint) {
            Ok(url) => url,
            Err(refused) => return Outcome::Failed(refused.to_string()),
        };
        let Some(receiver) = Receiver::parse(&target.public_key, &target.auth) else {
            return Outcome::Failed("the stored keys are not usable".to_owned());
        };
        let authorization = vapid.authorization(
            &url.origin().ascii_serialization(),
            now + TOKEN_SECONDS,
            &self.contact,
        );
        let sent = self
            .client
            .post(url)
            .header("Authorization", authorization)
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header("TTL", TTL_SECONDS)
            // A message that waits for a phone that is off is replaced by
            // the next one, not stacked behind it.
            .header("Topic", "sync")
            .header("Urgency", "normal")
            .body(crate::webpush::encrypt(&receiver, PAYLOAD))
            .send()
            .await;
        // Only the status is read; the body is dropped unread.
        match sent {
            Ok(response) => match response.status().as_u16() {
                200..=299 => Outcome::Delivered,
                404 | 410 => Outcome::Gone,
                status => Outcome::Failed(format!("the push service answered {status}")),
            },
            Err(error) => Outcome::Failed(describe(error)),
        }
    }
}

fn describe(error: reqwest::Error) -> String {
    // The chain holds the reason the resolver gave.
    let error = error.without_url();
    let mut text = error.to_string();
    let mut source = std::error::Error::source(&error);
    while let Some(inner) = source {
        text = format!("{text}: {inner}");
        source = inner.source();
    }
    text
}

fn outcome_note(outcome: &Outcome) -> String {
    match outcome {
        Outcome::Delivered => "delivered".to_owned(),
        Outcome::Gone => "the push service no longer knows the endpoint".to_owned(),
        Outcome::Failed(reason) => reason.clone(),
    }
}

/// Writes down what became of a message. A target that was replaced since
/// (another endpoint under the same sign-in) is left alone.
fn record(
    conn: &Connection,
    grant: &str,
    endpoint: &str,
    outcome: &Outcome,
) -> rusqlite::Result<Recorded> {
    match outcome {
        Outcome::Delivered => {
            conn.execute(
                "UPDATE push_targets SET failures = 0
                 WHERE grant_id = ?1 AND endpoint = ?2 AND failures <> 0",
                params![grant, endpoint],
            )?;
            Ok(Recorded::Kept)
        }
        Outcome::Gone => {
            conn.execute(
                "DELETE FROM push_targets WHERE grant_id = ?1 AND endpoint = ?2",
                params![grant, endpoint],
            )?;
            Ok(Recorded::Forgotten)
        }
        Outcome::Failed(_) => {
            let failures: Option<i64> = conn
                .query_row(
                    "UPDATE push_targets SET failures = failures + 1
                     WHERE grant_id = ?1 AND endpoint = ?2 RETURNING failures",
                    params![grant, endpoint],
                    |row| row.get(0),
                )
                .ok();
            match failures {
                Some(failures) if failures >= MAX_FAILURES => {
                    conn.execute(
                        "DELETE FROM push_targets WHERE grant_id = ?1 AND endpoint = ?2",
                        params![grant, endpoint],
                    )?;
                    Ok(Recorded::Forgotten)
                }
                Some(failures) => Ok(Recorded::Failing(failures)),
                None => Ok(Recorded::Kept),
            }
        }
    }
}

fn target_of(conn: &Connection, grant: &str) -> rusqlite::Result<Option<Target>> {
    use rusqlite::OptionalExtension;
    conn.query_row(
        "SELECT grant_id, endpoint, public_key, auth FROM push_targets WHERE grant_id = ?1",
        [grant],
        |row| {
            Ok(Target {
                grant: row.get(0)?,
                endpoint: row.get(1)?,
                public_key: row.get(2)?,
                auth: row.get(3)?,
            })
        },
    )
    .optional()
}

/// The sign-ins with a target that a notice is for: they would hear it, are
/// still good, and are not the device that caused it. Without a notice (some
/// were missed), every good one. Whether a stream is open is asked by the
/// caller, who holds the streams.
fn audience(
    conn: &Connection,
    notice: Option<&Notice>,
    now: i64,
    sessions: &Sessions,
) -> rusqlite::Result<Vec<Target>> {
    let mut rows = conn.prepare(
        "SELECT t.grant_id, t.endpoint, t.public_key, t.auth, g.person_id
         FROM push_targets t JOIN grants g ON g.id = t.grant_id",
    )?;
    let all = rows
        .query_map([], |row| {
            Ok((
                Target {
                    grant: row.get(0)?,
                    endpoint: row.get(1)?,
                    public_key: row.get(2)?,
                    auth: row.get(3)?,
                },
                row.get::<_, String>(4)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut found = Vec::new();
    for (target, person) in all {
        if let Some(notice) = notice
            && (notice.origin.as_deref() == Some(target.grant.as_str())
                || !live::hears(conn, &person, &notice.what)?)
        {
            continue;
        }
        if store::grant_access_expires(conn, &target.grant, now, sessions)?.is_some() {
            found.push(target);
        }
    }
    Ok(found)
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum VapidError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Key(#[from] KeyError),
    #[error("the stored push key is not a key")]
    Corrupt,
}

/// Reads the sealed VAPID key, or makes and stores one. A stored key that
/// cannot be opened is an error and is never replaced: every endpoint that
/// was made for it would stop working at once.
pub(crate) fn load_or_make_vapid(
    conn: &Connection,
    key: &crate::secrets::ServerKey,
) -> Result<Vapid, VapidError> {
    use rusqlite::OptionalExtension;
    let read = |conn: &Connection| -> Result<Option<String>, DbError> {
        Ok(conn
            .query_row(
                "SELECT value FROM meta WHERE key = ?1",
                [VAPID_META],
                |row| row.get(0),
            )
            .optional()?)
    };
    let stored = match read(conn)? {
        Some(stored) => stored,
        None => {
            let fresh = Vapid::generate();
            let sealed = key.seal(VAPID_CONTEXT, &URL_SAFE_NO_PAD.encode(fresh.secret_bytes()));
            // Another process that was first wins; its key is read below.
            conn.execute(
                "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
                params![VAPID_META, URL_SAFE_NO_PAD.encode(sealed)],
            )
            .map_err(DbError::from)?;
            read(conn)?.ok_or(VapidError::Corrupt)?
        }
    };
    let sealed = URL_SAFE_NO_PAD
        .decode(stored)
        .map_err(|_| VapidError::Corrupt)?;
    let secret = key.open(VAPID_CONTEXT, &sealed)?;
    let bytes = URL_SAFE_NO_PAD
        .decode(secret)
        .map_err(|_| VapidError::Corrupt)?;
    Vapid::from_bytes(&bytes).ok_or(VapidError::Corrupt)
}

/// Whether an address is one of the open internet. Everything that is for
/// a network of its own, or for nobody, is not.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => is_public_v4(ip),
        IpAddr::V6(ip) => is_public_v6(ip),
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        // 0.0.0.0/8: "this" network.
        || a == 0
        // 100.64.0.0/10: shared address space, which is where tailnets are.
        || (a == 100 && (64..128).contains(&b))
        // 192.0.0.0/24: protocol assignments.
        || (a == 192 && b == 0 && c == 0)
        // 198.18.0.0/15: benchmarking.
        || (a == 198 && (b == 18 || b == 19))
        // 240.0.0.0/4: reserved.
        || a >= 240)
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    // An IPv4 address in an IPv6 coat is the IPv4 address.
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_v4(v4);
    }
    let s = ip.segments();
    // 64:ff9b::/96 (NAT64) and 2002::/16 (6to4) carry an IPv4 address.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return is_public_v4(Ipv4Addr::new(
            (s[6] >> 8) as u8,
            s[6] as u8,
            (s[7] >> 8) as u8,
            s[7] as u8,
        ));
    }
    if s[0] == 0x2002 {
        return is_public_v4(Ipv4Addr::new(
            (s[1] >> 8) as u8,
            s[1] as u8,
            (s[2] >> 8) as u8,
            s[2] as u8,
        ));
    }
    !(ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_multicast()
        // fc00::/7: unique local.
        || (s[0] & 0xfe00) == 0xfc00
        // fe80::/10: link-local, and fec0::/10, the retired site-local.
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        // 2001:db8::/32: documentation.
        || (s[0] == 0x2001 && s[1] == 0x0db8)
        // ::/8 holds the unspecified and the IPv4-compatible ones.
        || s[0] >> 8 == 0)
}

// --- the routes -------------------------------------------------------------

/// `GET /v1/push/key`
pub async fn key(
    State(state): State<AppState>,
    _caller: Caller,
) -> Result<Json<PushKey>, ApiError> {
    let vapid = state.push.vapid(&state).await.map_err(|error| {
        tracing::error!(%error, "the push key cannot be read");
        ApiError::internal()
    })?;
    Ok(Json(PushKey {
        public_key: vapid.public_key().to_owned(),
    }))
}

/// `PUT /v1/push`: this sign-in's target, replacing the one it had.
pub async fn put(
    State(state): State<AppState>,
    caller: Caller,
    Json(target): Json<PushTarget>,
) -> Result<StatusCode, ApiError> {
    state
        .push
        .check_endpoint(&target.endpoint)
        .map_err(|refused| bad_request("invalid_push_endpoint", refused.0))?;
    if Receiver::parse(&target.public_key, &target.auth).is_none() {
        return Err(bad_request(
            "invalid_push_keys",
            "the key is a P-256 point of 65 bytes and the secret has 16 bytes, both base64url",
        ));
    }
    let (grant, now) = (caller.grant_id, state.clock.now());
    state
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO push_targets (grant_id, endpoint, public_key, auth, created_at, failures)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0)
                 ON CONFLICT (grant_id) DO UPDATE SET
                     endpoint = excluded.endpoint, public_key = excluded.public_key,
                     auth = excluded.auth, failures = 0",
                params![grant, target.endpoint, target.public_key, target.auth, now],
            )
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /v1/push`: forgets this sign-in's target. Having none is fine.
pub async fn remove(State(state): State<AppState>, caller: Caller) -> Result<StatusCode, ApiError> {
    let grant = caller.grant_id;
    state
        .db
        .call(move |conn| conn.execute("DELETE FROM push_targets WHERE grant_id = ?1", [grant]))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_connection;
    use crate::live::What;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn only_addresses_of_the_open_internet_are_public() {
        for public in [
            "8.8.8.8",
            "93.184.216.34",
            "100.63.255.255",
            "100.128.0.1",
            "172.15.0.1",
            "172.32.0.1",
            "2606:4700:4700::1111",
            "2a00:1450:4001::200e",
        ] {
            assert!(is_public(ip(public)), "{public}");
        }
        for private in [
            "0.0.0.0",
            "0.1.2.3",
            "10.0.0.1",
            "127.0.0.1",
            "127.255.0.9",
            "169.254.169.254",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "100.64.0.1",
            "100.127.255.255",
            "192.0.0.8",
            "192.0.2.1",
            "198.18.0.1",
            "224.0.0.1",
            "239.255.255.250",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "fec0::1",
            "ff02::1",
            "2001:db8::1",
            "::ffff:127.0.0.1",
            "::ffff:10.1.1.1",
            "::ffff:100.64.0.1",
            "64:ff9b::7f00:1",
            "2002:7f00:1::1",
            "::10.0.0.1",
        ] {
            assert!(!is_public(ip(private)), "{private}");
        }
        // A public address in a coat stays public.
        assert!(is_public(ip("::ffff:8.8.8.8")));
        assert!(is_public(ip("64:ff9b::808:808")));
    }

    fn insert(conn: &Connection, sql: &str) {
        conn.execute_batch(sql).unwrap();
    }

    /// Rosa and Grace share a household, Eve is nobody's. Everybody has a
    /// sign-in with a push target; Rosa has two.
    fn family() -> Connection {
        let conn = test_connection();
        insert(
            &conn,
            "INSERT INTO people (id, name, instance_admin, created_at) VALUES
                 ('rosa', 'Rosa', 0, 0), ('grace', 'Grace', 0, 0), ('eve', 'Eve', 0, 0);
             INSERT INTO households (id, name, created_at) VALUES ('h', 'Hopper', 0);
             INSERT INTO members (household_id, person_id, role, joined_at) VALUES
                 ('h', 'rosa', 'admin', 0), ('h', 'grace', 'adult', 0);
             INSERT INTO spaces (id, household_id, kind, owner_id) VALUES
                 ('shared', 'h', 'household', NULL), ('graces', 'h', 'personal', 'grace');",
        );
        for (grant, person) in [
            ("rosa-1", "rosa"),
            ("rosa-2", "rosa"),
            ("grace-1", "grace"),
            ("eve-1", "eve"),
        ] {
            insert(
                &conn,
                &format!(
                    "INSERT INTO grants (id, person_id, client_id, created_at, last_used, refresh_digest,
                         rotated_at, access_digest, access_expires)
                     VALUES ('{grant}', '{person}', 'c', 0, 0, x'{d}', 0, x'{a}', 100);
                     INSERT INTO push_targets (grant_id, endpoint, public_key, auth, created_at)
                     VALUES ('{grant}', 'https://push.example.org/{grant}', 'k', 'a', 0);",
                    d = format!("{:02x}{:02x}", grant.len(), person.len()).repeat(2) + &hex(grant, 1),
                    a = hex(grant, 2),
                ),
            );
        }
        conn
    }

    fn hex(text: &str, salt: u8) -> String {
        text.bytes()
            .chain([salt])
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    fn who(conn: &Connection, notice: Option<&Notice>) -> Vec<String> {
        let mut found: Vec<String> = audience(conn, notice, 10, &Sessions::default())
            .unwrap()
            .into_iter()
            .map(|t| t.grant)
            .collect();
        found.sort();
        found
    }

    fn changed(space: &str, origin: Option<&str>) -> Notice {
        Notice {
            what: What::Changed {
                space: space.to_owned(),
            },
            origin: origin.map(str::to_owned),
        }
    }

    #[test]
    fn a_change_in_a_shared_space_is_for_the_members_but_not_the_device_that_made_it() {
        let conn = family();
        assert_eq!(
            who(&conn, Some(&changed("shared", Some("rosa-1")))),
            ["grace-1", "rosa-2"]
        );
        // A personal space is its owner's alone.
        assert_eq!(
            who(&conn, Some(&changed("graces", Some("grace-1")))),
            Vec::<String>::new()
        );
        assert_eq!(
            who(&conn, Some(&changed("graces", Some("rosa-1")))),
            ["grace-1"]
        );
        // A space nobody knows is for nobody.
        assert!(who(&conn, Some(&changed("nowhere", None))).is_empty());
    }

    #[test]
    fn those_who_hold_a_vault_are_woken_by_it_and_those_who_left_are_not() {
        let conn = family();
        insert(
            &conn,
            "INSERT INTO vaults (id, person_id, epoch, created_at) VALUES ('vault', 'grace', 1, 0);
             INSERT INTO vault_holders (vault_id, person_id, manages, sealed) VALUES
                 ('vault', 'grace', 1, 's'), ('vault', 'rosa', 0, 's');",
        );
        assert_eq!(
            who(&conn, Some(&changed("vault", Some("grace-1")))),
            ["rosa-1", "rosa-2"]
        );
        // Eve holds nothing, and a holder who no longer shares a household
        // with the subject is out, as for the stream.
        insert(&conn, "DELETE FROM members WHERE person_id = 'rosa'");
        assert!(who(&conn, Some(&changed("vault", None))).len() == 1);
        assert_eq!(who(&conn, Some(&changed("vault", None))), ["grace-1"]);
    }

    #[test]
    fn a_household_notice_is_for_its_members_and_for_the_one_who_left() {
        let conn = family();
        let household = |left: Option<&str>| Notice {
            what: What::Household {
                household: "h".to_owned(),
                left: left.map(str::to_owned),
            },
            origin: Some("grace-1".to_owned()),
        };
        assert_eq!(who(&conn, Some(&household(None))), ["rosa-1", "rosa-2"]);
        // Eve left: she is no member any more, and is told all the same.
        assert_eq!(
            who(&conn, Some(&household(Some("eve")))),
            ["eve-1", "rosa-1", "rosa-2"]
        );
    }

    #[test]
    fn an_ended_sign_in_has_no_target_and_an_idle_one_is_not_pushed() {
        let conn = family();
        // Missed notices push every good sign-in.
        assert_eq!(who(&conn, None).len(), 4);
        let sessions = Sessions::default();
        let late = sessions.idle_seconds + 1;
        assert!(
            audience(&conn, None, late, &sessions).unwrap().is_empty(),
            "idle sign-ins are as good as gone"
        );
        insert(&conn, "DELETE FROM grants WHERE id = 'grace-1'");
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM push_targets", [], |r| r.get(0))
            .unwrap();
        assert_eq!(rows, 3, "the target went with its sign-in");
        assert_eq!(who(&conn, None), ["eve-1", "rosa-1", "rosa-2"]);
    }

    #[test]
    fn failures_are_counted_in_a_row_and_the_twentieth_ends_the_target() {
        let conn = family();
        let (grant, endpoint) = ("eve-1", "https://push.example.org/eve-1");
        let failed = Outcome::Failed("503".to_owned());
        for n in 1..MAX_FAILURES {
            assert_eq!(
                record(&conn, grant, endpoint, &failed).unwrap(),
                Recorded::Failing(n)
            );
        }
        // One success and the count starts again.
        assert_eq!(
            record(&conn, grant, endpoint, &Outcome::Delivered).unwrap(),
            Recorded::Kept
        );
        for n in 1..MAX_FAILURES {
            assert_eq!(
                record(&conn, grant, endpoint, &failed).unwrap(),
                Recorded::Failing(n)
            );
        }
        assert_eq!(
            record(&conn, grant, endpoint, &failed).unwrap(),
            Recorded::Forgotten
        );
        assert!(target_of(&conn, grant).unwrap().is_none());
    }

    #[test]
    fn gone_removes_the_target_but_not_a_newer_one_of_the_same_sign_in() {
        let conn = family();
        let (grant, old) = ("grace-1", "https://push.example.org/grace-1");
        insert(
            &conn,
            "UPDATE push_targets SET endpoint = 'https://push.example.org/new' WHERE grant_id = 'grace-1'",
        );
        // A late answer about the endpoint that was replaced.
        record(&conn, grant, old, &Outcome::Gone).unwrap();
        record(&conn, grant, old, &Outcome::Failed("x".to_owned())).unwrap();
        let kept = target_of(&conn, grant).unwrap().unwrap();
        assert_eq!(kept.endpoint, "https://push.example.org/new");
        let failures: i64 = conn
            .query_row(
                "SELECT failures FROM push_targets WHERE grant_id = 'grace-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(failures, 0);
        record(&conn, grant, &kept.endpoint, &Outcome::Gone).unwrap();
        assert!(target_of(&conn, grant).unwrap().is_none());
    }

    fn push(hosts: &[&str], allow_http: bool) -> Push {
        let hosts: Vec<String> = hosts.iter().map(|h| (*h).to_owned()).collect();
        Push::new(&hosts, allow_http, "https://family.example", None).unwrap()
    }

    #[test]
    fn an_endpoint_is_https_without_a_password_and_not_in_the_house() {
        let strict = push(&[], true);
        assert!(strict.check_endpoint("https://push.example.org/up").is_ok());
        assert!(strict.check_endpoint("https://8.8.8.8:8443/up").is_ok());
        for bad in [
            "http://push.example.org/up",
            "https://u:p@push.example.org/up",
            "https://u@push.example.org/up",
            "https://127.0.0.1/up",
            "https://0x7f.1/up",
            "https://2130706433/up",
            "https://[::1]/up",
            "https://[::ffff:192.168.0.1]/up",
            "mailto:x@example.org",
            "file:///etc/passwd",
            "not an address",
        ] {
            assert!(strict.check_endpoint(bad).is_err(), "{bad}");
        }
        // Listed hosts may be at home; plain http only on a development
        // server, and only for them.
        let listed = push(&["ntfy.home", "10.0.0.5"], false);
        assert!(listed.check_endpoint("https://ntfy.home/up").is_ok());
        assert!(listed.check_endpoint("https://10.0.0.5:8443/up").is_ok());
        assert!(listed.check_endpoint("http://ntfy.home/up").is_err());
        assert!(listed.check_endpoint("https://10.0.0.6/up").is_err());
        let dev = push(&["ntfy.home"], true);
        assert!(dev.check_endpoint("http://ntfy.home/up").is_ok());
        assert!(dev.check_endpoint("http://other.home/up").is_err());
    }

    #[test]
    fn the_vapid_key_is_made_once_kept_sealed_and_refused_when_it_is_damaged() {
        let conn = test_connection();
        let key = crate::secrets::ServerKey::for_tests();
        let first = load_or_make_vapid(&conn, &key).unwrap();
        let again = load_or_make_vapid(&conn, &key).unwrap();
        assert_eq!(first.public_key(), again.public_key());
        let stored: String = conn
            .query_row("SELECT value FROM meta WHERE key = 'push_vapid'", [], |r| {
                r.get(0)
            })
            .unwrap();
        // The secret is not in the database in the clear.
        let secret = URL_SAFE_NO_PAD.encode(first.secret_bytes());
        assert!(!stored.contains(&secret));
        // Another server key does not open it, and does not replace it.
        let other = crate::secrets::ServerKey::for_tests();
        assert!(load_or_make_vapid(&conn, &other).is_err());
        let still: String = conn
            .query_row("SELECT value FROM meta WHERE key = 'push_vapid'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(still, stored);
    }
}
