//! Wire types of the La Familia HTTP API.
//!
//! The server answers with these and the client core reads them, so a change
//! here is a change of the protocol. Fields are only ever added; a client
//! ignores fields it does not know.

use serde::{Deserialize, Serialize};

/// Version of the HTTP API. A client refuses a server whose version it does
/// not know rather than guess.
pub const API_VERSION: u32 = 1;

/// What the id of every emergency card starts with (docs/adr/0012). The
/// server keeps no history of such a record.
pub const EMERGENCY_CARD: &str = "emergency-";

/// What a card may say: the server takes no other field for one.
pub const EMERGENCY_FIELDS: &[&str] = &[
    "kind",
    "blood",
    "allergies",
    "conditions",
    "medication",
    "phones",
    "doctor",
    "note",
];

/// The id of a person's emergency card in the household's space. It is the
/// same on every phone, so that two of them cannot make two cards.
pub fn emergency_card_id(person: &str) -> String {
    format!("{EMERGENCY_CARD}{person}")
}

/// Where things are. Paths are relative to the server's public URL.
pub mod paths {
    pub const HEALTHZ: &str = "/healthz";
    pub const READYZ: &str = "/readyz";
    pub const AUTH_SERVER_METADATA: &str = "/.well-known/oauth-authorization-server";
    pub const META: &str = "/v1/meta";
    pub const PROVIDERS: &str = "/v1/auth/providers";
    pub const AUTHORIZE: &str = "/v1/auth/app/authorize";
    /// Where the page that asks "sign in on this phone?" posts its answer.
    pub const CONSENT: &str = "/v1/auth/app/consent";
    pub const TOKEN: &str = "/v1/auth/app/token";
    pub const REVOKE: &str = "/v1/auth/app/revoke";
    pub const CALLBACK_PREFIX: &str = "/v1/auth/callback/";
    pub const ME: &str = "/v1/me";
}

mod blobs;
pub use blobs::{
    BLOB_GRACE_SECONDS, DEFAULT_BLOB_QUOTA_MB, MAX_BLOB_BYTES, SNIFF_BYTES, blob_paths, hex_lower,
    is_blob_hash, sniff_image,
};

mod feeds;
pub use feeds::{Feed, Feeds, MAX_FEEDS_PER_PERSON, NewFeed, feed_paths};

mod health;
pub use health::{
    AdvanceVault, KEY_LINK_SECONDS, KeyLink, Keys, MAX_KEY_LINKS_PER_PERSON, MAX_VAULT_BYTES,
    MAX_VAULT_EPOCHS, MAX_VAULTS_PER_PERSON, MemberKey, MyKeys, NewGrant, NewManagedMember,
    NewVault, NewVaults, SetKeys, Vault, VaultEpoch, Vaults, health_paths,
};

mod push;
pub use push::{MAX_PUSH_ENDPOINT_CHARS, PushKey, PushTarget, push_paths};

mod wishes;
pub use wishes::{
    MAX_GIVER_CHARS, MAX_SHARES_PER_LIST, Reservation, Reservations, Reserve, WishShare,
    WishShares, wish_paths,
};

/// Prefixes that tell the kinds of token apart at a glance and in logs. The
/// part after the prefix is 32 random bytes, base64url without padding.
pub mod tokens {
    /// An invitation into a household.
    pub const INVITATION: &str = "lfi_";
    pub const ACCESS: &str = "lfa_";
    pub const REFRESH: &str = "lfr_";
    /// A secret link to a calendar file.
    pub const FEED: &str = "lff_";
    /// A secret link to a wishlist's page.
    pub const WISH: &str = "lfw_";
    pub const CODE: &str = "lfc_";
}

/// `GET /v1/meta`: what a client learns before anybody signs in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerMeta {
    /// The name the administrator gave this server, for the sign-in screen.
    pub name: String,
    /// The server's own version, for bug reports.
    pub version: String,
    pub api: u32,
}

/// `GET /.well-known/oauth-authorization-server` (RFC 8414), the part an app
/// needs to sign in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthServerMetadata {
    /// The server's public URL without a trailing slash. A client requires
    /// it to equal the URL it was given.
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub revocation_endpoint: String,
    pub response_types_supported: Vec<String>,
    pub grant_types_supported: Vec<String>,
    pub code_challenge_methods_supported: Vec<String>,
    pub token_endpoint_auth_methods_supported: Vec<String>,
    pub authorization_response_iss_parameter_supported: bool,
}

/// An identity provider people can sign in with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provider {
    /// Short name used in URLs, such as `keycloak`.
    pub id: String,
    /// What the sign-in button says.
    pub name: String,
}

/// `GET /v1/auth/providers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Providers {
    pub providers: Vec<Provider>,
}

/// The answer of the token endpoint (RFC 6749 section 5.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenResponse {
    pub access_token: String,
    /// Always `Bearer`.
    pub token_type: String,
    /// Seconds until the access token ends.
    pub expires_in: u64,
    /// Replaces the refresh token that was presented. Store it before using
    /// the access token.
    pub refresh_token: String,
}

/// An error of the token and revocation endpoints (RFC 6749 section 5.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthError {
    pub error: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_description: Option<String>,
}

/// An error of every other route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// A stable word for programs, such as `unauthenticated`.
    pub code: String,
    /// A sentence for people. Never holds a secret.
    pub reason: String,
}

/// `GET /v1/me`: the person a token belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    /// The server's id of the person. Stable across sign-ins and providers.
    pub person_id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Whether the person administers this server.
    pub instance_admin: bool,
}

