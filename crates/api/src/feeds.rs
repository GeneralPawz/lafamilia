//! Secret calendar feeds: a space's calendar as an `.ics` file that a
//! calendar app reads through a link nobody else knows.

use serde::{Deserialize, Serialize};

/// Where the feeds are. The first two are under a signed-in person; the
/// last is the link itself, read without signing in.
pub mod feed_paths {
    /// `GET` lists, `POST` makes: `/v1/spaces/{space}/feeds`.
    pub const SPACES: &str = "/v1/spaces";
    pub const FEEDS_SUFFIX: &str = "/feeds";
    /// `GET /v1/feeds/{token}.ics`
    pub const FEEDS: &str = "/v1/feeds";
    pub const FILE_SUFFIX: &str = ".ics";
}

/// The most feeds one person may have in one space.
pub const MAX_FEEDS_PER_PERSON: usize = 20;

/// `POST /v1/spaces/{space}/feeds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFeed {
    /// What the calendar app shows as the calendar's name.
    pub name: String,
    /// Only what concerns this member (and everybody's birthdays).
    #[serde(default)]
    pub person: Option<String>,
    /// Tasks too.
    #[serde(default)]
    pub tasks: bool,
}

/// A feed. The link is in the answer to its creation and never again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    pub tasks: bool,
    /// Milliseconds since 1970.
    pub created_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_read_ms: Option<i64>,
}

/// `GET /v1/spaces/{space}/feeds`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feeds {
    pub feeds: Vec<Feed>,
}
