//! Signing in with a loopback redirect (RFC 8252 section 7.3): the browser
//! is sent back to a port of 127.0.0.1 that this program listens on.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

use crate::error::Fail;

/// How long a person has to finish in the browser.
pub const PATIENCE: Duration = Duration::from_secs(300);
/// How long one connection may take to say what it wants.
const SLOW: Duration = Duration::from_secs(5);

/// A free port of 127.0.0.1, and the address the browser is to come back
/// to. The literal address, never `localhost`.
pub async fn listen() -> Result<(TcpListener, String), Fail> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| Fail::failed(format!("cannot listen on 127.0.0.1: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| Fail::failed(format!("cannot listen on 127.0.0.1: {e}")))?
        .port();
    Ok((listener, format!("http://127.0.0.1:{port}/callback")))
}

/// What the browser came back with.
pub struct Answer {
    /// The address, as the core wants it.
    pub callback: String,
    stream: TcpStream,
}

impl Answer {
    /// Tells the person in the browser how it went.
    pub async fn reply(mut self, signed_in: bool) {
        let (status, text) = if signed_in {
            (
                "200 OK",
                "Signed in. You can close this tab and go back to the terminal.",
            )
        } else {
            (
                "400 Bad Request",
                "The sign-in did not work. See the terminal.",
            )
        };
        let page =
            format!("<!doctype html><meta charset=utf-8><title>La Familia</title><p>{text}</p>");
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
             Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
            page.len()
        );
        let _ = self.stream.write_all(head.as_bytes()).await;
        let _ = self.stream.write_all(page.as_bytes()).await;
        let _ = self.stream.shutdown().await;
    }
}

/// Waits for the browser's request to `redirect` that carries `state`.
/// Anything else that arrives (a favicon, a stray request) is answered and
/// ignored.
pub async fn wait(listener: &TcpListener, redirect: &str, state: &str) -> Result<Answer, Fail> {
    let redirect = Url::parse(redirect).map_err(|_| Fail::failed("a bad redirect address"))?;
    let host = format!("127.0.0.1:{}", redirect.port().unwrap_or(0));
    let waiting = async {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                continue;
            };
            let Ok(Ok(target)) =
                tokio::time::timeout(SLOW, request_target(&mut stream, &host)).await
            else {
                let _ = refuse(stream, "400 Bad Request").await;
                continue;
            };
            let Ok(url) = Url::parse(&format!("http://{host}{target}")) else {
                let _ = refuse(stream, "400 Bad Request").await;
                continue;
            };
            let ours = url.path() == redirect.path()
                && url.query_pairs().any(|(k, v)| k == "state" && v == state);
            if !ours {
                let _ = refuse(stream, "404 Not Found").await;
                continue;
            }
            return Answer {
                callback: url.into(),
                stream,
            };
        }
    };
    tokio::time::timeout(PATIENCE, waiting)
        .await
        .map_err(|_| Fail::failed("the sign-in was not finished in the browser in time"))
}

async fn refuse(mut stream: TcpStream, status: &str) -> std::io::Result<()> {
    let head = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes()).await?;
    stream.shutdown().await
}

/// The target of a `GET` whose `Host` is ours. Another `Host` is a browser
/// that was fooled into asking this port by another name.
async fn request_target(stream: &mut TcpStream, host: &str) -> Result<String, ()> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > 8192 {
            return Err(());
        }
        match stream.read(&mut chunk).await {
            Ok(0) | Err(_) => return Err(()),
            Ok(n) => head.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8(head).map_err(|_| ())?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().ok_or(())?.split(' ');
    let (Some("GET"), Some(target), Some(version)) = (first.next(), first.next(), first.next())
    else {
        return Err(());
    };
    if !version.starts_with("HTTP/1.") || !target.starts_with('/') || target.starts_with("//") {
        return Err(());
    }
    let hosts: Vec<&str> = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.trim())
        .collect();
    if hosts != [host] {
        return Err(());
    }
    Ok(target.to_owned())
}
