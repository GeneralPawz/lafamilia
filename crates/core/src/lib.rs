//! The La Familia client engine.
//!
//! Android, iPhone and the tests all run this one implementation. The
//! platform hands in how to send a request and where to keep a secret
//! ([`Transport`], [`SecureStore`]); everything else happens here: finding a
//! server, signing in through the system browser, and keeping the sign-in
//! alive.
//!
//! With the `uniffi` feature the types and methods below are also what the
//! Kotlin and Swift bindings offer. That generated code needs `unsafe`;
//! without the feature the crate forbids it, so no hand-written `unsafe` can
//! slip in.
#![cfg_attr(not(feature = "uniffi"), forbid(unsafe_code))]
#![cfg_attr(feature = "uniffi", deny(unsafe_code))]

#[cfg(feature = "uniffi")]
uniffi::setup_scaffolding!();

mod calendar;
mod emergency;
mod family;
mod folks;
mod health;
mod home;
mod kitchen;
mod lists;
mod local;
mod nav;
mod news;
mod outside;
mod photos;
mod platform;
mod push;
mod quick;
mod repeat;
mod search;
mod start;
mod stock;
mod tasks;
mod upkeep;
mod web;

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use lafamilia_api::{
    API_VERSION, AuthServerMetadata, ErrorBody, Me, OAuthError, Providers, ServerMeta,
    TokenResponse, paths,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;

pub use crate::calendar::{
    AgendaDay, AgendaEntry, AgendaKind, BirthdayInfo, EventDraft, EventInfo, FeedInfo, Reminder,
};
pub use crate::emergency::{EmergencyCard, EmergencyDraft, EmergencyPerson, blood_groups};
pub use crate::family::{
    HouseholdInfo, InvitationInfo, MemberInfo, MemberRole, OpenInvitation, RecordView, SyncSummary,
};
pub use crate::folks::{
    ActivityInfo, ActivityKind, ContactDraft, ContactInfo, DocumentDraft, DocumentInfo,
    DocumentState, PhoneInfo, PhoneNumber, contact_groups, document_types,
};
use crate::health::Ending;
pub use crate::health::{
    AttackDraft, AttackInfo, AttackState, CycleAccess, CycleDayDraft, CycleDayInfo, CycleDayNumber,
    CycleForecastInfo, CycleOverview, CyclePeriod, CycleRhythm, CycleSettings, DayMinutes,
    DaySteps, DoseInfo, DoseState, Effect, EffectSummary, EpisodeDetail, EpisodeDraft, EpisodeInfo,
    FitnessOverview, HealthArea, HealthMember, HealthPrefs, HealthProblem, HealthState,
    HealthVault, IllnessOverview, ImportedData, ImportedEntry, IntakeInfo, KeyTrust,
    MedicationDraft, MedicationInfo, MedicineIdea, MigraineDay, MigraineDoseDraft,
    MigraineDoseInfo, MigraineMedicineDraft, MigraineMedicineFigures, MigraineMedicineInfo,
    MigraineMonth, MigraineNow, MigraineOverview, MigrainePerson, MigraineReport, Pain, PastCycle,
    ReportAttack, ReportDose, RunningAttack, Said, Side, SleepDraft, SleepInfo, SportMinutes,
    StepsDraft, StepsInfo, SymptomDraft, SymptomInfo, TemperatureDraft, TemperatureInfo,
    TimelineEntry, TimelineItem, TriggerCount, VaccinationDraft, VaccinationInfo, VaccinationState,
    VaultEntry, VaultHandle, VaultRead, VaultReader, VaultSigner, VisitDraft, VisitInfo,
    WeightDraft, WeightInfo, WorkoutDraft, WorkoutInfo, cycle_symptoms, illness_symptoms,
    migraine_triggers, workout_sports,
};
pub use crate::home::{
    DraggedOutline, FurnitureInfo, HomePlan, OpeningInfo, OpeningSpot, OpeningType, PlanHit,
    PlanPoint, RoomInfo, SizePreset, furniture_shapes, plan_drag_corner, plan_drag_room,
    plan_drag_wall, plan_hit, plan_opening_spot, room_presets,
};
pub use crate::kitchen::{
    AmountView, IngredientDraft, IngredientView, MealDraft, MealInfo, MealSlot, MissingInfo, Need,
    RecipeCard, RecipeDraft, RecipeView, StepView, StockState, Take, TakeInfo, TimerView,
    shared_address,
};
pub use crate::lists::{
    EntryDraft, EntryInfo, EntrySection, ListDraft, ListInfo, ListKind, ListView, ReservationInfo,
    ShareInfo, shop_sections, unit_for,
};
use crate::local::Local;
pub use crate::nav::{NavModule, navigation};
pub use crate::news::{NewsItem, NewsKind};
pub use crate::outside::{
    OutsideDraft, OutsideInfo, OutsidePreview, OutsidePreviewEntry, OutsideProblem, outside_icons,
};
pub use crate::platform::{
    HttpHeader, HttpRequest, HttpResponse, SecureStore, StoreError, Transport, TransportError,
};
pub use crate::quick::{
    QuickAmount, QuickEntry, QuickPerson, QuickSpan, QuickWhat, read_amount, read_quick,
    read_typed_number,
};
pub use crate::repeat::RepeatRule;
pub use crate::search::{Hit, HitKind};
pub use crate::start::FirstStep;
pub use crate::stock::{
    ExpiryState, FoundThings, ItemDraft, ItemInfo, PlaceInfo, PlaceKind, PlaceStep, PlaceView,
    Scanned, place_label,
};
pub use crate::tasks::{
    AwayInfo, CheckInfo, DoneInfo, Effort, MyDay, RewardEntry, RewardInfo, RoomCleaned,
    RoutineDraft, RoutineInfo, RoutineStepInfo, RoutineStepToday, RoutineToday, StepDraft,
    StepInfo, TaskDraft, TaskInfo, TaskState, Turn, TurnInfo, routine_icons,
};
pub use crate::upkeep::{
    MaintenanceInfo, MaintenanceState, ManualInfo, MeterInfo, ReadingInfo, manual_topics,
};

const KEY_SERVER: &str = "server";
const KEY_ACCOUNT: &str = "account";
const KEY_PENDING: &str = "pending_sign_in";
const SECRET_REFRESH: &str = "refresh_token";
const SECRET_VERIFIER: &str = "pending_verifier";

/// An access token is replaced this long before it ends, so that a request
/// on a slow connection does not arrive with a dead one.
const REFRESH_AHEAD: Duration = Duration::from_secs(60);

/// What the app tells the core about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CoreConfig {
    /// The file of the local database, in the app's private folder.
    pub db_path: String,
    /// The app's name at the server, such as `lafamilia-android`.
    pub client_id: String,
    /// Where the browser hands a finished sign-in back to the app.
    pub redirect_uri: String,
    /// The folder for photos, in the app's private files: the core keeps
    /// them under it by space and name, and may delete what it finds there.
    pub files_dir: String,
    /// The app's version, for the server's log.
    pub app_version: String,
    /// Which servers may be reached over plain `http`. Release builds say
    /// [`PlainHttp::Never`].
    pub plain_http: PlainHttp,
}

