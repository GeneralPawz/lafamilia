//! The server's configuration: a TOML file, a few environment variables over
//! it, and the checks that refuse a configuration that is not safe to run.
//!
//! Secrets never sit in the file. A provider's client secret is named by an
//! environment variable or a mounted file.

use std::collections::BTreeSet;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use url::Url;

use crate::source::{Cidr, default_trusted};

/// The app clients that ship with La Familia. A public client has no secret,
/// so its redirect addresses are what identifies it.
///
/// A loopback address without a port, as the command line client has it, is
/// registered for any port (RFC 8252 section 7.3): see [`redirect_matches`].
const BUILT_IN_CLIENTS: &[(&str, &str, &[&str])] = &[
    (
        "lafamilia-android",
        "La Familia for Android",
        &[
            "io.generalpawz.lafamilia:/oauth",
            "io.generalpawz.lafamilia.dev:/oauth",
        ],
    ),
    (
        "lafamilia-cli",
        "La Familia on the command line",
        &["http://127.0.0.1/callback", "http://[::1]/callback"],
    ),
];

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {reason}")]
    Read { path: PathBuf, reason: String },
    #[error("{path} is not valid: {reason}")]
    Parse { path: PathBuf, reason: String },
    #[error("configuration refused: {0}")]
    Invalid(String),
}

fn invalid<T>(reason: impl Into<String>) -> Result<T, ConfigError> {
    Err(ConfigError::Invalid(reason.into()))
}

