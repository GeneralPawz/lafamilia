//! Wishlists that others may look at, and who gives what.
//!
//! The lists themselves are records of a space, synced like all others.
//! What is kept apart is who has promised which gift: it lives on the server
//! only, so that nothing a phone of the list's owner holds, or syncs, can
//! give the surprise away (see `docs/adr/0006-wish-reservations.md`).

use serde::{Deserialize, Serialize};

/// Where the wishlists are. Everything under [`SPACES`] is for a signed-in
/// person; [`PAGE`] is the public page that a share link opens.
pub mod wish_paths {
    /// `/v1/spaces/{space}/wishlists/{list}/shares` and `…/reservations`.
    pub const SPACES: &str = "/v1/spaces";
    pub const WISHLISTS: &str = "/wishlists";
    /// `GET` lists, `POST` makes a share; `DELETE …/shares/{id}` ends one.
    pub const SHARES: &str = "/shares";
    /// `GET` lists, `POST` (a [`Reserve`](super::Reserve)) books or frees.
    pub const RESERVATIONS: &str = "/reservations";
    /// `GET /w/{token}`; `POST /w/{token}/reserve` and `…/undo` are its forms.
    pub const PAGE: &str = "/w";
    pub const RESERVE: &str = "/reserve";
    pub const UNDO: &str = "/undo";
}

/// The most shares one wishlist may have.
pub const MAX_SHARES_PER_LIST: usize = 10;

/// The most characters of a giver's name.
pub const MAX_GIVER_CHARS: usize = 60;

/// A share of a wishlist. The link is in the answer to its creation and
/// never again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WishShare {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Milliseconds since 1970.
    pub created_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read_ms: Option<i64>,
}

/// `GET /v1/spaces/{space}/wishlists/{list}/shares`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WishShares {
    pub shares: Vec<WishShare>,
}

/// Somebody who has promised a wish.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    /// The wish: an entry of the list.
    pub entry: String,
    pub name: String,
}

/// `GET /v1/spaces/{space}/wishlists/{list}/reservations`; refused for the
/// list's owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservations {
    pub reservations: Vec<Reservation>,
}

/// `POST /v1/spaces/{space}/wishlists/{list}/reservations`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reserve {
    pub entry: String,
    /// `true` promises the wish, `false` takes the promise back.
    pub on: bool,
}