/// When the core accepts a server without TLS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum PlainHttp {
    /// Only `https`.
    Never,
    /// `http` too, but only to this machine: `localhost`, `127.0.0.0/8`,
    /// `[::1]` and `10.0.2.2`, the Android emulator's name for its host. For
    /// development builds; a phone reaches the machine's loopback through
    /// `adb reverse`.
    Loopback,
}

impl PlainHttp {
    fn allows(self, host: Option<url::Host<&str>>) -> bool {
        match (self, host) {
            (Self::Never, _) | (_, None) => false,
            (Self::Loopback, Some(host)) => match host {
                url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
                url::Host::Ipv4(ip) => ip.is_loopback() || ip == Ipv4Addr::new(10, 0, 2, 2),
                url::Host::Ipv6(ip) => ip.is_loopback(),
            },
        }
    }
}

/// An identity provider a server offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct SignInProvider {
    pub id: String,
    pub name: String,
}

/// The server the app is connected to.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct ServerInfo {
    pub url: String,
    pub name: String,
    pub providers: Vec<SignInProvider>,
}

/// The person who is signed in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct Account {
    pub person_id: String,
    pub name: String,
    pub email: Option<String>,
    pub instance_admin: bool,
}

impl From<Me> for Account {
    fn from(me: Me) -> Self {
        Self {
            person_id: me.person_id,
            name: me.name,
            email: me.email,
            instance_admin: me.instance_admin,
        }
    }
}

