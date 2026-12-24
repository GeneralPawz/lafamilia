//! The La Familia server.
//!
//! Sign-in comes first: the server is an OpenID Connect relying party
//! towards the family's identity provider and an OAuth 2.0 authorization
//! server towards the apps. Everything a route needs is in [`AppState`].

pub mod admin;
pub mod auth;
pub mod backup;
pub mod blobs;
pub mod config;
pub mod db;
mod error;
pub mod family;
pub mod feeds;
pub mod keys;
pub mod live;
pub mod lock;
pub mod oidc;
mod pages;
mod private;
pub mod push;
pub mod secrets;
pub mod setup;
mod source;
pub mod store;
#[cfg(feature = "test-support")]
pub mod testing;
pub mod vaults;
pub mod webpush;
pub mod wishes;

use std::ops::Deref;
use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use lafamilia_api::{
    API_VERSION, ServerMeta, blob_paths, family_paths, feed_paths, health_paths, paths, push_paths,
    wish_paths,
};

use crate::config::{Config, ProviderConfig};
use crate::db::{Clock, Db, DbError};
pub use crate::error::ApiError;
use crate::oidc::Oidc;
use crate::secrets::ServerKey;

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("cannot use the data folder {path}: {reason}")]
    DataDir { path: String, reason: String },
    #[error("cannot read the certificate in extra_ca_file, {path}: {reason}")]
    ExtraCa { path: String, reason: String },
    #[error(transparent)]
    Db(#[from] DbError),
    #[error(transparent)]
    Key(#[from] secrets::KeyError),
    #[error(transparent)]
    Oidc(#[from] oidc::OidcError),
    #[error("push: {0}")]
    Push(String),
}

/// How often what ran out is deleted.
const CLEAN_UP_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);

pub struct Inner {
    pub config: Config,
    pub db: Db,
    pub key: ServerKey,
    pub oidc: Oidc,
    pub clock: Clock,
    pub live: Arc<live::Live>,
    pub push: push::Push,
    pub renders: feeds::Renders,
}

/// What every route works with. Cheap to clone.
#[derive(Clone)]
pub struct AppState(Arc<Inner>);

impl Deref for AppState {
    type Target = Inner;

    fn deref(&self) -> &Inner {
        &self.0
    }
}

/// What a provider's sealed secret is bound to.
pub(crate) fn provider_context(id: &str) -> String {
    format!("provider:{id}")
}

impl AppState {
    /// Opens the data folder: the database, the server's key, and the HTTP
    /// client for the providers.
    pub fn open(config: Config) -> Result<Self, StartError> {
        let fail = |reason: String| StartError::DataDir {
            path: config.data_dir.display().to_string(),
            reason,
        };
        private::data_dir(&config.data_dir).map_err(|e| fail(e.to_string()))?;
        blobs::prepare(&config.data_dir).map_err(|e| fail(e.to_string()))?;
        let db = Db::open(&config.data_dir.join("lafamilia.db"))?;
        let key = ServerKey::load_or_create(&config.data_dir)?;
        let extra_ca = match &config.extra_ca_file {
            Some(path) => Some(std::fs::read(path).map_err(|e| StartError::ExtraCa {
                path: path.display().to_string(),
                reason: e.to_string(),
            })?),
            None => None,
        };
        let oidc = Oidc::new(extra_ca.as_deref())?;
        let push = push::Push::new(
            &config.push_hosts,
            config.allow_http,
            &config.public_url,
            extra_ca.as_deref(),
        )
        .map_err(StartError::Push)?;
        Ok(Self(Arc::new(Inner {
            config,
            db,
            key,
            oidc,
            clock: Clock::default(),
            live: Arc::default(),
            push,
            renders: feeds::Renders::new(),
        })))
    }

    /// The providers people can sign in with: those of the configuration
    /// file, then those added while the server ran.
    pub async fn providers(&self) -> Result<Vec<ProviderConfig>, DbError> {
        let stored = self.db.call(|conn| store::stored_providers(conn)).await?;
        let mut providers = self.config.providers.clone();
        for p in stored {
            if providers.iter().any(|known| known.id == p.id) {
                continue;
            }
            let client_secret = match &p.sealed_secret {
                Some(sealed) => match self.key.open(&provider_context(&p.id), sealed) {
                    Ok(secret) => Some(secret),
                    Err(error) => {
                        // Without its secret the provider would only fail
                        // later, at the provider, with a worse message.
                        tracing::error!(provider = %p.id, %error, "a provider's secret cannot be opened; the provider is left out");
                        continue;
                    }
                },
                None => None,
            };
            providers.push(ProviderConfig {
                id: p.id,
                name: p.name,
                issuer: p.issuer,
                client_id: p.client_id,
                client_secret,
                scopes: p.scopes,
            });
        }
        Ok(providers)
    }

    /// Deletes the sign-ins, codes, grants and invitations that ran out.
    pub async fn clean_up(&self) -> Result<store::Purged, DbError> {
        let now = self.clock.now();
        let sessions = self.config.sessions;
        let mut purged = self
            .db
            .call(move |conn| store::purge_expired(conn, now, &sessions))
            .await?;
        let data_dir = self.config.data_dir.clone();
        purged.blobs = self
            .db
            .call(move |conn| blobs::collect_garbage(conn, &data_dir, now))
            .await?;
        Ok(purged)
    }

    /// Cleans up now and then every hour, for as long as the server runs.
    pub fn spawn_clean_up(&self) -> tokio::task::JoinHandle<()> {
        let state = self.clone();
        tokio::spawn(async move {
            let mut every_hour = tokio::time::interval(CLEAN_UP_EVERY);
            loop {
                // The first tick comes at once: the clean-up at start.
                every_hour.tick().await;
                match state.clean_up().await {
                    Ok(purged) => tracing::debug!(?purged, "expired rows deleted"),
                    Err(error) => tracing::warn!(%error, "the clean-up of expired rows failed"),
                }
            }
        })
    }

    /// Starts what wakes closed apps: it reads the live notices and sends
    /// the pushes. Without it nothing is pushed.
    pub fn spawn_push(&self) {
        push::Push::spawn(self);
    }

    pub async fn provider(&self, id: &str) -> Result<Option<ProviderConfig>, DbError> {
        Ok(self.providers().await?.into_iter().find(|p| p.id == id))
    }

    /// Where a provider sends the browser back to. This address is what the
    /// administrator registers at the provider.
    pub fn callback_uri(&self, provider_id: &str) -> String {
        format!(
            "{}{}{provider_id}",
            self.config.public_url,
            paths::CALLBACK_PREFIX
        )
    }
}

async fn healthz() -> &'static str {
    "ok"
}

