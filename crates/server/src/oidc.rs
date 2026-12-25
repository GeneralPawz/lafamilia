//! The server as an OpenID Connect relying party: it sends a browser to a
//! provider and checks what comes back. It never is a provider itself.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, LanguageTag, Nonce,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse, reqwest,
};

use lafamilia_i18n::Lang;

use crate::config::ProviderConfig;

/// How long a provider's discovery document is trusted before it is read
/// again. Signing keys rotate; a sign-in that fails on a new key works again
/// after at most this long.
const METADATA_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, thiserror::Error)]
pub enum OidcError {
    /// The provider cannot be reached or does not describe itself properly.
    #[error("the identity provider cannot be used: {0}")]
    Unavailable(String),
    /// The provider answered, and the answer does not prove who signed in.
    #[error("the sign-in was refused: {0}")]
    Rejected(String),
}

/// Who signed in, as the provider's signed token says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub issuer: String,
    pub subject: String,
    pub name: String,
    pub email: Option<String>,
}

/// What must be remembered while the browser is at the provider.
#[derive(Debug)]
pub struct Begun {
    pub url: String,
    pub state: String,
    pub nonce: String,
    pub pkce_verifier: String,
}

pub struct Oidc {
    http: reqwest::Client,
    metadata: Mutex<HashMap<String, (Instant, CoreProviderMetadata)>>,
}

impl Oidc {
    /// `extra_ca` is a PEM file of authorities to trust besides the usual
    /// ones, for a provider behind a private certificate authority.
    pub fn new(extra_ca: Option<&[u8]>) -> Result<Self, OidcError> {
        let mut builder = reqwest::Client::builder()
            // A provider that redirects its discovery or token endpoint
            // elsewhere is not followed: that is how a server is made to
            // fetch addresses it should not.
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(15))
            .user_agent(concat!("lafamilia-server/", env!("CARGO_PKG_VERSION")));
        if let Some(pem) = extra_ca {
            let certs = reqwest::Certificate::from_pem_bundle(pem)
                .map_err(|e| OidcError::Unavailable(format!("extra_ca_file: {e}")))?;
            for cert in certs {
                builder = builder.add_root_certificate(cert);
            }
        }
        let http = builder
            .build()
            .map_err(|e| OidcError::Unavailable(format!("cannot set up the HTTP client: {e}")))?;
        Ok(Self {
            http,
            metadata: Mutex::new(HashMap::new()),
        })
    }

    /// The provider's discovery document, read again when it is old.
    pub async fn discover(&self, issuer: &str) -> Result<CoreProviderMetadata, OidcError> {
        if let Some((read_at, metadata)) = self.cached(issuer)
            && read_at.elapsed() < METADATA_TTL
        {
            return Ok(metadata);
        }
        let issuer_url = IssuerUrl::new(issuer.to_owned())
            .map_err(|e| OidcError::Unavailable(format!("issuer {issuer}: {e}")))?;
        let metadata = CoreProviderMetadata::discover_async(issuer_url, &self.http)
            .await
            .map_err(|e| OidcError::Unavailable(format!("discovery at {issuer}: {}", chain(&e))))?;
        self.metadata
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(issuer.to_owned(), (Instant::now(), metadata.clone()));
        Ok(metadata)
    }

    fn cached(&self, issuer: &str) -> Option<(Instant, CoreProviderMetadata)> {
        self.metadata
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(issuer)
            .cloned()
    }

    /// Forgets what was read about a provider, so the next sign-in reads its
    /// keys again.
    fn forget(&self, issuer: &str) {
        self.metadata
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(issuer);
    }

    /// The address to send the browser to, and what to keep until it is back.
    pub async fn begin(
        &self,
        provider: &ProviderConfig,
        redirect_uri: &str,
        lang: Option<Lang>,
    ) -> Result<Begun, OidcError> {
        let metadata = self.discover(&provider.issuer).await?;
        let client = client_for(provider, metadata, redirect_uri)?;
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let mut request = client.authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        );
        for scope in &provider.scopes {
            request = request.add_scope(Scope::new(scope.clone()));
        }
        if let Some(lang) = lang {
            // A provider that knows the language uses it; others ignore it.
            request = request.add_ui_locale(LanguageTag::new(lang.code().to_owned()));
        }
        let (url, state, nonce) = request.set_pkce_challenge(challenge).url();
        Ok(Begun {
            url: url.into(),
            state: state.secret().clone(),
            nonce: nonce.secret().clone(),
            pkce_verifier: verifier.secret().clone(),
        })
    }

    /// Trades the provider's code for its signed token and reads who it is
    /// about. Signature, issuer, audience, expiry and nonce are all checked.
    pub async fn finish(
        &self,
        provider: &ProviderConfig,
        redirect_uri: &str,
        code: String,
        nonce: String,
        pkce_verifier: String,
    ) -> Result<Identity, OidcError> {
        let metadata = self.discover(&provider.issuer).await?;
        let client = client_for(provider, metadata, redirect_uri)?;
        let response = client
            .exchange_code(AuthorizationCode::new(code))
            .map_err(|e| {
                OidcError::Unavailable(format!("the provider names no token endpoint: {e}"))
            })?
            .set_pkce_verifier(PkceCodeVerifier::new(pkce_verifier))
            .request_async(&self.http)
            .await
            .map_err(|e| {
                OidcError::Rejected(format!(
                    "the provider did not accept the code: {}",
                    chain(&e)
                ))
            })?;
        let token = response
            .id_token()
            .ok_or_else(|| OidcError::Rejected("the provider sent no ID token".to_owned()))?;
        let nonce = Nonce::new(nonce);
        let fresh;
        let claims = match token.claims(&client.id_token_verifier(), &nonce) {
            Ok(claims) => claims,
            Err(_) => {
                // The provider may have changed its signing keys since the
                // discovery document was read: read it again and check the
                // same token once more, so that nobody's sign-in fails for
                // a rotation.
                self.forget(&provider.issuer);
                let metadata = self.discover(&provider.issuer).await?;
                fresh = client_for(provider, metadata, redirect_uri)?;
                token
                    .claims(&fresh.id_token_verifier(), &nonce)
                    .map_err(|e| OidcError::Rejected(format!("the ID token does not hold: {e}")))?
            }
        };
        let email = claims.email().map(|e| e.as_str().to_owned());
        let name = display_name(&NameClaims {
            name: claims.name().and_then(|v| v.get(None)).map(|v| v.as_str()),
            given: claims
                .given_name()
                .and_then(|v| v.get(None))
                .map(|v| v.as_str()),
            family: claims
                .family_name()
                .and_then(|v| v.get(None))
                .map(|v| v.as_str()),
            preferred_username: claims.preferred_username().map(|v| v.as_str()),
            nickname: claims
                .nickname()
                .and_then(|v| v.get(None))
                .map(|v| v.as_str()),
            email: email.as_deref(),
        });
        Ok(Identity {
            issuer: claims.issuer().as_str().to_owned(),
            subject: claims.subject().as_str().to_owned(),
            name,
            email,
        })
    }
}