/// Where the app stands, which decides the first screen.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Enum))]
pub enum Status {
    NoServer,
    SignedOut {
        server: ServerInfo,
    },
    SignedIn {
        server: ServerInfo,
        account: Account,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum CoreError {
    /// What was typed or scanned is not an address.
    #[error("this is not a server address")]
    BadAddress,
    /// A plain `http` address, which is not accepted.
    #[error("the address is not secure")]
    Insecure,
    /// No answer came.
    #[error("the server cannot be reached: {reason}")]
    Offline { reason: String },
    /// Something answered, but it is not a La Familia server.
    #[error("there is no La Familia server at this address")]
    NotLaFamilia,
    /// The server speaks a version of the protocol this app does not know.
    #[error("the server is newer than this app")]
    NewerServer,
    /// The step needs a server; connect first.
    #[error("no server is connected")]
    NoServer,
    /// The sign-in through the browser did not finish.
    #[error("the sign-in did not finish: {reason}")]
    SignInFailed { reason: String },
    /// The sign-in has ended; the person must sign in again.
    #[error("signing in is required")]
    SignInRequired,
    /// The server refused or failed a request.
    #[error("the server answered {status} {code}: {reason}")]
    Server {
        status: u16,
        code: String,
        reason: String,
    },
    /// What the app handed in cannot be used.
    #[error("invalid: {reason}")]
    Invalid { reason: String },
    /// The phone's own storage failed.
    #[error("storage failed: {reason}")]
    Storage { reason: String },
    /// Something about the health records' keys, as the app should tell it.
    #[error("health: {problem}")]
    Health { problem: HealthProblem },
    /// The phone holds the health records of somebody else than the person
    /// who signed in, perhaps the only copy. Nothing was changed, and the
    /// sign-in is dropped. Ask the person; if they agree, call
    /// `allow_health_wipe` and sign in again.
    #[error("this phone holds the health records of {name}")]
    HealthOfOther {
        /// Whose they are, as they last signed in; empty if not known.
        name: String,
    },
}

impl From<StoreError> for CoreError {
    fn from(error: StoreError) -> Self {
        let StoreError::Failed { reason } = error;
        Self::Storage { reason }
    }
}

impl From<TransportError> for CoreError {
    fn from(error: TransportError) -> Self {
        let TransportError::Failed { reason } = error;
        Self::Offline { reason }
    }
}

/// The server as the local database keeps it: what is shown, and where its
/// sign-in endpoints are.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct StoredServer {
    pub(crate) url: String,
    name: String,
    providers: Vec<SignInProvider>,
    authorization_endpoint: String,
    token_endpoint: String,
    revocation_endpoint: String,
}

impl StoredServer {
    fn info(&self) -> ServerInfo {
        ServerInfo {
            url: self.url.clone(),
            name: self.name.clone(),
            providers: self.providers.clone(),
        }
    }
}

/// A sign-in that is in the browser right now. Its verifier is a secret and
/// lies in the secure store, not here.
#[derive(Debug, Serialize, Deserialize)]
struct Pending {
    state: String,
}

#[derive(Default)]
struct Tokens {
    access: Option<(String, Instant)>,
    /// A refresh token the server has issued and the secure store has not
    /// taken yet. It is tried again before anything else is served.
    unsaved_refresh: Option<String>,
}

/// The client engine. One per app.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct Core {
    config: CoreConfig,
    local: Local,
    transport: Arc<dyn Transport>,
    secrets: Arc<dyn SecureStore>,
    /// Held while a refresh runs, so that however many callers need a token,
    /// one request is made.
    tokens: async_lock::Mutex<Tokens>,
    /// Held while a sync runs: one at a time.
    syncing: async_lock::Mutex<()>,
    /// Whether the server named its data anew in the sync that runs: one
    /// change is believed, a second ends the sync (see `family::learned`).
    renamed: std::sync::atomic::AtomicBool,
    /// Held while the health listing is fetched or a change of a vault's
    /// members is made, until its result is stored (see `health`).
    listing: async_lock::Mutex<()>,
    /// The photos being downloaded, so that each is downloaded once.
    downloads: photos::Downloads,
    /// The health records' session while the phone is unlocked, and the
    /// code a new phone shows. Memory only.
    health: std::sync::Mutex<health::Live>,
}

fn random_token() -> Result<String, CoreError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| CoreError::Storage {
        reason: format!("no source of randomness: {e}"),
    })?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// What a typed or scanned address means: the server's origin. A scanned
/// code is a link into the server (`…/connect`), and people type addresses
/// without `https://`; only scheme, host and port count.
fn normalise(address: &str, plain_http: PlainHttp) -> Result<String, CoreError> {
    let text = address.trim();
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return Err(CoreError::BadAddress);
    }
    let with_scheme = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    let url = Url::parse(&with_scheme).map_err(|_| CoreError::BadAddress)?;
    match url.scheme() {
        "https" => {}
        "http" if plain_http.allows(url.host()) => {}
        "http" => return Err(CoreError::Insecure),
        _ => return Err(CoreError::BadAddress),
    }
    if url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(CoreError::BadAddress);
    }
    Ok(url.origin().ascii_serialization())
}