async fn readyz(State(state): State<AppState>) -> Result<&'static str, StatusCode> {
    state
        .db
        .call(|conn| conn.query_row("SELECT 1", [], |row| row.get::<_, i64>(0)))
        .await
        .map(|_| "ok")
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

async fn meta(State(state): State<AppState>) -> Json<ServerMeta> {
    Json(ServerMeta {
        name: state.config.name.clone(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        api: API_VERSION,
    })
}

/// Every route of the server.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(paths::HEALTHZ, get(healthz))
        .route(paths::READYZ, get(readyz))
        .route(paths::META, get(meta))
        .route(paths::AUTH_SERVER_METADATA, get(auth::metadata))
        .route(paths::PROVIDERS, get(auth::providers))
        .route(paths::AUTHORIZE, get(auth::authorize))
        .route(
            &format!("{}{{provider}}", paths::CALLBACK_PREFIX),
            get(auth::callback),
        )
        .route(paths::CONSENT, post(auth::consent))
        .route(paths::TOKEN, post(auth::token))
        .route(paths::REVOKE, post(auth::revoke))
        .route(paths::ME, get(auth::me))
        .route(
            family_paths::HOUSEHOLDS,
            get(family::list).post(family::create),
        )
        .route(
            &format!("{}/{{id}}", family_paths::HOUSEHOLDS),
            post(family::rename),
        )
        .route(
            &format!(
                "{}/{{id}}{}/{{person}}",
                family_paths::HOUSEHOLDS,
                family_paths::MEMBERS_SUFFIX
            ),
            post(family::set_role).delete(family::remove_member),
        )
        .route(
            &format!(
                "{}/{{id}}{}",
                family_paths::HOUSEHOLDS,
                family_paths::INVITATIONS_SUFFIX
            ),
            get(family::invitations).post(family::invite),
        )
        .route(
            &format!(
                "{}/{{id}}{}/{{invitation}}",
                family_paths::HOUSEHOLDS,
                family_paths::INVITATIONS_SUFFIX
            ),
            delete(family::withdraw),
        )
        .route(
            &format!(
                "{}/{{id}}{}",
                family_paths::HOUSEHOLDS,
                health_paths::MEMBERS_SUFFIX
            ),
            post(family::add_managed),
        )
        .route(family_paths::ACCEPT_INVITATION, post(family::accept))
        .route(health_paths::KEYS, get(keys::get).post(keys::set))
        .route(health_paths::LINKS, post(keys::put_link))
        .route(
            &format!("{}/{{id}}", health_paths::LINKS),
            get(keys::get_link).delete(keys::delete_link),
        )
        .route(health_paths::VAULTS, get(vaults::list).post(vaults::create))
        .route(
            &format!("{}/{{id}}", health_paths::VAULTS),
            delete(vaults::remove),
        )
        .route(
            &format!(
                "{}/{{id}}{}",
                health_paths::VAULTS,
                health_paths::EPOCHS_SUFFIX
            ),
            post(vaults::advance),
        )
        .route(family_paths::SYNC, post(family::sync))
        .route(
            &format!(
                "{}/{{space}}{}/{{hash}}",
                blob_paths::SPACES,
                blob_paths::BLOBS_SUFFIX
            ),
            get(blobs::get).head(blobs::head).put(blobs::put),
        )
        .route(family_paths::LIVE, get(live::stream))
        .route(push_paths::PUSH, put(push::put).delete(push::remove))
        .route(push_paths::KEY, get(push::key))
        .route(
            &format!(
                "{}/{{space}}{}",
                feed_paths::SPACES,
                feed_paths::FEEDS_SUFFIX
            ),
            get(feeds::list).post(feeds::create),
        )
        .route(
            &format!(
                "{}/{{space}}{}/{{id}}",
                feed_paths::SPACES,
                feed_paths::FEEDS_SUFFIX
            ),
            delete(feeds::remove),
        )
        .route(&format!("{}/{{file}}", feed_paths::FEEDS), get(feeds::file))
        .route(
            &format!(
                "{}/{{space}}{}/{{list}}{}",
                wish_paths::SPACES,
                wish_paths::WISHLISTS,
                wish_paths::SHARES
            ),
            get(wishes::shares).post(wishes::share),
        )
        .route(
            &format!(
                "{}/{{space}}{}/{{list}}{}/{{id}}",
                wish_paths::SPACES,
                wish_paths::WISHLISTS,
                wish_paths::SHARES
            ),
            delete(wishes::unshare),
        )
        .route(
            &format!(
                "{}/{{space}}{}/{{list}}{}",
                wish_paths::SPACES,
                wish_paths::WISHLISTS,
                wish_paths::RESERVATIONS
            ),
            get(wishes::reservations).post(wishes::reserve_as_member),
        )
        .route(
            &format!("{}/{{token}}", wish_paths::PAGE),
            get(wishes::show),
        )
        .route(
            &format!("{}/{{token}}{}", wish_paths::PAGE, wish_paths::RESERVE),
            post(wishes::reserve),
        )
        .route(
            &format!("{}/{{token}}{}", wish_paths::PAGE, wish_paths::UNDO),
            post(wishes::undo),
        )
        .route("/setup", get(setup::show))
        .route("/setup/provider", post(setup::add_provider))
        .route("/setup/claim", get(setup::claim))
        .route("/connect", get(setup::connect))
        .with_state(state)
}
