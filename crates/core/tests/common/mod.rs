//! A phone for tests: the platform's side of the core, played on a desktop.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lafamilia_core::{
    Core, CoreConfig, HttpHeader, HttpRequest, HttpResponse, PlainHttp, SecureStore, StoreError,
    Transport, TransportError,
};

pub const REDIRECT: &str = "io.generalpawz.lafamilia.dev:/oauth";

/// The platform's HTTP client, played by reqwest. It counts what it sends.
#[derive(Default)]
pub struct Http {
    client: reqwest::Client,
    pub sent: AtomicUsize,
    /// No network: requests fail without leaving the phone.
    pub offline: AtomicBool,
    /// Requests reach the server, but its answers do not come back.
    pub lose_answers: AtomicBool,
}

#[async_trait::async_trait]
impl Transport for Http {
    async fn send(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if self.offline.load(Ordering::Relaxed) {
            return Err(TransportError::Failed {
                reason: "no network".to_owned(),
            });
        }
        self.sent.fetch_add(1, Ordering::Relaxed);
        let failed = |e: reqwest::Error| TransportError::Failed {
            reason: e.to_string(),
        };
        let method = reqwest::Method::from_bytes(request.method.as_bytes()).expect("a method");
        let mut builder = self.client.request(method, &request.url);
        for header in &request.headers {
            builder = builder.header(&header.name, &header.value);
        }
        if let Some(body) = request.body {
            builder = builder.body(body);
        }
        let response = builder.send().await.map_err(failed)?;
        if self.lose_answers.load(Ordering::Relaxed) {
            return Err(TransportError::Failed {
                reason: "the connection dropped".to_owned(),
            });
        }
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

/// The platform's secure store, played by a map that can be made to fail.
#[derive(Default)]
pub struct Secrets {
    pub values: Mutex<HashMap<String, String>>,
    pub refuse_writes: AtomicBool,
}

impl SecureStore for Secrets {
    fn get(&self, key: String) -> Result<Option<String>, StoreError> {
        Ok(self.values.lock().unwrap().get(&key).cloned())
    }

    fn set(&self, key: String, value: String) -> Result<(), StoreError> {
        if self.refuse_writes.load(Ordering::Relaxed) {
            return Err(StoreError::Failed {
                reason: "the keystore is locked".to_owned(),
            });
        }
        self.values.lock().unwrap().insert(key, value);
        Ok(())
    }

    fn remove(&self, key: String) -> Result<(), StoreError> {
        self.values.lock().unwrap().remove(&key);
        Ok(())
    }
}

/// A phone: its files and its secure store outlive the app's process.
pub struct Phone {
    pub dir: tempfile::TempDir,
    pub http: Arc<Http>,
    pub secrets: Arc<Secrets>,
}

impl Phone {
    pub fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            http: Arc::default(),
            secrets: Arc::default(),
        }
    }

    /// Starts the app.
    pub fn start(&self) -> Arc<Core> {
        self.start_with(self.http.clone())
    }

    /// Starts the app on a transport of the test's own.
    pub fn start_with(&self, transport: Arc<dyn Transport>) -> Arc<Core> {
        let config = CoreConfig {
            db_path: self.dir.path().join("app.db").to_str().unwrap().to_owned(),
            client_id: "lafamilia-android".to_owned(),
            redirect_uri: REDIRECT.to_owned(),
            files_dir: self.dir.path().join("photos").to_str().unwrap().to_owned(),
            app_version: "test".to_owned(),
            plain_http: PlainHttp::Loopback,
        };
        Core::open(config, transport, self.secrets.clone()).unwrap()
    }
}
