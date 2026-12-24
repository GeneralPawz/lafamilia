//! The core's HTTP client, played by reqwest.

use std::time::Duration;

use lafamilia_core::{HttpHeader, HttpRequest, HttpResponse, Transport, TransportError};

/// What the server is called by: this program and its version.
fn agent() -> String {
    format!("lafamilia-cli/{}", env!("CARGO_PKG_VERSION"))
}

/// A client that never follows a redirect: the core decides where requests
/// go. `timeout` bounds a whole request; a stream has none.
pub fn client(timeout: Option<Duration>) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .user_agent(agent());
    if let Some(timeout) = timeout {
        builder = builder.timeout(timeout);
    }
    builder
        .build()
        .map_err(|e| format!("no HTTP client: {}", e.without_url()))
}

pub struct Http {
    client: reqwest::Client,
}

impl Http {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            client: client(Some(Duration::from_secs(60)))?,
        })
    }
}

/// What went wrong, without the address: it may carry a secret.
fn failed(error: reqwest::Error) -> TransportError {
    TransportError::Failed {
        reason: error.without_url().to_string(),
    }
}

#[async_trait::async_trait]
impl Transport for Http {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        let method = reqwest::Method::from_bytes(request.method.as_bytes()).map_err(|_| {
            TransportError::Failed {
                reason: "not an HTTP method".to_owned(),
            }
        })?;
        let mut builder = self.client.request(method, &request.url);
        for header in &request.headers {
            builder = builder.header(&header.name, &header.value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(failed)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .map(|(name, value)| HttpHeader {
                name: name.to_string(),
                value: value.to_str().unwrap_or_default().to_owned(),
            })
            .collect();
        let body = response.bytes().await.map_err(failed)?.to_vec();
        Ok(HttpResponse {
            status,
            headers,
            body,
        })
    }
}
