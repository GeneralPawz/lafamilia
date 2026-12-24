//! The sealed formats of the health vaults (docs/health-vaults.md, sections
//! 1 to 3): entries, previous-key boxes, grants, the identity box under the
//! recovery key, and the one-time link between two phones.
//!
//! Pure bytes in and out: no JSON, no clock, no network. Randomness comes
//! from the system (`getrandom`); when it fails, the call returns
//! [`CryptoError::Random`] before any key material is made. The secret
//! types ([`Identity`], [`VaultKey`], [`RecoveryKey`]) print no secret in
//! `Debug` and wipe their memory on drop.
//!
//! Every function that reads untrusted bytes returns an error on bad input;
//! none of them panics.

#![forbid(unsafe_code)]

mod context;
mod entry;
mod grant;
mod keys;
mod link;
mod recovery;
mod roster;
#[cfg(test)]
mod vectors;

pub use entry::{EntryPlace, entry_epoch, looks_like_entry, open_entry, seal_entry};
pub use grant::{GrantPlace, open_grant, open_previous, seal_grant, seal_previous};
pub use keys::{Identity, PublicKey, VaultKey};
pub use link::{LinkOffer, LinkTarget, read_verify_text, verify_text};
pub use recovery::{RecoveryKey, open_identity, seal_identity};
pub use roster::{Chain, Roster, RosterMember, key_check, read_chain, roster_digest};
pub use zeroize::Zeroizing;

/// Why a seal, an open or a parse failed. Deliberately coarse: an attacker
/// learns nothing from the difference between two authentication failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    #[error("the system has no source of randomness")]
    Random,
    /// The bytes or the text are not in the shape the format demands.
    #[error("the sealed data is malformed")]
    Format,
    #[error("the sealed data has a version this build does not know")]
    Version,
    #[error("the plaintext is larger than the biggest padding class")]
    TooLarge,
    /// Every authentication failure: a wrong key, a wrong place, a changed
    /// bit.
    #[error("the sealed data does not open")]
    Open,
    #[error("the recovery key is not valid")]
    RecoveryKey,
}