/// The configuration as it is written.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawConfig {
    pub name: Option<String>,
    pub public_url: Option<String>,
    pub listen: Option<String>,
    pub data_dir: Option<PathBuf>,
    #[serde(default)]
    pub allow_http: bool,
    pub extra_ca_file: Option<PathBuf>,
    /// The reverse proxies whose `X-Forwarded-For` is believed: addresses or
    /// networks. Without it, this machine only.
    pub trusted_proxies: Option<Vec<String>>,
    /// What a household may keep in photos, in megabytes. Without it, 2048.
    pub blob_quota_mb: Option<u64>,
    /// What the stored operations of one space may add up to, in megabytes.
    /// Without it, 256.
    pub space_quota_mb: Option<u64>,
    /// Names of push services that may be at an address of this machine or
    /// its network, for a family's own ntfy. Every other push service must
    /// be on the internet.
    pub push_hosts: Option<Vec<String>>,
    #[serde(default)]
    pub sessions: RawSessions,
    #[serde(default)]
    pub oidc: Vec<RawProvider>,
    #[serde(default)]
    pub oauth_clients: Vec<RawClient>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawSessions {
    pub access_minutes: Option<u64>,
    pub idle_days: Option<u64>,
    pub max_days: Option<u64>,
    pub refresh_leeway_seconds: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawProvider {
    pub id: String,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret_env: Option<String>,
    pub client_secret_file: Option<PathBuf>,
    pub scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawClient {
    pub client_id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
}

/// The configuration after its checks.
#[derive(Debug, Clone)]
pub struct Config {
    pub name: String,
    /// Without a trailing slash.
    pub public_url: String,
    pub listen: SocketAddr,
    pub data_dir: PathBuf,
    pub allow_http: bool,
    pub extra_ca_file: Option<PathBuf>,
    pub trusted_proxies: Vec<Cidr>,
    /// What a household may keep in photos, in bytes.
    pub blob_quota_bytes: u64,
    /// What the stored operations of one space may add up to, in bytes.
    pub space_quota_bytes: u64,
    /// Lowercase host names that a push endpoint may have although they
    /// stand for a private address.
    pub push_hosts: Vec<String>,
    pub sessions: Sessions,
    pub providers: Vec<ProviderConfig>,
    pub clients: Vec<ClientConfig>,
}

/// How long a sign-in lasts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sessions {
    pub access_seconds: i64,
    pub idle_seconds: i64,
    pub max_seconds: i64,
    /// For this long the refresh token replaced last is accepted once more,
    /// so that an answer lost on a bad connection does not sign a phone out.
    pub refresh_leeway_seconds: i64,
}

impl Default for Sessions {
    fn default() -> Self {
        Self {
            access_seconds: 15 * 60,
            idle_seconds: 90 * 86_400,
            max_seconds: 365 * 86_400,
            refresh_leeway_seconds: 60,
        }
    }
}

/// An identity provider, from the file or from the database.
#[derive(Clone, PartialEq, Eq)]
pub struct ProviderConfig {
    pub id: String,
    pub name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub scopes: Vec<String>,
}

impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("id", &self.id)
            .field("issuer", &self.issuer)
            .field("client_id", &self.client_id)
            .field("client_secret", &self.client_secret.as_ref().map(|_| "…"))
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfig {
    pub client_id: String,
    pub name: String,
    pub redirect_uris: Vec<String>,
}

impl ClientConfig {
    /// Whether the app may be sent back to `uri`.
    pub fn accepts_redirect(&self, uri: &str) -> bool {
        self.redirect_uris
            .iter()
            .any(|registered| redirect_matches(registered, uri))
    }
}

/// The room for the stored operations of one space, in megabytes, unless
/// the administrator says otherwise (`space_quota_mb`).
pub const DEFAULT_SPACE_QUOTA_MB: u64 = 256;

pub const DEFAULT_SCOPES: &[&str] = &["profile", "email"];

impl Config {
    /// Reads the file (if one is given), lets the environment override the
    /// plain settings, and checks the result.
    pub fn load(path: Option<&Path>) -> Result<Self, ConfigError> {
        let mut raw = match path {
            Some(path) => {
                let text = std::fs::read_to_string(path).map_err(|e| ConfigError::Read {
                    path: path.to_owned(),
                    reason: e.to_string(),
                })?;
                toml::from_str::<RawConfig>(&text).map_err(|e| ConfigError::Parse {
                    path: path.to_owned(),
                    reason: e.to_string(),
                })?
            }
            None => RawConfig::default(),
        };
        let env = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
        if let Some(v) = env("LAFAMILIA_NAME") {
            raw.name = Some(v);
        }
        if let Some(v) = env("LAFAMILIA_PUBLIC_URL") {
            raw.public_url = Some(v);
        }
        if let Some(v) = env("LAFAMILIA_LISTEN") {
            raw.listen = Some(v);
        }
        if let Some(v) = env("LAFAMILIA_DATA_DIR") {
            raw.data_dir = Some(v.into());
        }
        if let Some(v) = env("LAFAMILIA_ALLOW_HTTP") {
            raw.allow_http = matches!(v.as_str(), "1" | "true" | "yes");
        }
        if let Some(v) = env("LAFAMILIA_BLOB_QUOTA_MB") {
            raw.blob_quota_mb = Some(v.trim().parse().map_err(|_| {
                ConfigError::Invalid(format!("LAFAMILIA_BLOB_QUOTA_MB is not a number: {v}"))
            })?);
        }
        if let Some(v) = env("LAFAMILIA_SPACE_QUOTA_MB") {
            raw.space_quota_mb = Some(v.trim().parse().map_err(|_| {
                ConfigError::Invalid(format!("LAFAMILIA_SPACE_QUOTA_MB is not a number: {v}"))
            })?);
        }
        if let Some(v) = env("LAFAMILIA_TRUSTED_PROXIES") {
            raw.trusted_proxies = Some(v.split(',').map(|part| part.trim().to_owned()).collect());
        }
        if let Some(v) = env("LAFAMILIA_PUSH_HOSTS") {
            raw.push_hosts = Some(v.split(',').map(|part| part.trim().to_owned()).collect());
        }
        Self::from_raw(raw, &|name| std::env::var(name).ok())
    }

    /// The checks. `env` looks up a provider's secret; tests pass their own.
    pub fn from_raw(
        raw: RawConfig,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, ConfigError> {
        let Some(public_url) = raw.public_url else {
            return invalid("public_url is missing: the address people reach this server at");
        };
        let public_url = checked_base_url(&public_url, raw.allow_http, "public_url")?;
        let listen = raw.listen.as_deref().unwrap_or("127.0.0.1:8787");
        let listen: SocketAddr = listen
            .parse()
            .map_err(|_| ConfigError::Invalid(format!("listen is not an address: {listen}")))?;
        let Some(data_dir) = raw.data_dir else {
            return invalid("data_dir is missing: the folder for the database, files and keys");
        };

        let trusted_proxies = match &raw.trusted_proxies {
            Some(list) => list
                .iter()
                .map(|text| Cidr::parse(text))
                .collect::<Result<Vec<_>, _>>()
                .map_err(ConfigError::Invalid)?,
            None => default_trusted(),
        };

        let blob_quota_mb = within("blob_quota_mb", raw.blob_quota_mb, 1, 100_000_000)?
            .map_or(lafamilia_api::DEFAULT_BLOB_QUOTA_MB, |mb| mb as u64);

        let space_quota_mb = within("space_quota_mb", raw.space_quota_mb, 1, 100_000_000)?
            .map_or(DEFAULT_SPACE_QUOTA_MB, |mb| mb as u64);

        let push_hosts = raw
            .push_hosts
            .iter()
            .flatten()
            .map(|host| checked_push_host(host))
            .collect::<Result<Vec<_>, _>>()?;

        let defaults = Sessions::default();
        let sessions = Sessions {
            access_seconds: within(
                "sessions.access_minutes",
                raw.sessions.access_minutes,
                1,
                60,
            )?
            .map_or(defaults.access_seconds, |m| m * 60),
            idle_seconds: within("sessions.idle_days", raw.sessions.idle_days, 1, 365)?
                .map_or(defaults.idle_seconds, |d| d * 86_400),
            max_seconds: within("sessions.max_days", raw.sessions.max_days, 1, 730)?
                .map_or(defaults.max_seconds, |d| d * 86_400),
            refresh_leeway_seconds: within(
                "sessions.refresh_leeway_seconds",
                raw.sessions.refresh_leeway_seconds,
                0,
                300,
            )?
            .unwrap_or(defaults.refresh_leeway_seconds),
        };

        let mut ids = BTreeSet::new();
        let mut providers = Vec::new();
        for p in raw.oidc {
            check_provider_id(&p.id)?;
            if !ids.insert(p.id.clone()) {
                return invalid(format!("oidc provider {} is listed twice", p.id));
            }
            let client_secret = match (&p.client_secret_env, &p.client_secret_file) {
                (Some(_), Some(_)) => {
                    return invalid(format!(
                        "oidc provider {}: give client_secret_env or client_secret_file, not both",
                        p.id
                    ));
                }
                (Some(name), None) => match env(name) {
                    None => {
                        return invalid(format!(
                            "oidc provider {}: the environment variable {name} is not set",
                            p.id
                        ));
                    }
                    Some(secret) if secret.trim().is_empty() => {
                        return invalid(format!(
                            "oidc provider {}: the environment variable {name} (client_secret_env) is empty",
                            p.id
                        ));
                    }
                    Some(secret) => Some(secret.trim().to_owned()),
                },
                (None, Some(path)) => {
                    let secret = std::fs::read_to_string(path).map_err(|e| {
                        ConfigError::Invalid(format!(
                            "oidc provider {}: cannot read {}: {e}",
                            p.id,
                            path.display()
                        ))
                    })?;
                    let secret = secret.trim();
                    if secret.is_empty() {
                        return invalid(format!(
                            "oidc provider {}: {} (client_secret_file) is empty",
                            p.id,
                            path.display()
                        ));
                    }
                    Some(secret.to_owned())
                }
                (None, None) => None,
            };
            providers.push(ProviderConfig {
                issuer: checked_issuer(&p.issuer, raw.allow_http)?,
                name: checked_name(&p.name, "oidc provider name")?,
                client_id: checked_name(&p.client_id, "oidc client_id")?,
                client_secret,
                scopes: checked_scopes(p.scopes)?,
                id: p.id,
            });
        }

        let mut clients: Vec<ClientConfig> = BUILT_IN_CLIENTS
            .iter()
            .map(|(id, name, uris)| ClientConfig {
                client_id: (*id).to_owned(),
                name: (*name).to_owned(),
                redirect_uris: uris.iter().map(|u| (*u).to_owned()).collect(),
            })
            .collect();
        for c in raw.oauth_clients {
            if clients.iter().any(|known| known.client_id == c.client_id) {
                return invalid(format!("oauth client {} is listed twice", c.client_id));
            }
            if c.redirect_uris.is_empty() || c.redirect_uris.len() > 10 {
                return invalid(format!(
                    "oauth client {}: one to ten redirect_uris are needed",
                    c.client_id
                ));
            }
            for uri in &c.redirect_uris {
                check_redirect_uri(uri).map_err(|e| {
                    ConfigError::Invalid(format!("oauth client {}: {e}", c.client_id))
                })?;
            }
            clients.push(ClientConfig {
                client_id: checked_name(&c.client_id, "oauth client_id")?,
                name: checked_name(&c.name, "oauth client name")?,
                redirect_uris: c.redirect_uris,
            });
        }

        Ok(Self {
            name: raw.name.unwrap_or_else(|| "La Familia".to_owned()),
            public_url,
            listen,
            data_dir,
            allow_http: raw.allow_http,
            extra_ca_file: raw.extra_ca_file,
            trusted_proxies,
            blob_quota_bytes: blob_quota_mb * 1024 * 1024,
            space_quota_bytes: space_quota_mb * 1024 * 1024,
            push_hosts,
            sessions,
            providers,
            clients,
        })
    }

    pub fn is_https(&self) -> bool {
        self.public_url.starts_with("https://")
    }

    pub fn client(&self, client_id: &str) -> Option<&ClientConfig> {
        self.clients.iter().find(|c| c.client_id == client_id)
    }
}

/// A host name as the configuration lists it: letters, digits, hyphens and
/// dots, without a scheme, port or path. Returned in lowercase.
fn checked_push_host(host: &str) -> Result<String, ConfigError> {
    let host = host.trim().to_ascii_lowercase();
    let plain = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.');
    if plain {
        Ok(host)
    } else {
        invalid(format!(
            "push_hosts: {host:?} is not a host name (no https://, port or path)"
        ))
    }
}

fn within(name: &str, value: Option<u64>, min: u64, max: u64) -> Result<Option<i64>, ConfigError> {
    match value {
        None => Ok(None),
        Some(v) if (min..=max).contains(&v) => Ok(Some(v as i64)),
        Some(v) => invalid(format!("{name} is {v}; it must be between {min} and {max}")),
    }
}

/// A URL that is only an origin: `https://host[:port]`, returned without the
/// trailing slash.
fn checked_base_url(text: &str, allow_http: bool, what: &str) -> Result<String, ConfigError> {
    let url = Url::parse(text)
        .map_err(|e| ConfigError::Invalid(format!("{what} is not a URL ({e}): {text}")))?;
    check_scheme(&url, allow_http, what)?;
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        return invalid(format!("{what} must be an address without a path: {text}"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return invalid(format!("{what} must not hold a user name: {text}"));
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn check_scheme(url: &Url, allow_http: bool, what: &str) -> Result<(), ConfigError> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if allow_http => Ok(()),
        "http" => invalid(format!(
            "{what} is plain http. Use https, or set allow_http = true for testing on one machine"
        )),
        other => invalid(format!("{what} has the scheme {other}; https is needed")),
    }
}

/// An issuer is compared byte for byte with what the provider says about
/// itself, so it is kept as written apart from the checks.
pub fn checked_issuer(text: &str, allow_http: bool) -> Result<String, ConfigError> {
    let url = Url::parse(text)
        .map_err(|e| ConfigError::Invalid(format!("issuer is not a URL ({e}): {text}")))?;
    check_scheme(&url, allow_http, "issuer")?;
    if url.query().is_some() || url.fragment().is_some() {
        return invalid(format!("issuer must not have a query or fragment: {text}"));
    }
    Ok(text.to_owned())
}

pub fn check_provider_id(id: &str) -> Result<(), ConfigError> {
    let ok = (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-');
    if ok {
        Ok(())
    } else {
        invalid(format!(
            "provider id {id:?}: use 1 to 32 lower-case letters, digits or hyphens"
        ))
    }
}

pub fn checked_name(text: &str, what: &str) -> Result<String, ConfigError> {
    let text = text.trim();
    if text.is_empty() || text.len() > 200 || text.chars().any(char::is_control) {
        return invalid(format!("{what} must be 1 to 200 characters"));
    }
    Ok(text.to_owned())
}

pub fn checked_scopes(scopes: Option<Vec<String>>) -> Result<Vec<String>, ConfigError> {
    let scopes = scopes.unwrap_or_else(|| DEFAULT_SCOPES.iter().map(|s| (*s).to_owned()).collect());
    for scope in &scopes {
        let ok = !scope.is_empty()
            && scope.len() <= 64
            && scope
                .bytes()
                .all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\');
        if !ok {
            return invalid(format!("scope {scope:?} is not a valid scope name"));
        }
    }
    Ok(scopes.into_iter().filter(|s| s != "openid").collect())
}

/// What an app may be sent back to after sign-in (RFC 8252): an https
/// address, a loopback http address, or a scheme of the app's own that holds
/// a dot, as a reversed domain name does.
pub fn check_redirect_uri(uri: &str) -> Result<(), String> {
    let url = Url::parse(uri).map_err(|e| format!("redirect_uri {uri:?} is not a URL: {e}"))?;
    if url.fragment().is_some() {
        return Err(format!("redirect_uri {uri:?} must not have a fragment"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(format!("redirect_uri {uri:?} must not hold a user name"));
    }
    match url.scheme() {
        "https" => Ok(()),
        "http" => match url.host_str() {
            Some("127.0.0.1" | "[::1]") => Ok(()),
            _ => Err(format!(
                "redirect_uri {uri:?}: plain http is allowed for 127.0.0.1 and [::1] only"
            )),
        },
        scheme if scheme.contains('.') => Ok(()),
        scheme => Err(format!(
            "redirect_uri {uri:?}: the scheme {scheme:?} needs a dot, like a reversed domain name"
        )),
    }
}

/// Whether `presented` is the registered redirect address. It must be the
/// same string, except for a registered `http` address on 127.0.0.1 or
/// [::1] that names no port: an app on a computer or phone takes any free
/// port there (RFC 8252 section 7.3), and only the port may differ. The host
/// is the IP literal itself, never `localhost`, which a hosts file or a
/// resolver may point elsewhere. The presented address must also be in its
/// canonical form, so that no spelling the server and the app read
/// differently gets through.
pub fn redirect_matches(registered: &str, presented: &str) -> bool {
    if registered == presented {
        return true;
    }
    let (Ok(known), Ok(asked)) = (Url::parse(registered), Url::parse(presented)) else {
        return false;
    };
    let loopback = |host: Option<url::Host<&str>>| match host {
        Some(url::Host::Ipv4(ip)) => ip == std::net::Ipv4Addr::LOCALHOST,
        Some(url::Host::Ipv6(ip)) => ip == std::net::Ipv6Addr::LOCALHOST,
        _ => false,
    };
    known.scheme() == "http"
        && asked.scheme() == "http"
        && known.port().is_none()
        && loopback(known.host())
        && known.host() == asked.host()
        && asked.port().is_some_and(|port| port != 0)
        && known.path() == asked.path()
        && known.query().is_none()
        && asked.query().is_none()
        && asked.fragment().is_none()
        && asked.username().is_empty()
        && asked.password().is_none()
        && asked.as_str() == presented
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(toml: &str) -> RawConfig {
        toml::from_str(toml).unwrap()
    }

    fn no_env(_: &str) -> Option<String> {
        None
    }

    const BASE: &str = "public_url = \"https://family.example.org/\"\ndata_dir = \"/tmp/lf\"\n";

    #[test]
    fn the_smallest_configuration_is_accepted() {
        let config = Config::from_raw(raw(BASE), &no_env).unwrap();
        assert_eq!(config.public_url, "https://family.example.org");
        assert_eq!(config.listen.port(), 8787);
        assert_eq!(config.sessions, Sessions::default());
        assert!(config.client("lafamilia-android").is_some());
    }

    #[test]
    fn the_photo_quota_defaults_to_two_gigabytes_and_is_checked() {
        let config = Config::from_raw(raw(BASE), &no_env).unwrap();
        assert_eq!(config.blob_quota_bytes, 2048 * 1024 * 1024);
        let set = format!("{BASE}blob_quota_mb = 10\n");
        let config = Config::from_raw(raw(&set), &no_env).unwrap();
        assert_eq!(config.blob_quota_bytes, 10 * 1024 * 1024);
        let zero = format!("{BASE}blob_quota_mb = 0\n");
        assert!(Config::from_raw(raw(&zero), &no_env).is_err());
    }

    #[test]
    fn the_space_quota_defaults_to_256_megabytes_and_is_checked() {
        let config = Config::from_raw(raw(BASE), &no_env).unwrap();
        assert_eq!(config.space_quota_bytes, 256 * 1024 * 1024);
        let set = format!("{BASE}space_quota_mb = 10\n");
        let config = Config::from_raw(raw(&set), &no_env).unwrap();
        assert_eq!(config.space_quota_bytes, 10 * 1024 * 1024);
        let zero = format!("{BASE}space_quota_mb = 0\n");
        assert!(Config::from_raw(raw(&zero), &no_env).is_err());
    }

    #[test]
    fn push_hosts_are_plain_host_names_in_lowercase() {
        let config = Config::from_raw(raw(BASE), &no_env).unwrap();
        assert!(config.push_hosts.is_empty());
        let set = format!("{BASE}push_hosts = [\"Ntfy.Home.Example\", \"192.168.1.5\"]\n");
        let config = Config::from_raw(raw(&set), &no_env).unwrap();
        assert_eq!(config.push_hosts, ["ntfy.home.example", "192.168.1.5"]);
        for bad in [
            "https://ntfy.home",
            "ntfy.home:8443",
            "ntfy.home/up",
            "",
            ".home",
            "a b",
        ] {
            let set = format!("{BASE}push_hosts = [{bad:?}]\n");
            let error = Config::from_raw(raw(&set), &no_env).unwrap_err();
            assert!(error.to_string().contains("push_hosts"), "{bad}: {error}");
        }
    }

    #[test]
    fn trusted_proxies_default_to_this_machine_and_are_checked() {
        let config = Config::from_raw(raw(BASE), &no_env).unwrap();
        assert!(
            config
                .trusted_proxies
                .iter()
                .any(|n| n.contains("127.0.0.9".parse().unwrap()))
        );
        assert!(
            config
                .trusted_proxies
                .iter()
                .any(|n| n.contains("::1".parse().unwrap()))
        );
        assert!(
            !config
                .trusted_proxies
                .iter()
                .any(|n| n.contains("172.18.0.1".parse().unwrap()))
        );

        let set = format!("{BASE}trusted_proxies = [\"172.16.0.0/12\"]\n");
        let config = Config::from_raw(raw(&set), &no_env).unwrap();
        assert!(
            config
                .trusted_proxies
                .iter()
                .any(|n| n.contains("172.18.0.1".parse().unwrap()))
        );
        assert!(
            !config
                .trusted_proxies
                .iter()
                .any(|n| n.contains("127.0.0.1".parse().unwrap()))
        );

        let bad = format!("{BASE}trusted_proxies = [\"10.0.0.0/8\", \"proxy\"]\n");
        let error = Config::from_raw(raw(&bad), &no_env).unwrap_err();
        assert!(error.to_string().contains("trusted_proxies"), "{error}");
    }

    #[test]
    fn plain_http_is_refused_unless_allowed() {
        let text = "public_url = \"http://10.0.0.5:8787\"\ndata_dir = \"/tmp/lf\"\n";
        let error = Config::from_raw(raw(text), &no_env).unwrap_err();
        assert!(error.to_string().contains("plain http"), "{error}");
        let allowed = format!("{text}allow_http = true\n");
        assert!(Config::from_raw(raw(&allowed), &no_env).is_ok());
    }

    #[test]
    fn a_public_url_with_a_path_is_refused() {
        let text = "public_url = \"https://example.org/family\"\ndata_dir = \"/tmp/lf\"\n";
        assert!(Config::from_raw(raw(text), &no_env).is_err());
    }

    #[test]
    fn a_provider_takes_its_secret_from_the_environment() {
        let text = format!(
            "{BASE}[[oidc]]\nid = \"kc\"\nname = \"Keycloak\"\nissuer = \"https://id.example.org/realms/f\"\nclient_id = \"lafamilia\"\nclient_secret_env = \"KC_SECRET\"\n"
        );
        let env = |name: &str| (name == "KC_SECRET").then(|| "s3cret".to_owned());
        let config = Config::from_raw(raw(&text), &env).unwrap();
        assert_eq!(config.providers[0].client_secret.as_deref(), Some("s3cret"));
        assert_eq!(config.providers[0].scopes, ["profile", "email"]);
        assert!(!format!("{:?}", config.providers[0]).contains("s3cret"));

        let error = Config::from_raw(raw(&text), &no_env).unwrap_err();
        assert!(error.to_string().contains("KC_SECRET"), "{error}");
    }

    #[test]
    fn an_empty_secret_is_refused_and_names_its_setting() {
        let text = format!(
            "{BASE}[[oidc]]\nid = \"kc\"\nname = \"Keycloak\"\nissuer = \"https://id.example.org/realms/f\"\nclient_id = \"lafamilia\"\nclient_secret_env = \"KC_SECRET\"\n"
        );
        for empty in ["", "  \n"] {
            let env = |_: &str| Some(empty.to_owned());
            let error = Config::from_raw(raw(&text), &env).unwrap_err();
            assert!(error.to_string().contains("client_secret_env"), "{error}");
        }

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("secret");
        let text = text.replace(
            "client_secret_env = \"KC_SECRET\"",
            &format!("client_secret_file = {:?}", file.display().to_string()),
        );
        for empty in ["", " \n"] {
            std::fs::write(&file, empty).unwrap();
            let error = Config::from_raw(raw(&text), &no_env).unwrap_err();
            assert!(error.to_string().contains("client_secret_file"), "{error}");
        }
        std::fs::write(&file, "s3cret\n").unwrap();
        let config = Config::from_raw(raw(&text), &no_env).unwrap();
        assert_eq!(config.providers[0].client_secret.as_deref(), Some("s3cret"));
    }

    #[test]
    fn unknown_settings_are_refused() {
        assert!(
            toml::from_str::<RawConfig>("public_url = \"https://a.example\"\ntypo = 1\n").is_err()
        );
    }

    #[test]
    fn redirect_addresses_follow_the_rules_for_native_apps() {
        assert!(check_redirect_uri("io.generalpawz.lafamilia:/oauth").is_ok());
        assert!(check_redirect_uri("https://app.example.org/cb").is_ok());
        assert!(check_redirect_uri("http://127.0.0.1/cb").is_ok());
        assert!(check_redirect_uri("myapp:/oauth").is_err());
        assert!(check_redirect_uri("http://localhost/cb").is_err());
        assert!(check_redirect_uri("http://example.org/cb").is_err());
        assert!(check_redirect_uri("io.example.app:/oauth#x").is_err());
    }

    #[test]
    fn a_loopback_address_without_a_port_takes_any_port_and_nothing_else() {
        let client = Config::from_raw(raw(BASE), &no_env)
            .unwrap()
            .client("lafamilia-cli")
            .cloned()
            .unwrap();
        for good in [
            "http://127.0.0.1:50321/callback",
            "http://127.0.0.1:1/callback",
            "http://[::1]:8080/callback",
            "http://127.0.0.1/callback",
        ] {
            assert!(client.accepts_redirect(good), "{good}");
        }
        for bad in [
            // not the IP literal
            "http://localhost:8080/callback",
            "http://127.0.0.2:8080/callback",
            "http://127.1:8080/callback",
            "http://[::2]:8080/callback",
            // another host, scheme, path, query, userinfo or port
            "http://127.0.0.1.example.org:8080/callback",
            "http://evil.example@127.0.0.1:8080/callback",
            "http://127.0.0.1:8080@evil.example/callback",
            "https://127.0.0.1:8080/callback",
            "http://127.0.0.1:8080/callback/",
            "http://127.0.0.1:8080/callback/../callback",
            "http://127.0.0.1:8080/other",
            "http://127.0.0.1:8080/callbackx",
            "http://127.0.0.1:8080/callback?next=1",
            "http://127.0.0.1:8080/callback#x",
            "http://127.0.0.1:0/callback",
            "http://127.0.0.1:99999/callback",
            "http://127.0.0.1:08080/callback",
            "http://127.0.0.1:8080/Callback",
            "HTTP://127.0.0.1:8080/callback",
            "http://127.0.0.1:8080\\@evil.example/callback",
            " http://127.0.0.1:8080/callback",
            "",
        ] {
            assert!(!client.accepts_redirect(bad), "{bad}");
        }
        // A port that is registered is the only one.
        assert!(redirect_matches(
            "http://127.0.0.1:9000/cb",
            "http://127.0.0.1:9000/cb"
        ));
        assert!(!redirect_matches(
            "http://127.0.0.1:9000/cb",
            "http://127.0.0.1:9001/cb"
        ));
        // Other schemes and hosts match exactly, as before.
        assert!(!redirect_matches(
            "https://app.example.org/cb",
            "https://app.example.org:444/cb"
        ));
        assert!(!redirect_matches(
            "http://localhost/cb",
            "http://localhost:8080/cb"
        ));
    }

    #[test]
    fn provider_ids_are_short_and_plain() {
        assert!(check_provider_id("keycloak-2").is_ok());
        assert!(check_provider_id("").is_err());
        assert!(check_provider_id("Key").is_err());
        assert!(check_provider_id("a/b").is_err());
        assert!(check_provider_id("-a").is_err());
    }
}