/// What a person is called when the provider gives no usable name. The same
/// word in English and German.
const NAMELESS: &str = "Person";

/// The longest name kept, in characters.
const NAME_LIMIT: usize = 100;

/// The claims a person's name can come from.
#[derive(Default)]
struct NameClaims<'a> {
    name: Option<&'a str>,
    given: Option<&'a str>,
    family: Option<&'a str>,
    preferred_username: Option<&'a str>,
    nickname: Option<&'a str>,
    email: Option<&'a str>,
}

/// The name shown for a person: the first of the full name, the given and
/// family name, the username, the nickname and the part of the email before
/// the `@` that holds something. It is only for display; a person is their
/// issuer and subject.
fn display_name(claims: &NameClaims<'_>) -> String {
    let both = match (claims.given, claims.family) {
        (Some(given), Some(family)) => format!("{} {}", given.trim(), family.trim()),
        (Some(one), None) | (None, Some(one)) => one.to_owned(),
        (None, None) => String::new(),
    };
    let local = claims
        .email
        .and_then(|email| email.split_once('@'))
        .map(|(local, _)| local);
    [
        claims.name,
        Some(both.as_str()),
        claims.preferred_username,
        claims.nickname,
        local,
    ]
    .into_iter()
    .flatten()
    .map(|candidate| {
        // Control characters would only confuse a list; the rest is kept.
        let clean: String = candidate.chars().filter(|c| !c.is_control()).collect();
        clean.trim().chars().take(NAME_LIMIT).collect::<String>()
    })
    .map(|candidate| candidate.trim().to_owned())
    .find(|candidate| !candidate.is_empty())
    .unwrap_or_else(|| NAMELESS.to_owned())
}

type DiscoveredClient = CoreClient<
    openidconnect::EndpointSet,
    openidconnect::EndpointNotSet,
    openidconnect::EndpointNotSet,
    openidconnect::EndpointNotSet,
    openidconnect::EndpointMaybeSet,
    openidconnect::EndpointMaybeSet,
>;

fn client_for(
    provider: &ProviderConfig,
    metadata: CoreProviderMetadata,
    redirect_uri: &str,
) -> Result<DiscoveredClient, OidcError> {
    let redirect = RedirectUrl::new(redirect_uri.to_owned())
        .map_err(|e| OidcError::Unavailable(format!("redirect address {redirect_uri}: {e}")))?;
    Ok(CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(provider.client_id.clone()),
        provider.client_secret.clone().map(ClientSecret::new),
    )
    .set_redirect_uri(redirect))
}

/// An error with its causes, in one line for the log.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_is_named_by_the_best_claim_there_is() {
        let claims = NameClaims {
            name: Some("  Ada Lovelace "),
            given: Some("A."),
            family: Some("L."),
            preferred_username: Some("ada"),
            nickname: Some("countess"),
            email: Some("ada@example.org"),
        };
        assert_eq!(display_name(&claims), "Ada Lovelace");

        let claims = NameClaims {
            name: Some(" "),
            ..claims
        };
        assert_eq!(display_name(&claims), "A. L.");
        let claims = NameClaims {
            given: None,
            family: Some("Lovelace"),
            ..claims
        };
        assert_eq!(display_name(&claims), "Lovelace");
        let claims = NameClaims {
            family: None,
            ..claims
        };
        assert_eq!(display_name(&claims), "ada");
        let claims = NameClaims {
            preferred_username: None,
            ..claims
        };
        assert_eq!(display_name(&claims), "countess");
        let claims = NameClaims {
            nickname: Some(""),
            ..claims
        };
        assert_eq!(display_name(&claims), "ada");
        let claims = NameClaims {
            email: Some("@example.org"),
            ..claims
        };
        assert_eq!(display_name(&claims), NAMELESS);
        assert_eq!(display_name(&NameClaims::default()), NAMELESS);
    }

    #[test]
    fn a_long_name_is_cut_and_control_characters_are_dropped() {
        let long = "x".repeat(500);
        let claims = NameClaims {
            name: Some(&long),
            ..NameClaims::default()
        };
        assert_eq!(display_name(&claims).chars().count(), NAME_LIMIT);
        let claims = NameClaims {
            name: Some("Ada\n\u{7}Lovelace"),
            ..NameClaims::default()
        };
        assert_eq!(display_name(&claims), "AdaLovelace");
    }
}