/// Paths of the family API, all under a signed-in person.
pub mod family_paths {
    pub const HOUSEHOLDS: &str = "/v1/households";
    /// `POST /v1/households/{id}/invitations`
    pub const INVITATIONS_SUFFIX: &str = "/invitations";
    /// `POST` changes a member's role, `DELETE` removes (or lets leave) one:
    /// `/v1/households/{id}/members/{person}`.
    pub const MEMBERS_SUFFIX: &str = "/members";
    pub const ACCEPT_INVITATION: &str = "/v1/invitations/accept";
    pub const SYNC: &str = "/v1/sync";
    /// `GET /v1/live`: a Server-Sent Events stream that says when to sync.
    pub const LIVE: &str = "/v1/live";
}

/// The events of `GET /v1/live`. A client may treat every event but `hello`
/// as "sync now"; the data only says where to look.
pub mod live_events {
    /// The stream is open.
    pub const HELLO: &str = "hello";
    /// New operations arrived in a space; the data is [`super::SpaceChanged`].
    pub const CHANGED: &str = "changed";
    /// Somebody joined a household of the listener, or the listener did;
    /// the data is [`super::HouseholdChanged`].
    pub const HOUSEHOLD: &str = "household";
    /// Events were missed; read everything.
    pub const RESYNC: &str = "resync";
}

/// The data of a `changed` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpaceChanged {
    pub space: String,
}

/// The data of a `household` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HouseholdChanged {
    pub household: String,
}

/// What a member of a household may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    Adult,
    Teen,
    Child,
    /// Reads what the household shares and changes nothing.
    Guest,
}

impl Role {
    pub const ALL: [Role; 5] = [
        Role::Admin,
        Role::Adult,
        Role::Teen,
        Role::Child,
        Role::Guest,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::Adult => "adult",
            Role::Teen => "teen",
            Role::Child => "child",
            Role::Guest => "guest",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|role| role.as_str() == text)
    }
}

/// Who a space is shared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpaceKind {
    /// Everyone in the household.
    Household,
    /// One member alone.
    Personal,
}

impl SpaceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SpaceKind::Household => "household",
            SpaceKind::Personal => "personal",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        [SpaceKind::Household, SpaceKind::Personal]
            .into_iter()
            .find(|kind| kind.as_str() == text)
    }
}

/// A place records live in. Who belongs to it receives them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub id: String,
    pub kind: SpaceKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Member {
    pub person_id: String,
    pub name: String,
    pub role: Role,
    /// Somebody without a sign-in of their own, whom the household's
    /// grown-ups manage.
    #[serde(default)]
    pub managed: bool,
}

/// A household as one of its members sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Household {
    pub id: String,
    pub name: String,
    /// The asking person's own role.
    pub role: Role,
    pub members: Vec<Member>,
    /// The spaces the asking person belongs to.
    pub spaces: Vec<Space>,
}

/// `GET /v1/households`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Households {
    pub households: Vec<Household>,
}

/// `POST /v1/households`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewHousehold {
    pub name: String,
}

/// `POST /v1/households/{id}/invitations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewInvitation {
    pub role: Role,
}

/// A code that lets one person join a household, once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Invitation {
    pub code: String,
    /// Seconds until the code stops working.
    pub expires_in: u64,
}

/// `POST /v1/households/{id}`: a household's admin renames it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameHousehold {
    pub name: String,
}

/// `POST /v1/households/{id}/members/{person}`: a household's admin gives a
/// member another role.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRole {
    pub role: Role,
}

/// An invitation that has not been used or expired. The code is shown once,
/// when the invitation is made, and is not part of this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenInvitation {
    /// Names the invitation for `DELETE /v1/households/{id}/invitations/{id}`.
    pub id: String,
    /// The role the person who accepts gets.
    pub role: Role,
    /// Milliseconds since 1970.
    pub created_ms: i64,
    /// Milliseconds since 1970.
    pub expires_ms: i64,
    /// Who made it.
    pub created_by: String,
    pub created_by_name: String,
}

/// `GET /v1/households/{id}/invitations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenInvitations {
    pub invitations: Vec<OpenInvitation>,
}

/// `POST /v1/invitations/accept`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AcceptInvitation {
    pub code: String,
}

/// `POST /v1/sync`: what a device has done since it last asked, and how far
/// it has read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncRequest {
    pub space: String,
    /// The `cursor` of the last answer, or 0.
    pub cursor: u64,
    pub ops: Vec<lafamilia_sync::Op>,
}

/// What happened in the space after the request's cursor, the device's own
/// operations among it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncResponse {
    pub changes: Vec<lafamilia_sync::Op>,
    pub cursor: u64,
    /// There is more; ask again with the new cursor.
    pub more: bool,
    /// The server's time, in milliseconds since 1970. A device whose clock
    /// is wrong stamps its edits by this one. 0: an older server, which
    /// does not say.
    #[serde(default)]
    pub now_ms: u64,
    /// Names the server's data: it changes when the server is restored from
    /// a backup, which may have lost what the device had sent and may use
    /// sequence numbers again. Empty: an older server, which does not say.
    #[serde(default)]
    pub generation: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_ignores_fields_it_does_not_know() {
        let me: Me = serde_json::from_str(
            r#"{"person_id":"p1","name":"Ada","instance_admin":false,"later":"field"}"#,
        )
        .unwrap();
        assert_eq!(me.name, "Ada");
        assert_eq!(me.email, None);
    }

    #[test]
    fn an_absent_optional_field_is_left_out() {
        let error = OAuthError {
            error: "invalid_grant".into(),
            error_description: None,
        };
        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            r#"{"error":"invalid_grant"}"#
        );
    }
}
