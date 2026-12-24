//! A phone for tests: the platform's side of the core, played on a desktop.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use lafamilia_core::{
    Core, CoreConfig, HttpHeader, HttpRequest, HttpResponse, PlainHttp, SecureStore, StoreError,
    Transport, TransportError,
};

pub mod family;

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
    /// Every request that went out: method, address and body.
    pub log: Mutex<Vec<(String, String, Vec<u8>)>>,
    /// Changes a request on its way out: a hostile network.
    pub before: Mutex<Option<Rewrite>>,
    /// Changes an answer on its way in: a hostile server.
    pub after: Mutex<Option<Tamper>>,
    /// Answers for addresses on the open internet (recipes, calendars of
    /// others), played by the test: what it declines goes on to the network.
    pub web: Mutex<Option<Web>>,
}

pub type Web = Box<dyn Fn(&HttpRequest) -> Option<HttpResponse> + Send + Sync>;

pub type Rewrite = Box<dyn Fn(&mut HttpRequest) + Send + Sync>;
pub type Tamper = Box<dyn Fn(&HttpRequest, HttpResponse) -> HttpResponse + Send + Sync>;

impl Http {
    /// Everything sent so far to addresses with `part` in them, with the
    /// body as text.
    pub fn sent_to(&self, part: &str) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, url, _)| url.contains(part))
            .map(|(_, _, body)| String::from_utf8_lossy(body).into_owned())
            .collect()
    }

    pub fn tamper(
        &self,
        tamper: impl Fn(&HttpRequest, HttpResponse) -> HttpResponse + Send + Sync + 'static,
    ) {
        *self.after.lock().unwrap() = Some(Box::new(tamper));
    }

    pub fn rewrite(&self, rewrite: impl Fn(&mut HttpRequest) + Send + Sync + 'static) {
        *self.before.lock().unwrap() = Some(Box::new(rewrite));
    }

    pub fn honest(&self) {
        *self.after.lock().unwrap() = None;
        *self.before.lock().unwrap() = None;
    }
}

#[async_trait::async_trait]
impl Transport for Http {
    async fn send(&self, mut request: HttpRequest) -> Result<HttpResponse, TransportError> {
        if let Some(rewrite) = self.before.lock().unwrap().as_ref() {
            rewrite(&mut request);
        }
        if self.offline.load(Ordering::Relaxed) {
            return Err(TransportError::Failed {
                reason: "no network".to_owned(),
            });
        }
        self.sent.fetch_add(1, Ordering::Relaxed);
        self.log.lock().unwrap().push((
            request.method.clone(),
            request.url.clone(),
            request.body.clone().unwrap_or_default(),
        ));
        if let Some(web) = self.web.lock().unwrap().as_ref()
            && let Some(answer) = web(&request)
        {
            return Ok(answer);
        }
        let asked = request.clone();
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
        let answer = HttpResponse {
            status,
            headers,
            body,
        };
        Ok(match self.after.lock().unwrap().as_ref() {
            Some(tamper) => tamper(&asked, answer),
            None => answer,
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
