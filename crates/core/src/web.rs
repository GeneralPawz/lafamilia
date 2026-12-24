//! Fetching a page of the open internet on behalf of a person: recipes and
//! calendars of others.
//!
//! The core runs on the phone, which is inside the home network, so what it
//! fetches is checked before every request and after every redirect: `https`
//! only, no credentials, the usual port, and no name of a device at home. The
//! request itself goes through the platform's [`crate::Transport`], which
//! must not follow redirects: the core does, at most five times.

use url::{Host, Url};

use crate::CoreError;
use crate::platform::{HttpHeader, HttpRequest, HttpResponse};

/// The most a page may weigh, in bytes.
pub(crate) const MOST_BODY: usize = 4 * 1024 * 1024;
const MOST_REDIRECTS: usize = 5;

/// Why an address is not fetched, or a fetch did not get an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Fault {
    BadAddress,
    /// Not `https`, at first or after a redirect.
    Insecure,
    Credentials,
    Port,
    /// A name that stands for a device, not for something on the internet.
    Device,
    /// A redirect without a place to go to.
    Nowhere,
    Redirects,
    Offline(String),
}

impl From<Fault> for CoreError {
    fn from(fault: Fault) -> Self {
        let invalid = |reason: &str| Self::Invalid {
            reason: reason.to_owned(),
        };
        match fault {
            Fault::BadAddress => Self::BadAddress,
            Fault::Insecure => Self::Insecure,
            Fault::Credentials => invalid("an address with a password is not fetched"),
            Fault::Port => invalid("only the usual port of a web page is fetched"),
            Fault::Device => invalid("only pages on the internet are fetched, not devices at home"),
            Fault::Nowhere => invalid("the page sent us on to nowhere"),
            Fault::Redirects => invalid("the address sent us on too many times"),
            Fault::Offline(reason) => Self::Offline { reason },
        }
    }
}

/// Where a link may not lead. A web address that names a device (an IP
/// number, `localhost`, a name with no dot, `.local`, `.lan`) could make the
/// phone read the router, a camera or a server in the house and hand what it
/// finds to the recipe or the calendar. Only names of the open internet are
/// fetched.
pub(crate) fn check_address(url: &Url) -> Result<(), Fault> {
    if url.scheme() != "https" {
        return Err(Fault::Insecure);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Fault::Credentials);
    }
    if url.port().is_some() {
        return Err(Fault::Port);
    }
    match url.host() {
        None => Err(Fault::BadAddress),
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => Err(Fault::Device),
        Some(Host::Domain(domain)) => {
            let domain = domain.trim_end_matches('.').to_lowercase();
            let local = !domain.contains('.')
                || [
                    ".localhost",
                    ".local",
                    ".lan",
                    ".internal",
                    ".home.arpa",
                    ".localdomain",
                    ".intranet",
                ]
                .iter()
                .any(|suffix| domain.ends_with(suffix));
            if local { Err(Fault::Device) } else { Ok(()) }
        }
    }
}

pub(crate) fn header<'a>(response: &'a HttpResponse, name: &str) -> Option<&'a str> {
    response
        .headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

impl crate::Core {
    /// Gets `url` (already `https`), following at most five redirects, each
    /// checked. Returns the answer of whatever it ends at, with any status;
    /// the caller judges it, and its size.
    pub(crate) async fn fetch(
        &self,
        mut url: Url,
        accept: &str,
        more: Vec<HttpHeader>,
    ) -> Result<HttpResponse, Fault> {
        for _ in 0..=MOST_REDIRECTS {
            check_address(&url)?;
            let mut headers = vec![
                HttpHeader {
                    name: "Accept".to_owned(),
                    value: accept.to_owned(),
                },
                HttpHeader {
                    name: "User-Agent".to_owned(),
                    value: format!("{}/{}", self.config.client_id, self.config.app_version),
                },
            ];
            headers.extend(more.iter().cloned());
            let request = HttpRequest {
                method: "GET".to_owned(),
                url: url.to_string(),
                headers,
                body: None,
            };
            let response = self.transport.send(request).await.map_err(|error| {
                let crate::TransportError::Failed { reason } = error;
                Fault::Offline(reason)
            })?;
            if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                url = header(&response, "location")
                    .and_then(|location| url.join(location.trim()).ok())
                    .ok_or(Fault::Nowhere)?;
                continue;
            }
            return Ok(response);
        }
        Err(Fault::Redirects)
    }
}