pub(crate) fn parse<T: DeserializeOwned>(response: &HttpResponse) -> Option<T> {
    serde_json::from_slice(&response.body).ok()
}

/// The error a failed request of the JSON API stands for.
pub(crate) fn refusal(response: &HttpResponse) -> CoreError {
    match parse::<ErrorBody>(response) {
        Some(body) => CoreError::Server {
            status: response.status,
            code: body.code,
            reason: body.reason,
        },
        None => CoreError::Server {
            status: response.status,
            code: "unknown".to_owned(),
            reason: "the server's answer could not be read".to_owned(),
        },
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Core {
    /// Opens the core on its local database. Nothing is sent anywhere.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn open(
        config: CoreConfig,
        transport: Arc<dyn Transport>,
        secrets: Arc<dyn SecureStore>,
    ) -> Result<Arc<Self>, CoreError> {
        if config.files_dir.trim().is_empty() {
            return Err(CoreError::Invalid {
                reason: "files_dir is missing: the folder for photos".to_owned(),
            });
        }
        let local = Local::open(&config.db_path)?;
        Ok(Arc::new(Self {
            config,
            local,
            transport,
            secrets,
            tokens: async_lock::Mutex::new(Tokens::default()),
            syncing: async_lock::Mutex::new(()),
            renamed: std::sync::atomic::AtomicBool::new(false),
            listing: async_lock::Mutex::new(()),
            downloads: photos::Downloads::default(),
            health: std::sync::Mutex::default(),
        }))
    }

    /// Where the app stands, from what the phone remembers.
    pub fn status(&self) -> Result<Status, CoreError> {
        let Some(server) = self.local.get::<StoredServer>(KEY_SERVER)? else {
            return Ok(Status::NoServer);
        };
        let account = self.local.get::<Account>(KEY_ACCOUNT)?;
        let has_token = self.secrets.get(SECRET_REFRESH.to_owned())?.is_some();
        Ok(match account {
            Some(account) if has_token => Status::SignedIn {
                server: server.info(),
                account,
            },
            _ => Status::SignedOut {
                server: server.info(),
            },
        })
    }

    /// Finds the La Familia server at an address that was typed or scanned,
    /// and remembers it. Connecting to another server than before signs out.
    pub async fn connect(&self, address: String) -> Result<ServerInfo, CoreError> {
        let url = normalise(&address, self.config.plain_http)?;

        let response = self
            .send(
                "GET",
                &format!("{url}{}", paths::AUTH_SERVER_METADATA),
                None,
                None,
            )
            .await?;
        let metadata = (response.status == 200)
            .then(|| parse::<AuthServerMetadata>(&response))
            .flatten();
        let Some(metadata) = metadata else {
            return Err(CoreError::NotLaFamilia);
        };
        // The server must say of itself what the person entered, and keep
        // its sign-in endpoints at home: codes and tokens go nowhere else.
        let at_home = |endpoint: &str| endpoint.starts_with(&format!("{url}/"));
        if metadata.issuer != url
            || !at_home(&metadata.authorization_endpoint)
            || !at_home(&metadata.token_endpoint)
            || !at_home(&metadata.revocation_endpoint)
            || !metadata
                .code_challenge_methods_supported
                .iter()
                .any(|m| m == "S256")
        {
            return Err(CoreError::NotLaFamilia);
        }

        let response = self
            .send("GET", &format!("{url}{}", paths::META), None, None)
            .await?;
        let meta = (response.status == 200)
            .then(|| parse::<ServerMeta>(&response))
            .flatten();
        let Some(meta) = meta else {
            return Err(CoreError::NotLaFamilia);
        };
        if meta.api != API_VERSION {
            return Err(CoreError::NewerServer);
        }

        let response = self
            .send("GET", &format!("{url}{}", paths::PROVIDERS), None, None)
            .await?;
        if response.status != 200 {
            return Err(refusal(&response));
        }
        let providers = parse::<Providers>(&response).ok_or(CoreError::NotLaFamilia)?;

        let server = StoredServer {
            url,
            name: meta.name,
            providers: providers
                .providers
                .into_iter()
                .map(|p| SignInProvider {
                    id: p.id,
                    name: p.name,
                })
                .collect(),
            authorization_endpoint: metadata.authorization_endpoint,
            token_endpoint: metadata.token_endpoint,
            revocation_endpoint: metadata.revocation_endpoint,
        };
        let known = self.local.get::<StoredServer>(KEY_SERVER)?;
        if known.is_some_and(|known| known.url != server.url) {
            let mut tokens = self.tokens.lock().await;
            self.clear_session(&mut tokens, Ending::Involuntary)?;
            // The name of the server's data stays: a server restored at a
            // new address must still be noticed as another state of the
            // vaults whose cursors the phone keeps.
        }
        self.local.set(KEY_SERVER, &server)?;
        // A scanned invitation waits until somebody is signed in.
        if let Some(code) = family::invitation_in(&address) {
            self.local.set(family::KEY_PENDING_INVITATION, &code)?;
        }
        Ok(server.info())
    }

    /// Forgets the server and whoever was signed in. Where a health identity
    /// is on the phone, perhaps the only key to those records, it refuses
    /// first (`HealthOfOther`): ask, call `allow_health_wipe`, try again.
    pub async fn forget_server(&self) -> Result<(), CoreError> {
        self.health_may_go()?;
        let out = async {
            let mut tokens = self.tokens.lock().await;
            self.clear_session(&mut tokens, Ending::Voluntary)?;
            self.local.forget_generation()?;
            self.local.remove(KEY_SERVER)
        }
        .await;
        self.end_consent();
        out
    }

    /// Starts a sign-in and returns the address to open in the system
    /// browser. `provider_id` may be left out when the server offers one
    /// provider only.
    pub fn begin_sign_in(&self, provider_id: Option<String>) -> Result<String, CoreError> {
        self.begin_sign_in_as(provider_id, String::new())
    }

    /// The same for an app that shows `language` (like `de`): the pages in
    /// the browser then speak it too, whatever the browser itself prefers.
    pub fn begin_sign_in_as(
        &self,
        provider_id: Option<String>,
        language: String,
    ) -> Result<String, CoreError> {
        let server = self.server()?;
        let verifier = random_token()?;
        let state = random_token()?;
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

        let mut url =
            Url::parse(&server.authorization_endpoint).map_err(|_| CoreError::NotLaFamilia)?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("response_type", "code")
                .append_pair("client_id", &self.config.client_id)
                .append_pair("redirect_uri", &self.config.redirect_uri)
                .append_pair("state", &state)
                .append_pair("code_challenge", &challenge)
                .append_pair("code_challenge_method", "S256");
            if let Some(provider) = provider_id.as_deref().filter(|id| !id.is_empty()) {
                query.append_pair("provider", provider);
            }
            if !language.is_empty() {
                query.append_pair("ui_locales", &language);
            }
        }
        // The app may be stopped while the browser is in front, so the
        // sign-in is remembered on disk, its secret part in the secure store.
        self.secrets.set(SECRET_VERIFIER.to_owned(), verifier)?;
        self.local.set(KEY_PENDING, &Pending { state })?;
        Ok(url.into())
    }

    /// Finishes a sign-in with the address the browser handed back to the
    /// app, and returns who signed in. The person's consent to wipe health
    /// records (`allow_health_wipe`) ends with it, whatever came of it.
    pub async fn finish_sign_in(&self, callback: String) -> Result<Account, CoreError> {
        let out = self.finish_sign_in_now(callback).await;
        self.end_consent();
        out
    }

    async fn finish_sign_in_now(&self, callback: String) -> Result<Account, CoreError> {
        let failed = |reason: &str| CoreError::SignInFailed {
            reason: reason.to_owned(),
        };
        let server = self.server()?;
        let pending = self.local.get::<Pending>(KEY_PENDING)?;
        let Some(pending) = pending else {
            return Err(failed("no sign-in is waiting"));
        };

        let is_ours = callback == self.config.redirect_uri
            || callback
                .strip_prefix(self.config.redirect_uri.as_str())
                .is_some_and(|rest| rest.starts_with('?'));
        if !is_ours {
            return Err(failed("this is not an answer to the sign-in"));
        }
        let url = Url::parse(&callback).map_err(|_| failed("the answer could not be read"))?;
        let value = |name: &str| {
            url.query_pairs()
                .find(|(key, _)| key == name)
                .map(|(_, v)| v.into_owned())
        };
        // An answer to another sign-in is not ours, and it does not end
        // ours: any page can send the app a link with a made-up state.
        if value("state").as_deref() != Some(pending.state.as_str()) {
            return Err(failed("the answer belongs to another sign-in"));
        }
        // This is the answer. Whatever it says, the sign-in is over.
        let verifier = self.secrets.get(SECRET_VERIFIER.to_owned())?;
        self.local.remove(KEY_PENDING)?;
        self.secrets.remove(SECRET_VERIFIER.to_owned())?;
        let Some(verifier) = verifier else {
            return Err(failed("no sign-in is waiting"));
        };
        if value("iss").as_deref() != Some(server.url.as_str()) {
            return Err(failed("the answer comes from another server"));
        }
        if let Some(error) = value("error") {
            return Err(CoreError::SignInFailed { reason: error });
        }
        let code = value("code").ok_or_else(|| failed("the answer holds no code"))?;

        let mut tokens = self.tokens.lock().await;
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", self.config.client_id.as_str()),
            ("code", code.as_str()),
            ("redirect_uri", self.config.redirect_uri.as_str()),
            ("code_verifier", verifier.as_str()),
        ];
        let response = self
            .send("POST", &server.token_endpoint, None, Some(&form))
            .await?;
        if response.status != 200 {
            let reason = parse::<OAuthError>(&response)
                .map_or_else(|| "the server refused the code".to_owned(), |e| e.error);
            return Err(CoreError::SignInFailed { reason });
        }
        let answer = parse::<TokenResponse>(&response)
            .ok_or_else(|| failed("the tokens could not be read"))?;
        self.keep(&mut tokens, answer)?;
        drop(tokens);

        let account = match self.refresh_account().await {
            Err(error @ CoreError::HealthOfOther { .. }) => {
                // The code is spent and cannot be used again: the new tokens
                // are given up, and signing in starts afresh.
                self.drop_new_sign_in().await;
                return Err(error);
            }
            other => other?,
        };
        self.use_pending_invitation().await;
        Ok(account)
    }

    /// Asks the server who is signed in and remembers the answer.
    pub async fn refresh_account(&self) -> Result<Account, CoreError> {
        let server = self.server()?;
        let response = self
            .authorized("GET", &format!("{}{}", server.url, paths::ME), None)
            .await?;
        if response.status != 200 {
            return Err(refusal(&response));
        }
        let account: Account = parse::<Me>(&response)
            .ok_or(CoreError::NotLaFamilia)?
            .into();
        // Health data belongs to one person: another one signing in finds
        // none of it.
        self.health_signed_in(&account)?;
        self.local.set(KEY_ACCOUNT, &account)?;
        self.health_note_name(&account)?;
        Ok(account)
    }

    /// Signs out: the server ends the sign-in if it can be reached, and the
    /// phone forgets it either way.
    ///
    /// Where a health identity is on the phone, perhaps the only key to those
    /// records, it refuses first (`HealthOfOther`), whatever the state of
    /// health is shown as: ask, call `allow_health_wipe`, try again.
    pub async fn sign_out(&self) -> Result<(), CoreError> {
        self.health_may_go()?;
        let out = self.sign_out_now().await;
        self.end_consent();
        out
    }
}

