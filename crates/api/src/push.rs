//! Waking phones whose app is closed (ADR 0010). A phone with a UnifiedPush
//! distributor tells the server where to send a Web Push (RFC 8030) to; the
//! server sends one, with nothing in it, when something changed.

use serde::{Deserialize, Serialize};

/// Where the push settings are. `PUT` sets and `DELETE` forgets the sign-in's
/// target; `GET` of the key gives the server's VAPID public key.
pub mod push_paths {
    pub const PUSH: &str = "/v1/push";
    pub const KEY: &str = "/v1/push/key";
}

/// The longest endpoint address the server keeps.
pub const MAX_PUSH_ENDPOINT_CHARS: usize = 1000;

/// `PUT /v1/push`: what a distributor gave the app for this sign-in, in the
/// forms the connector hands out. The answer has no body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushTarget {
    /// An `https` address the push service accepts messages at.
    pub endpoint: String,
    /// The phone's P-256 key, uncompressed (65 bytes), base64url.
    pub public_key: String,
    /// The phone's authentication secret (16 bytes), base64url.
    pub auth: String,
}

/// `GET /v1/push/key`: the application server key a distributor may tie
/// the endpoint to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushKey {
    /// The server's VAPID public key (RFC 8292), 65 bytes, base64url.
    pub public_key: String,
}
