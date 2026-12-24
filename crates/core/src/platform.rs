//! What the core asks of the platform it runs on.
//!
//! The core opens no socket and stores no secret itself. Android answers
//! these traits with OkHttp and the Keystore, iPhone with URLSession and the
//! Keychain, and tests with whatever suits them.

/// A header of a request or an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HttpRequest {
    /// `GET`, `POST` or `DELETE`.
    pub method: String,
    pub url: String,
    pub headers: Vec<HttpHeader>,
    pub body: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<HttpHeader>,
    pub body: Vec<u8>,
}

/// The request did not get an answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum TransportError {
    /// No connection, no such host, a timeout, a certificate that does not
    /// hold: whatever kept an answer from arriving.
    #[error("no answer: {reason}")]
    Failed { reason: String },
}

/// Sends a request and returns the answer, whatever its status. It must not
/// follow redirects: the core decides where requests go.
#[cfg_attr(feature = "uniffi", uniffi::export(with_foreign))]
#[async_trait::async_trait]
pub trait Transport: Send + Sync {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Error))]
pub enum StoreError {
    #[error("the secure store failed: {reason}")]
    Failed { reason: String },
}

/// A place for the few secrets the core keeps, such as the refresh token:
/// encrypted at rest and readable by this app only.
#[cfg_attr(feature = "uniffi", uniffi::export(with_foreign))]
pub trait SecureStore: Send + Sync {
    fn get(&self, key: String) -> Result<Option<String>, StoreError>;
    fn set(&self, key: String, value: String) -> Result<(), StoreError>;
    fn remove(&self, key: String) -> Result<(), StoreError>;
}

// An exception the platform did not declare becomes the trait's own error
// instead of a crash.
#[cfg(feature = "uniffi")]
impl From<uniffi::UnexpectedUniFFICallbackError> for TransportError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed {
            reason: error.reason,
        }
    }
}

#[cfg(feature = "uniffi")]
impl From<uniffi::UnexpectedUniFFICallbackError> for StoreError {
    fn from(error: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed {
            reason: error.reason,
        }
    }
}