impl Core {
    async fn sign_out_now(&self) -> Result<(), CoreError> {
        let mut tokens = self.tokens.lock().await;
        let refresh = match tokens.unsaved_refresh.clone() {
            Some(token) => Some(token),
            None => self.secrets.get(SECRET_REFRESH.to_owned())?,
        };
        if let (Some(refresh), Ok(server)) = (refresh, self.server()) {
            let form = [
                ("token", refresh.as_str()),
                ("client_id", self.config.client_id.as_str()),
            ];
            // Offline is no reason to stay signed in on this phone.
            let _ = self
                .send("POST", &server.revocation_endpoint, None, Some(&form))
                .await;
        }
        self.clear_session(&mut tokens, Ending::Voluntary)
    }
}

impl Core {
    /// Gives up a sign-in that just finished, without touching anything of
    /// the family or the health records: its tokens are revoked as far as the
    /// server can be reached, and forgotten either way.
    async fn drop_new_sign_in(&self) {
        let mut tokens = self.tokens.lock().await;
        let refresh = match tokens.unsaved_refresh.clone() {
            Some(token) => Some(token),
            None => self.secrets.get(SECRET_REFRESH.to_owned()).ok().flatten(),
        };
        if let (Some(refresh), Ok(server)) = (refresh, self.server()) {
            let form = [
                ("token", refresh.as_str()),
                ("client_id", self.config.client_id.as_str()),
            ];
            let _ = self
                .send("POST", &server.revocation_endpoint, None, Some(&form))
                .await;
        }
        *tokens = Tokens::default();
        let _ = self.secrets.remove(SECRET_REFRESH.to_owned());
    }

