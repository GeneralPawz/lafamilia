//! Keys and vaults of the health records (docs/health-vaults.md, section 4).
//!
//! The server stores and hands on what is sealed on the phones: public keys,
//! boxes and grants as base64url text. It reads none of it. A record of a
//! vault travels as an ordinary [`lafamilia_sync::Op`] through
//! `POST /v1/sync`, with the vault's id as the space.

use serde::{Deserialize, Serialize};

/// Where the health API is. All of it is under a signed-in person.
pub mod health_paths {
    /// `GET`, `POST /v1/keys`
    pub const KEYS: &str = "/v1/keys";
    /// `POST /v1/keys/links`, `GET`, `DELETE /v1/keys/links/{id}`
    pub const LINKS: &str = "/v1/keys/links";
    /// `GET`, `POST /v1/vaults`, `DELETE /v1/vaults/{id}`
    pub const VAULTS: &str = "/v1/vaults";
    /// `POST /v1/vaults/{id}/grants`
    pub const GRANTS_SUFFIX: &str = "/grants";
    /// `POST /v1/vaults/{id}/rotate`
    pub const ROTATE_SUFFIX: &str = "/rotate";
    /// `POST /v1/households/{id}/members`
    pub const MEMBERS_SUFFIX: &str = "/members";
}

/// How long a link between two phones waits to be picked up.
pub const KEY_LINK_SECONDS: u64 = 600;
/// The most links one person may have waiting.
pub const MAX_KEY_LINKS_PER_PERSON: usize = 5;
/// The most vaults one person may have.
pub const MAX_VAULTS_PER_PERSON: usize = 8;
/// How much one vault may hold, as the text of its operations.
pub const MAX_VAULT_BYTES: u64 = 64 * 1024 * 1024;

/// `GET /v1/keys`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keys {
    pub mine: Option<MyKeys>,
    /// The public keys of the other people who share a household with the
    /// asking person and have made one.
    pub members: Vec<MemberKey>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MyKeys {
    /// Base64url without padding.
    pub public_key: String,
    /// The identity box, sealed under the recovery key.
    pub recovery_box: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberKey {
    pub person_id: String,
    pub public_key: String,
}

/// `POST /v1/keys`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetKeys {
    pub public_key: String,
    pub recovery_box: String,
    /// The public key being given up. Only with it may another key replace
    /// the current one, which starts over: the person's grants and own
    /// vaults are deleted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaces: Option<String>,
}

/// `POST /v1/keys/links` and `GET /v1/keys/links/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyLink {
    /// Lowercase hex of the SHA-256 that names the one-time key.
    pub id: String,
    pub sealed: String,
}

/// `GET /v1/vaults`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vaults {
    pub vaults: Vec<Vault>,
}

/// A vault as one person sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vault {
    /// 32 lowercase hex characters, made by the phone that created it. It is
    /// also the space its records are synced in.
    pub id: String,
    /// Whose health it is.
    pub person_id: String,
    pub epoch: u32,
    /// The boxes that lead from each key to the one before it.
    pub previous: Vec<PreviousKey>,
    /// The asking person's own grant, if they have one.
    pub grant: Option<VaultGrant>,
    /// Who holds a grant. Only managers are told.
    pub holders: Vec<Holder>,
    pub may_write: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviousKey {
    pub epoch: u32,
    pub sealed: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultGrant {
    pub sender_id: String,
    pub recipient_key: String,
    pub sealed: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    pub person_id: String,
    pub recipient_key: String,
}

/// `POST /v1/vaults`: a batch of vaults of one person, made together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewVaults {
    pub person_id: String,
    /// How many vaults the person has now. Anything else is a 409, so that
    /// two phones cannot both set up.
    pub known: u32,
    pub vaults: Vec<NewVault>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewVault {
    pub id: String,
    pub grants: Vec<NewGrant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewGrant {
    pub person_id: String,
    /// The recipient's public key the grant was sealed to.
    pub recipient_key: String,
    pub sealed: String,
}

/// `POST /v1/vaults/{id}/grants`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddGrant {
    /// The epoch the grant is for; it must be the current one.
    pub epoch: u32,
    pub grant: NewGrant,
}

/// `POST /v1/vaults/{id}/rotate`: a new key replaces every grant at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateVault {
    /// The new epoch: the current one plus one.
    pub epoch: u32,
    /// The box that leads from the new key to the one before.
    pub previous: String,
    /// All grants of the new epoch, the caller's among them.
    pub grants: Vec<NewGrant>,
}

/// `POST /v1/households/{id}/members`: somebody without a phone of their
/// own, such as a small child, whom the household's grown-ups manage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewManagedMember {
    pub name: String,
}
