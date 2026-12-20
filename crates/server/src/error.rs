//! How a refused request is answered.

use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lafamilia_api::{ErrorBody, OAuthError};

use crate::db::DbError;

/// An error of the JSON API: a status, a word for programs, a sentence for
/// people. The sentence never holds a secret.
#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub reason: String,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, reason: impl Into<String>) -> Self {
        Self {
            status,
            code,
            reason: reason.into(),
        }
    }

    /// The one answer to every access token that is not good: unknown,
    /// expired, ended, or not an access token at all.
    pub fn invalid_token() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "invalid_token",
            "the access token is not valid",
        )
    }

    pub fn unauthenticated() -> Self {
        Self::new(StatusCode::UNAUTHORIZED, "unauthenticated", "sign in first")
    }

    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "the server could not answer",
        )
    }
}

impl From<DbError> for ApiError {
    fn from(error: DbError) -> Self {
        // What went wrong inside is for the log, not for the caller.
        tracing::error!(%error, "a query failed");
        Self::internal()
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = Json(ErrorBody {
            code: self.code.to_owned(),
            reason: self.reason,
        });
        let mut response = (self.status, body).into_response();
        if self.status == StatusCode::UNAUTHORIZED {
            let challenge = if self.code == "invalid_token" {
                "Bearer error=\"invalid_token\""
            } else {
                "Bearer"
            };
            response.headers_mut().insert(
                header::WWW_AUTHENTICATE,
                HeaderValue::from_static(challenge),
            );
        }
        response
    }
}

/// An error of the token and revocation routes, in OAuth's own format.
pub fn oauth_error(status: StatusCode, error: &str, description: &str) -> Response {
    let body = Json(OAuthError {
        error: error.to_owned(),
        error_description: Some(description.to_owned()),
    });
    with_no_store((status, body).into_response())
}

/// Tokens and the pages around them must not be kept by caches.
pub fn with_no_store(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    response
}