    pub(crate) fn server(&self) -> Result<StoredServer, CoreError> {
        self.local
            .get::<StoredServer>(KEY_SERVER)?
            .ok_or(CoreError::NoServer)
    }

    /// Ends the sign-in. `ending` says whether the person meant it, which
    /// decides what of the health records' keys stays (see `health`).
    fn clear_session(&self, tokens: &mut Tokens, ending: Ending) -> Result<(), CoreError> {
        *tokens = Tokens::default();
        self.local.clear_family()?;
        self.keep_photos_of(&[])?;
        self.end_health(ending)?;
        self.local.remove(family::KEY_HOUSEHOLDS)?;
        self.local.remove(family::KEY_PENDING_INVITATION)?;
        self.local.remove(KEY_ACCOUNT)?;
        self.local.remove(news::KEY_TOLD)?;
        self.local.remove(push::KEY_PUSH)?;
        self.local.remove(KEY_PENDING)?;
        self.secrets.remove(SECRET_VERIFIER.to_owned())?;
        self.secrets.remove(SECRET_REFRESH.to_owned())?;
        Ok(())
    }

    /// Takes over the tokens of an answer. The refresh token goes to the
    /// secure store before the access token is used for anything: the server
    /// has already retired the one before it.
    fn keep(&self, tokens: &mut Tokens, answer: TokenResponse) -> Result<(), CoreError> {
        if let Err(error) = self
            .secrets
            .set(SECRET_REFRESH.to_owned(), answer.refresh_token.clone())
        {
            tokens.unsaved_refresh = Some(answer.refresh_token);
            tokens.access = None;
            return Err(error.into());
        }
        tokens.unsaved_refresh = None;
        tokens.access = Some((
            answer.access_token,
            Instant::now() + Duration::from_secs(answer.expires_in),
        ));
        Ok(())
    }

