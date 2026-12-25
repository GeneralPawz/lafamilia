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
    /// `POST /v1/vaults/{id}/epochs`
    pub const EPOCHS_SUFFIX: &str = "/epochs";
    /// `POST /v1/households/{id}/members`
    pub const MEMBERS_SUFFIX: &str = "/members";
}

/// How long a link between two phones waits to be picked up.
pub const KEY_LINK_SECONDS: u64 = 600;
/// The most links one person may have waiting.
pub const MAX_KEY_LINKS_PER_PERSON: usize = 5;
/// The most vaults one person may have: a stranded set beside a new one, and
/// room for one more area.
pub const MAX_VAULTS_PER_PERSON: usize = 12;
/// The most epochs, so rosters, one vault may have.
pub const MAX_VAULT_EPOCHS: usize = 500;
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
    /// The signed rosters from epoch 1 on, without a gap. They say who looks
    /// after the vault and who reads it; the server decides none of it.
    pub epochs: Vec<VaultEpoch>,
    /// The asking person's own grant, sealed for the newest epoch.
    pub grant: Option<String>,
}

/// One epoch of a vault: its roster as it was signed, and what leads back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultEpoch {
    /// The roster's JSON text, passed on as it was signed.
    pub roster: String,
    /// The signature of the roster, base64url.
    pub signature: String,
    /// The box that leads from this epoch's key to the one before; none at
    /// epoch 1.
    pub previous: Option<String>,
}

/// `POST /v1/vaults`: a batch of vaults of one person, made together. The
/// server answers 201 without a body.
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
    /// The rosters from epoch 1 on, signed. A new vault has one, signed by
    /// the person making it; a vault made again after the server lost it
    /// has the whole chain its keeper still holds.
    pub epochs: Vec<VaultEpoch>,
    /// One for each member the last roster says was given the key.
    pub grants: Vec<NewGrant>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewGrant {
    pub person_id: String,
    pub sealed: String,
}

/// `POST /v1/vaults/{id}/epochs`: one or more rosters more. The server
/// answers 204 without a body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdvanceVault {
    /// The number of the first of `epochs`: the current one plus one.
    pub epoch: u32,
    pub epochs: Vec<VaultEpoch>,
    /// The grants of the last epoch, one for each member given its key.
    pub grants: Vec<NewGrant>,
}

/// `POST /v1/households/{id}/members`: somebody without a phone of their
/// own, such as a small child, whom the household's grown-ups manage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewManagedMember {
    pub name: String,
}