    async fn send(
        &self,
        method: &str,
        url: &str,
        bearer: Option<&str>,
        form: Option<&[(&str, &str)]>,
    ) -> Result<HttpResponse, CoreError> {
        let mut headers = vec![
            HttpHeader {
                name: "Accept".to_owned(),
                value: "application/json".to_owned(),
            },
            HttpHeader {
                name: "User-Agent".to_owned(),
                value: format!("{}/{}", self.config.client_id, self.config.app_version),
            },
        ];
        if let Some(token) = bearer {
            headers.push(HttpHeader {
                name: "Authorization".to_owned(),
                value: format!("Bearer {token}"),
            });
        }
        let body = form.map(|pairs| {
            headers.push(HttpHeader {
                name: "Content-Type".to_owned(),
                value: "application/x-www-form-urlencoded".to_owned(),
            });
            url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(pairs)
                .finish()
                .into_bytes()
        });
        let request = HttpRequest {
            method: method.to_owned(),
            url: url.to_owned(),
            headers,
            body,
        };
        Ok(self.transport.send(request).await?)
    }

    /// A request with the access token. `body` is a content type and the
    /// bytes; `accept` is what the answer should be.
    async fn send_with(
        &self,
        method: &str,
        url: &str,
        token: &str,
        accept: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<HttpResponse, CoreError> {
        let mut headers = vec![
            HttpHeader {
                name: "Accept".to_owned(),
                value: accept.to_owned(),
            },
            HttpHeader {
                name: "User-Agent".to_owned(),
                value: format!("{}/{}", self.config.client_id, self.config.app_version),
            },
            HttpHeader {
                name: "Authorization".to_owned(),
                value: format!("Bearer {token}"),
            },
        ];
        if let Some((content_type, _)) = body {
            headers.push(HttpHeader {
                name: "Content-Type".to_owned(),
                value: content_type.to_owned(),
            });
        }
        let request = HttpRequest {
            method: method.to_owned(),
            url: url.to_owned(),
            headers,
            body: body.map(|(_, bytes)| bytes.to_vec()),
        };
        Ok(self.transport.send(request).await?)
    }

    /// An access token that is good for a while yet, refreshed if need be.
    /// `rejected` is a token the server has just refused: it is replaced,
    /// unless another request has replaced it already.
    async fn access_token(&self, rejected: Option<&str>) -> Result<String, CoreError> {
        let mut tokens = self.tokens.lock().await;
        if let Some((token, until)) = &tokens.access
            && Instant::now() + REFRESH_AHEAD < *until
            && rejected != Some(token.as_str())
        {
            return Ok(token.clone());
        }
        let server = self.server()?;
        let refresh = match tokens.unsaved_refresh.clone() {
            Some(token) => token,
            None => self
                .secrets
                .get(SECRET_REFRESH.to_owned())?
                .ok_or(CoreError::SignInRequired)?,
        };
        let form = [
            ("grant_type", "refresh_token"),
            ("client_id", self.config.client_id.as_str()),
            ("refresh_token", refresh.as_str()),
        ];
        // No answer changes nothing: the token is tried again next time, and
        // the server accepts it once more if its answer was lost on the way.
        let response = self
            .send("POST", &server.token_endpoint, None, Some(&form))
            .await?;
        match response.status {
            200 => {
                let answer = parse::<TokenResponse>(&response).ok_or(CoreError::NotLaFamilia)?;
                let access = answer.access_token.clone();
                self.keep(&mut tokens, answer)?;
                Ok(access)
            }
            400 | 401 => {
                // The server has ended this sign-in. Keeping its remains
                // would only repeat the refusal.
                self.clear_session(&mut tokens, Ending::Involuntary)?;
                Err(CoreError::SignInRequired)
            }
            status => Err(CoreError::Server {
                status,
                code: "unavailable".to_owned(),
                reason: "the server could not renew the sign-in".to_owned(),
            }),
        }
    }

    /// A request as the signed-in person. A token the server no longer
    /// accepts is renewed once; if that does not help, the sign-in is over.
    pub(crate) async fn authorized(
        &self,
        method: &str,
        url: &str,
        json: Option<&[u8]>,
    ) -> Result<HttpResponse, CoreError> {
        let body = json.map(|bytes| ("application/json", bytes));
        self.authorized_with(method, url, "application/json", body)
            .await
    }

    /// Like [`Core::authorized`], for a body and an answer of any type.
    pub(crate) async fn authorized_with(
        &self,
        method: &str,
        url: &str,
        accept: &str,
        body: Option<(&str, &[u8])>,
    ) -> Result<HttpResponse, CoreError> {
        let token = self.access_token(None).await?;
        let response = self.send_with(method, url, &token, accept, body).await?;
        if response.status != 401 {
            return Ok(response);
        }
        let token = self.access_token(Some(&token)).await?;
        let response = self.send_with(method, url, &token, accept, body).await?;
        if response.status == 401 {
            let mut tokens = self.tokens.lock().await;
            self.clear_session(&mut tokens, Ending::Involuntary)?;
            return Err(CoreError::SignInRequired);
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_reduced_to_the_servers_origin() {
        let ok = |text: &str| normalise(text, PlainHttp::Never).unwrap();
        assert_eq!(ok("family.example.org"), "https://family.example.org");
        assert_eq!(
            ok("  https://family.example.org/  "),
            "https://family.example.org"
        );
        assert_eq!(
            ok("https://family.example.org/connect?invite=abc"),
            "https://family.example.org"
        );
        assert_eq!(
            ok("https://family.example.org:8443/x"),
            "https://family.example.org:8443"
        );
        assert_eq!(
            ok("HTTPS://Family.Example.org"),
            "https://family.example.org"
        );
    }

    #[test]
    fn plain_http_is_never_accepted_by_default() {
        for text in [
            "http://127.0.0.1:8787",
            "http://localhost",
            "http://[::1]:1",
        ] {
            assert_eq!(
                normalise(text, PlainHttp::Never),
                Err(CoreError::Insecure),
                "{text}"
            );
        }
    }

    #[test]
    fn loopback_allows_plain_http_to_this_machine_only() {
        for (text, origin) in [
            ("http://127.0.0.1:8787/connect", "http://127.0.0.1:8787"),
            ("http://127.1.2.3:80", "http://127.1.2.3"),
            ("http://localhost:5556", "http://localhost:5556"),
            ("http://LOCALHOST:5556", "http://localhost:5556"),
            ("http://[::1]:8787", "http://[::1]:8787"),
            ("http://10.0.2.2:8787", "http://10.0.2.2:8787"),
        ] {
            assert_eq!(normalise(text, PlainHttp::Loopback).unwrap(), origin);
        }
        for text in [
            "http://10.0.0.5:8787",
            "http://10.0.2.3:8787",
            "http://192.168.1.2",
            "http://[fc00::1]",
            "http://printer.local",
            "http://localhost.example.org",
            "http://128.0.0.1",
        ] {
            assert_eq!(
                normalise(text, PlainHttp::Loopback),
                Err(CoreError::Insecure),
                "{text}"
            );
        }
        // https needs no allowance, anywhere.
        assert!(normalise("https://10.0.0.5", PlainHttp::Never).is_ok());
    }

    #[test]
    fn what_is_not_an_address_is_refused() {
        for text in [
            "",
            "   ",
            "two words",
            "ftp://example.org",
            "https://",
            "https://user:pw@example.org",
        ] {
            assert_eq!(
                normalise(text, PlainHttp::Loopback),
                Err(CoreError::BadAddress),
                "{text:?}"
            );
        }
    }
}
